//! Filesystem helpers shared across parsing paths.

use std::io;
use std::io::Read;
use std::path::Path;

/// Upper bound on the size of any compose, include, extends, or env file podup
/// will read into memory. Bounds memory use on an accidentally huge or hostile
/// input before it reaches the substitution and YAML stages.
pub(crate) const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// Read a file to a `String`, refusing inputs larger than [`MAX_FILE_BYTES`].
///
/// A drop-in replacement for [`std::fs::read_to_string`] that fails closed with
/// an `InvalidData` error instead of allocating an unbounded buffer.
pub(crate) fn read_to_string_capped(path: impl AsRef<Path>) -> io::Result<String> {
	read_to_string_capped_with(path.as_ref(), MAX_FILE_BYTES)
}

fn read_to_string_capped_with(path: &Path, max: u64) -> io::Result<String> {
	reject_non_regular(path)?;
	// Read through a single file handle capped at `max + 1` bytes. Reading
	// rather than stat-then-read closes the TOCTOU window: a writer that grows
	// the file (or swaps in a symlink) after a size check cannot make podup
	// read past the cap, because the limit is enforced on the read itself.
	//
	// The handle comes from `open_regular_refusing_links`, so the type is confirmed on the
	// descriptor that was opened and the open cannot block on a pipe: a FIFO
	// planted between the check above and the open is refused, not waited on.
	let file = open_regular_refusing_links(path)?;
	read_capped_from(
		file,
		max,
		&crate::error::sanitize_name(&path.display().to_string()),
	)
}

/// Read at most the first `max` bytes of a regular file, however long it is.
///
/// For a caller that only needs the head of a file it did not write (a marker
/// on the first line) and must not be made to refuse the whole file because it
/// is large. The type is checked on the descriptor that was opened and the open
/// does not wait on a pipe or follow a link, as in [`read_to_string_capped`].
pub(crate) fn read_head_capped(path: impl AsRef<Path>, max: usize) -> io::Result<Vec<u8>> {
	let path = path.as_ref();
	reject_non_regular(path)?;
	let file = open_regular_refusing_links(path)?;
	let mut buf = Vec::new();
	file.take(max as u64).read_to_end(&mut buf)?;
	Ok(buf)
}

/// Read a compose document, refusing a file larger than [`MAX_FILE_BYTES`] in
/// bytes read. The bytes are decoded afterwards: UTF-16 with a byte order mark
/// is read, and anything else must be UTF-8.
pub(crate) fn read_document_capped(path: impl AsRef<Path>) -> io::Result<String> {
	let path = path.as_ref();
	let bytes = read_capped(path)?;
	document_text(
		bytes,
		&crate::error::sanitize_name(&path.display().to_string()),
	)
}

/// Read the compose document from standard input, refusing input larger than
/// [`MAX_FILE_BYTES`]. Backs the `-f -` form (`cat compose.yaml | podup config
/// -f -`), which `docker compose` supports by reading the file from stdin.
pub(crate) fn read_document_stdin() -> io::Result<String> {
	let bytes = read_bytes_capped_from(io::stdin().lock(), MAX_FILE_BYTES, "standard input")?;
	document_text(bytes, "standard input")
}

/// Decode the bytes of a compose document. The decoded text has the same limit
/// as the bytes read, since UTF-16 can grow when it is written as UTF-8.
fn document_text(bytes: Vec<u8>, label: &str) -> io::Result<String> {
	let text = crate::text_encoding::decode_document(bytes).map_err(|problem| {
		io::Error::new(io::ErrorKind::InvalidData, format!("{label}: {problem}"))
	})?;
	if text.len() as u64 > MAX_FILE_BYTES {
		return Err(io::Error::new(
			io::ErrorKind::InvalidData,
			format!("{label} is larger than the {MAX_FILE_BYTES} byte limit once decoded"),
		));
	}
	Ok(text)
}

/// Read any [`io::Read`] into a `String`, enforcing the `max`-byte cap on the
/// read itself. `label` names the source for the over-limit error message.
fn read_capped_from(reader: impl Read, max: u64, label: &str) -> io::Result<String> {
	let bytes = read_bytes_capped_from(reader, max, label)?;
	// Decoded here, not by `read_to_string`, whose error says only that "the
	// stream" was not UTF-8 and leaves the reader to guess which file it was.
	String::from_utf8(bytes).map_err(|e| {
		io::Error::new(
			io::ErrorKind::InvalidData,
			format!(
				"{label} is not valid UTF-8 (invalid byte at offset {})",
				e.utf8_error().valid_up_to()
			),
		)
	})
}

/// Read the bytes of any [`io::Read`], refusing more than `max` of them.
fn read_bytes_capped_from(reader: impl Read, max: u64, label: &str) -> io::Result<Vec<u8>> {
	let mut bytes = Vec::new();
	let read = reader.take(max + 1).read_to_end(&mut bytes)?;
	if read as u64 > max {
		return Err(io::Error::new(
			io::ErrorKind::InvalidData,
			format!("{label} is larger than the {max} byte limit"),
		));
	}
	Ok(bytes)
}

/// Read a file to a `Vec<u8>`, refusing inputs larger than [`MAX_FILE_BYTES`].
///
/// The bytes counterpart of [`read_to_string_capped`] for inputs that are not
/// necessarily UTF-8 (e.g. binary build-secret material). Fails closed with an
/// `InvalidData` error instead of allocating an unbounded buffer.
pub(crate) fn read_capped(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
	read_capped_with(path.as_ref(), MAX_FILE_BYTES)
}

/// [`read_capped`] with a limit of the caller's choosing that also returns the
/// permission bits of the file it read, taken from the same open handle as the bytes. The two cannot describe
/// different files, whatever happens to the name afterwards.
///
/// The bits are the file's own read and write bits (`0o666` of its mode); where
/// a file has no mode, the Compose Specification's `0o444`.
pub(crate) fn read_capped_with_mode(
	path: impl AsRef<Path>,
	max: u64,
) -> io::Result<(Vec<u8>, u32)> {
	let path = path.as_ref();
	reject_non_regular(path)?;
	let file = open_regular_refusing_links(path)?;
	let mode = mode_bits(&file.metadata()?);
	let mut buf = Vec::new();
	let read = file.take(max + 1).read_to_end(&mut buf)?;
	if read as u64 > max {
		return Err(io::Error::new(
			io::ErrorKind::InvalidData,
			format!(
				"{} is larger than the {max} byte limit",
				crate::error::sanitize_name(&path.display().to_string())
			),
		));
	}
	Ok((buf, mode))
}

/// The read and write permission bits of a file, which is what a secret or a
/// config is mounted with; `0o444` where a file has no mode.
pub(crate) fn mode_bits(metadata: &std::fs::Metadata) -> u32 {
	#[cfg(unix)]
	{
		use std::os::unix::fs::PermissionsExt;
		metadata.permissions().mode() & 0o666
	}
	#[cfg(not(unix))]
	{
		let _ = metadata;
		0o444
	}
}

/// Open `path` for reading and confirm, from the handle, that it is a regular
/// file. A link at `path` is refused: the open does not follow it, so a link
/// the operator did not write into the project cannot redirect the read.
/// The open does not wait on a pipe, and a FIFO, a device or a directory is
/// refused on the descriptor that was opened.
pub(crate) fn open_regular_refusing_links(path: &Path) -> io::Result<std::fs::File> {
	open_nonblocking(path, libc_nofollow())
}

/// Open `path` for reading and confirm, from the handle, that it is a regular
/// file. A link at `path` is followed, as it is for a file the operator named in
/// a compose document. The open does not wait on a pipe: a FIFO, a device or a
/// directory behind the link is refused on the descriptor that was opened, and a
/// link that leads nowhere reports that the file does not exist.
pub(crate) fn open_regular_following_link(path: &Path) -> io::Result<std::fs::File> {
	open_nonblocking(path, 0)
}

/// Open `path` read-only without waiting on a pipe, with `extra_flags` added to
/// `O_NONBLOCK`, and confirm the handle is a regular file.
fn open_nonblocking(path: &Path, extra_flags: i32) -> io::Result<std::fs::File> {
	#[cfg(unix)]
	let file = {
		use std::os::unix::fs::OpenOptionsExt;
		std::fs::OpenOptions::new()
			.read(true)
			.custom_flags(libc::O_NONBLOCK | extra_flags)
			.open(path)?
	};
	#[cfg(not(unix))]
	let file = {
		let _ = extra_flags;
		std::fs::File::open(path)?
	};
	confirm_regular(file, path)
}

/// `O_NOFOLLOW` on Unix, and no flag where the platform has none to pass.
#[cfg(unix)]
fn libc_nofollow() -> i32 {
	libc::O_NOFOLLOW
}

#[cfg(not(unix))]
fn libc_nofollow() -> i32 {
	0
}

/// Refuse a handle that is not a regular file, with the path it was opened by.
fn confirm_regular(file: std::fs::File, path: &Path) -> io::Result<std::fs::File> {
	if !file.metadata()?.is_file() {
		return Err(io::Error::new(
			io::ErrorKind::InvalidInput,
			format!(
				"{} is not a regular file",
				crate::error::sanitize_name(&path.display().to_string())
			),
		));
	}
	Ok(file)
}

fn read_capped_with(path: &Path, max: u64) -> io::Result<Vec<u8>> {
	reject_non_regular(path)?;
	// Same single-handle, cap-on-the-read strategy as the string variant: the
	// limit is enforced on the read itself, so a file that grows (or a symlink
	// swapped in) after any size check cannot push podup past the cap.
	let file = open_regular_refusing_links(path)?;
	let mut buf = Vec::new();
	let read = file.take(max + 1).read_to_end(&mut buf)?;
	if read as u64 > max {
		return Err(io::Error::new(
			io::ErrorKind::InvalidData,
			format!(
				"{} is larger than the {max} byte limit",
				crate::error::sanitize_name(&path.display().to_string())
			),
		));
	}
	Ok(buf)
}

/// Refuse to read a path whose file type would block rather than return data.
///
/// A FIFO (named pipe) opened with the default flags blocks in the kernel
/// until a writer opens the other end. With no writer (or a writer that
/// never closes), `File::open` and the follow-up `read` both hang. `env_file:`
/// entries are configuration the operator wrote into a compose file, so the
/// only way a FIFO shows up here is a mistake (typo, accidentally pointing
/// at a leftover `/tmp/some.fifo`); rather than wedge the parser, refuse
/// the read with an actionable error before the open. The same goes for the
/// character/block device kinds, where reading `/dev/zero` would otherwise
/// spin until the cap. `symlink_metadata` rather than `metadata` keeps a
/// planted symlink at `path` from quietly reverting to the target type.
#[cfg(unix)]
fn reject_non_regular(path: &Path) -> io::Result<()> {
	use std::os::unix::fs::FileTypeExt;
	let meta = match path.symlink_metadata() {
		Ok(m) => m,
		// The follow-up `File::open` will report NotFound with the same path;
		// fall through to that so the error message stays consistent.
		Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
		Err(e) => return Err(e),
	};
	let ty = meta.file_type();
	if ty.is_file() {
		return Ok(());
	}
	let (kind_label, blocks) = if ty.is_fifo() {
		("FIFO (named pipe)", true)
	} else if ty.is_char_device() {
		("character device", true)
	} else if ty.is_block_device() {
		("block device", true)
	} else if ty.is_socket() {
		("socket", false)
	} else if ty.is_dir() {
		("directory", false)
	} else if ty.is_symlink() {
		("link", false)
	} else {
		("non-regular file", false)
	};
	// Only the kinds that can wait for a writer or never end get the reason; a
	// directory or a link is refused for what it is, and saying it would block
	// would send the reader looking for a pipe that is not there.
	let reason = if blocks { ": would block forever" } else { "" };
	Err(io::Error::new(
		io::ErrorKind::InvalidInput,
		format!(
			"refusing to read {kind_label} {}{reason}",
			crate::error::sanitize_name(&path.display().to_string())
		),
	))
}

/// Non-Unix: keep the old behaviour. `FileType` only knows about files and
/// directories in the platform-neutral surface, and a FIFO on Windows is not
/// reachable through the env_file path anyway.
#[cfg(not(unix))]
fn reject_non_regular(_path: &Path) -> io::Result<()> {
	Ok(())
}

#[cfg(test)]
#[path = "filesystem_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "filesystem_special_tests.rs"]
mod special_tests;
