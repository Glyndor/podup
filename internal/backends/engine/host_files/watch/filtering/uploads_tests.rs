//! Tests of the upload record: its bound and what a removal forgets.

use super::*;

/// A path past the cap is not remembered, and the record says so.
#[test]
fn a_full_record_marks_the_overflow_and_keeps_its_bound() {
	let mut uploads = Uploads::default();
	for i in 0..UPLOAD_RECORD_CAP {
		uploads.remember(Path::new(&format!("/src/f{i}")));
	}
	assert!(!uploads.overflowed());
	uploads.remember(Path::new("/src/one-more"));
	assert!(uploads.overflowed());
	assert_eq!(uploads.snapshot().len(), UPLOAD_RECORD_CAP);
}

/// Forgetting a directory forgets what was remembered under it and nothing
/// else.
#[test]
fn forgetting_a_directory_forgets_its_entries_only() {
	let mut uploads = Uploads::default();
	uploads.remember(Path::new("/src/dir/a"));
	uploads.remember(Path::new("/src/dir2/b"));
	uploads.forget(Path::new("/src/dir"));
	assert_eq!(uploads.snapshot(), vec![PathBuf::from("/src/dir2/b")]);
}

/// Forgetting a directory forgets the directory itself and the entries nested
/// below it, and keeps a sibling whose name starts with the same letters.
#[test]
fn forgetting_a_directory_forgets_nested_entries_and_itself() {
	let mut uploads = Uploads::default();
	for kept in ["/src/dir0/y", "/src/dir.old"] {
		uploads.remember(Path::new(kept));
	}
	for gone in ["/src/dir", "/src/dir/sub/x", "/src/dir/z"] {
		uploads.remember(Path::new(gone));
	}
	uploads.forget(Path::new("/src/dir"));
	assert_eq!(
		uploads.snapshot(),
		vec![PathBuf::from("/src/dir.old"), PathBuf::from("/src/dir0/y")]
	);
	assert!(!uploads.contains(Path::new("/src/dir/z")));
}
