//! Reads the `package.json` of a build context and tells whether it lists a
//! dependency. Only a regular file of at most 256 KiB is read, and a FIFO or a
//! device is never opened for reading.

use std::fs::File;
use std::io::Read;
use std::path::Path;

/// The largest `package.json` read; a bigger one is not read at all.
pub(super) const PACKAGE_LIMIT: u64 = 256 * 1024;

/// Opens `path` without waiting on a pipe and keeps the handle only when it is
/// a regular file. A FIFO, a device or a directory, or a link to one, is refused
/// on the descriptor that was opened, so the read below cannot block on it.
pub(super) fn open_regular(path: &Path) -> Option<File> {
	#[cfg(unix)]
	let file = {
		use std::os::unix::fs::OpenOptionsExt;
		std::fs::OpenOptions::new()
			.read(true)
			.custom_flags(libc::O_NONBLOCK)
			.open(path)
			.ok()?
	};
	#[cfg(not(unix))]
	let file = File::open(path).ok()?;
	file.metadata().ok()?.is_file().then_some(file)
}

/// Reads the regular file `dir/file` up to `PACKAGE_LIMIT` bytes. A missing,
/// oversized or non-regular file gives `None`.
fn read_capped(dir: &Path, file: &str) -> Option<Vec<u8>> {
	let handle = open_regular(&dir.join(file))?;
	let mut text = Vec::new();
	(handle
		.take(PACKAGE_LIMIT + 1)
		.read_to_end(&mut text)
		.is_ok()
		&& text.len() as u64 <= PACKAGE_LIMIT)
		.then_some(text)
}

/// Whether `file` in `dir` lists `name` under the top-level `section` with a
/// non-empty version string. A missing, broken, oversized or non-regular file,
/// or a `name` entry that is not a non-empty string, counts as not listing it.
pub(super) fn lists_in(dir: &Path, file: &str, section: &str, name: &str) -> bool {
	let Some(text) = read_capped(dir, file) else {
		return false;
	};
	serde_json::from_slice::<serde_json::Value>(&text)
		.ok()
		.and_then(|json| json.get(section)?.get(name)?.as_str().map(str::to_owned))
		.is_some_and(|version| !version.is_empty())
}

/// Whether `package.json` in `dir` lists `name` under `dependencies`.
pub(super) fn lists_dependency(dir: &Path, name: &str) -> bool {
	lists_in(dir, "package.json", "dependencies", name)
}

/// Whether the regular file `dir/file` contains `text` as bytes. A missing,
/// oversized or non-regular file does not contain it.
pub(super) fn holds(dir: &Path, file: &str, text: &str) -> bool {
	let Some(content) = read_capped(dir, file) else {
		return false;
	};
	let needle = text.as_bytes();
	!needle.is_empty() && content.windows(needle.len()).any(|window| window == needle)
}
