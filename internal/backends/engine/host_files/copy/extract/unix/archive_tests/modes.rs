use std::os::unix::fs::PermissionsExt;

use crate::error::ComposeError;

use super::super::super::hostile_support::{archive, dir, file};
use super::super::{extract, fill_file, single_file, Directory};

/// One regular entry whose header promises `size` bytes, followed only by
/// `body`, with the archive ending there.
fn truncated_file(name: &str, size: u64, body: &[u8], mode: u32) -> Vec<u8> {
	let mut header = tar::Header::new_gnu();
	header.set_path(name).unwrap();
	header.set_entry_type(tar::EntryType::Regular);
	header.set_size(size);
	header.set_mode(mode);
	header.set_cksum();
	let mut bytes = header.as_bytes().to_vec();
	bytes.extend_from_slice(body);
	bytes
}

/// Reads an archive and notes the mode of `path` at the first read made once
/// that file exists, which is the first read of the entry's content.
struct NoteFirstMode<'a> {
	inner: &'a [u8],
	path: std::path::PathBuf,
	first: Option<u32>,
}

impl std::io::Read for NoteFirstMode<'_> {
	fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
		if self.first.is_none() {
			self.first = std::fs::metadata(&self.path)
				.ok()
				.map(|m| m.permissions().mode() & 0o7777);
		}
		std::io::Read::read(&mut self.inner, buf)
	}
}

#[cfg(unix)]
#[test]
fn a_file_is_private_while_its_content_is_written() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let bytes = archive(&[file("secret", b"content", 0o644)]);
	let mut probe = NoteFirstMode {
		inner: &bytes[..],
		path: tmp.path().join("secret"),
		first: None,
	};
	extract(&mut probe, &root).unwrap();
	assert_eq!(probe.first, Some(0o600));
	let mode = std::fs::metadata(tmp.path().join("secret"))
		.unwrap()
		.permissions()
		.mode();
	assert_eq!(mode & 0o7777, 0o644);
}

#[cfg(unix)]
#[test]
fn a_complete_file_keeps_its_content_and_its_archive_mode() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let bytes = archive(&[file("complete", b"0123456789", 0o640)]);
	extract(&bytes[..], &root).unwrap();
	assert_eq!(
		std::fs::read(tmp.path().join("complete")).unwrap(),
		b"0123456789"
	);
	let mode = std::fs::metadata(tmp.path().join("complete"))
		.unwrap()
		.permissions()
		.mode();
	assert_eq!(mode & 0o7777, 0o640);
}

#[cfg(unix)]
#[test]
fn a_file_whose_copy_fails_is_removed_from_the_destination() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let bytes = truncated_file("secret", 100, b"0123456789", 0o600);
	assert!(extract(&bytes[..], &root).is_err());
	assert!(!tmp.path().join("secret").exists());
}

#[cfg(unix)]
#[test]
fn a_single_file_whose_copy_fails_is_removed_from_the_destination() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let dst = tmp.path().join("result");
	let bytes = truncated_file("ignored", 100, b"0123456789", 0o600);
	let result = single_file(&bytes[..], &root, std::ffi::OsStr::new("result"), &dst);
	assert!(result.is_err());
	assert!(!dst.exists());
}

#[cfg(unix)]
#[test]
fn missing_destination_flattens_a_readonly_wrapper_before_finalizing_modes() {
	assert_missing_destination_flattens_wrapper(0o555);
}

#[cfg(unix)]
#[test]
fn missing_destination_flattens_a_zero_mode_wrapper_before_finalizing_modes() {
	assert_missing_destination_flattens_wrapper(0o000);
}

#[cfg(unix)]
fn assert_missing_destination_flattens_wrapper(wrapper_mode: u32) {
	let tmp = tempfile::tempdir().unwrap();
	let dst = tmp.path().join("dest");
	assert!(!dst.exists());
	let bytes = archive(&[
		dir("datos/", wrapper_mode),
		file("datos/contenido", b"content", 0o644),
		dir("datos/sub/", 0o500),
		file("datos/sub/nested", b"nested content", 0o600),
	]);
	super::super::super::archive::extract_archive(&bytes, &dst).unwrap();
	let content = std::fs::read(dst.join("contenido"));
	let nested = std::fs::read(dst.join("sub/nested"));
	let sub_mode = std::fs::metadata(dst.join("sub"))
		.unwrap()
		.permissions()
		.mode()
		& 0o7777;
	std::fs::set_permissions(dst.join("sub"), std::fs::Permissions::from_mode(0o700)).unwrap();
	assert!(!dst.join("datos").exists());
	assert_eq!(content.unwrap(), b"content");
	assert_eq!(nested.unwrap(), b"nested content");
	assert_eq!(sub_mode, 0o500);
	std::fs::write(dst.join("additional"), b"destination remains writable").unwrap();
}

#[cfg(unix)]
#[test]
fn readonly_directories_receive_their_final_mode_after_their_contents() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let bytes = archive(&[
		dir("datos/", 0o555),
		file("datos/contenido", b"content", 0o644),
	]);
	let result = extract(&bytes[..], &root);
	let metadata = std::fs::metadata(tmp.path().join("datos")).unwrap();
	let content = std::fs::read(tmp.path().join("datos/contenido"));
	std::fs::set_permissions(
		tmp.path().join("datos"),
		std::fs::Permissions::from_mode(0o755),
	)
	.unwrap();
	result.unwrap();
	assert_eq!(metadata.permissions().mode() & 0o7777, 0o555);
	assert_eq!(content.unwrap(), b"content");
}

#[cfg(unix)]
#[test]
fn repeated_directory_headers_keep_the_last_mode_with_nested_contents() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let bytes = archive(&[
		dir("datos/sub/", 0o500),
		dir("datos/", 0o555),
		file("datos/sub/first", b"first", 0o600),
		dir("datos/sub/", 0o555),
		dir("datos/", 0o500),
		file("datos/sub/second", b"second", 0o644),
	]);
	let result = extract(&bytes[..], &root);
	let outer = std::fs::metadata(tmp.path().join("datos")).unwrap();
	let inner = std::fs::metadata(tmp.path().join("datos/sub")).unwrap();
	let content = std::fs::read(tmp.path().join("datos/sub/second"));
	for path in ["datos", "datos/sub"] {
		std::fs::set_permissions(
			tmp.path().join(path),
			std::fs::Permissions::from_mode(0o755),
		)
		.unwrap();
	}
	result.unwrap();
	assert_eq!(outer.permissions().mode() & 0o7777, 0o500);
	assert_eq!(inner.permissions().mode() & 0o7777, 0o555);
	assert_eq!(content.unwrap(), b"second");
}

/// A failed copy removes its partial file only while the name still holds it.
/// A name that another file took while the copy ran is left in place.
#[cfg(unix)]
#[test]
fn a_failed_copy_leaves_a_name_that_another_file_took_meanwhile() {
	let tmp = tempfile::tempdir().unwrap();
	let root = Directory::open_host(tmp.path()).unwrap();
	let path = tmp.path().join("secret");
	let result = fill_file(&root, std::ffi::OsStr::new("secret"), |_output| {
		std::fs::remove_file(&path).unwrap();
		std::fs::write(&path, b"replacement").unwrap();
		Err(ComposeError::Copy("cp: incomplete archive entry".into()))
	});
	assert!(result.is_err());
	assert_eq!(std::fs::read(&path).unwrap(), b"replacement");
}
