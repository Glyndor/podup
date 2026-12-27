//! The capped readers against paths that are not ordinary files: links, device
//! nodes, sockets, directories and bytes that are not text. Each must be
//! refused or fail with an error, and none may block or read without end.

use std::os::unix::net::UnixListener;
use std::sync::mpsc;
use std::time::Duration;

use super::{open_regular_refusing_links, read_capped, read_to_string_capped};

/// Run `f` on a thread and fail when it has not returned in 10 seconds: the
/// failure under test is a read that never ends.
fn within_budget<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
	let (tx, rx) = mpsc::channel();
	std::thread::spawn(move || {
		let _ = tx.send(f());
	});
	rx.recv_timeout(Duration::from_secs(10))
		.expect("the read did not return within 10 seconds")
}

#[test]
fn a_symlink_to_a_device_that_never_ends_is_refused_not_read() {
	let dir = tempfile::tempdir().expect("tempdir");
	let link = dir.path().join("zero");
	std::os::unix::fs::symlink("/dev/zero", &link).expect("symlink");
	let (a, b) = (link.clone(), link);
	assert!(within_budget(move || read_capped(a)).is_err());
	assert!(within_budget(move || read_to_string_capped(b)).is_err());
}

#[test]
fn a_device_a_socket_and_a_directory_are_refused_by_both_readers() {
	let dir = tempfile::tempdir().expect("tempdir");
	let sock = dir.path().join("s");
	let _listener = UnixListener::bind(&sock).expect("bind");
	let subdir = dir.path().join("d");
	std::fs::create_dir(&subdir).expect("mkdir");
	for path in [sock, subdir, "/dev/zero".into(), "/dev/null".into()] {
		let (a, b) = (path.clone(), path.clone());
		let bytes = within_budget(move || read_capped(a));
		let text = within_budget(move || read_to_string_capped(b));
		assert!(bytes.is_err(), "{} was read as bytes", path.display());
		assert!(text.is_err(), "{} was read as text", path.display());
	}
}

#[test]
fn a_symlink_to_an_ordinary_file_is_refused_so_the_reader_never_follows_one() {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("real"), "A=1\n").expect("write");
	std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).expect("link");
	let err = read_to_string_capped(dir.path().join("link")).expect_err("a link must be refused");
	let text = err.to_string();
	assert!(text.contains("refusing to read link"), "{text}");
	assert!(
		!text.contains("block forever"),
		"a link does not block: {text}"
	);
}

#[test]
fn bytes_that_are_not_text_end_in_an_error_not_a_panic() {
	let dir = tempfile::tempdir().expect("tempdir");
	let path = dir.path().join("bin");
	std::fs::write(&path, b"A=\xff\xfe\x00\x80\n").expect("write");
	assert!(read_to_string_capped(&path).is_err());
	assert_eq!(read_capped(&path).expect("bytes"), b"A=\xff\xfe\x00\x80\n");
}

#[test]
fn a_path_through_a_missing_directory_or_a_file_is_an_error() {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("f"), "x").expect("write");
	assert!(read_capped(dir.path().join("f/inside")).is_err());
	assert!(read_capped(dir.path().join("nope/inside")).is_err());
	assert!(read_capped("").is_err());
}

/// The type is checked from the handle that was opened, and the open does not
/// wait for a writer. A pipe put under the name after the check of its type is
/// refused at once instead of holding the read, and the project lock with it, for
/// as long as nobody opens the other end.
#[test]
fn opening_a_pipe_that_has_no_writer_is_refused_and_does_not_wait() {
	let dir = tempfile::tempdir().expect("tempdir");
	let pipe = dir.path().join("pipe");
	// `mkfifo` is not in std, and rustix has no `mknodat` on macOS.
	assert!(std::process::Command::new("mkfifo")
		.arg(&pipe)
		.status()
		.expect("mkfifo")
		.success());
	let a = pipe.clone();
	assert!(within_budget(move || super::open_regular_refusing_links(&a)).is_err());
	// An ordinary file is still opened.
	let file = dir.path().join("file");
	std::fs::write(&file, b"x").expect("write");
	assert!(within_budget(move || super::open_regular_refusing_links(&file)).is_ok());
}

/// The refusal before the open (`reject_non_regular`) catches a pipe that is
/// already there. The open itself has to hold for one put under the name in
/// the gap after that check, so it is called here without the check: without
/// `O_NONBLOCK` it waits for a writer that never comes.
#[test]
fn the_open_itself_does_not_wait_on_a_pipe_put_under_the_name_after_the_check() {
	let dir = tempfile::tempdir().expect("tempdir");
	let pipe = dir.path().join("late");
	assert!(std::process::Command::new("mkfifo")
		.arg(&pipe)
		.status()
		.expect("mkfifo")
		.success());
	let err = within_budget(move || open_regular_refusing_links(&pipe))
		.expect_err("a pipe is not a regular file");
	assert!(err.to_string().contains("not a regular file"), "{err}");
}

#[test]
fn the_head_of_a_file_longer_than_the_limit_is_read_and_a_pipe_is_not_waited_on() {
	use super::read_head_capped;
	let dir = tempfile::tempdir().expect("tempdir");
	let big = dir.path().join("big");
	let mut text = b"# podup-owner: proj\n".to_vec();
	text.resize(super::MAX_FILE_BYTES as usize + 1024, b'#');
	std::fs::write(&big, &text).expect("write");
	let head = read_head_capped(&big, 64).expect("the head of a long file");
	assert_eq!(head.len(), 64);
	assert!(head.starts_with(b"# podup-owner: proj\n"));
	let pipe = dir.path().join("pipe");
	assert!(std::process::Command::new("mkfifo")
		.arg(&pipe)
		.status()
		.expect("mkfifo")
		.success());
	assert!(within_budget(move || read_head_capped(&pipe, 64)).is_err());
}

/// The open that refuses links does not follow a link to a regular file, so the
/// target is never opened.
#[cfg(unix)]
#[test]
fn the_refusing_open_does_not_follow_a_link_to_a_regular_file() {
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("real"), "A=1\n").expect("write");
	let link = dir.path().join("link");
	std::os::unix::fs::symlink(dir.path().join("real"), &link).expect("link");
	assert!(open_regular_refusing_links(&link).is_err());
}

/// The following open reads a link to a regular file, refuses a link to a FIFO
/// without waiting for a writer, and reports a dangling link as not found.
#[cfg(unix)]
#[test]
fn the_following_open_reads_a_regular_file_and_refuses_a_fifo_and_a_dangling_link() {
	use super::open_regular_following_link;
	let dir = tempfile::tempdir().expect("tempdir");
	std::fs::write(dir.path().join("real"), "A=1\n").expect("write");
	std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("to-file")).expect("link");
	let pipe = dir.path().join("pipe");
	assert!(std::process::Command::new("mkfifo")
		.arg(&pipe)
		.status()
		.expect("mkfifo")
		.success());
	std::os::unix::fs::symlink(&pipe, dir.path().join("to-pipe")).expect("link");
	std::os::unix::fs::symlink(dir.path().join("absent"), dir.path().join("dangling"))
		.expect("link");

	let file = dir.path().join("to-file");
	let read = within_budget(move || {
		let mut text = String::new();
		std::io::Read::read_to_string(
			&mut open_regular_following_link(&file).expect("a link to a file opens"),
			&mut text,
		)
		.expect("the file reads");
		text
	});
	assert_eq!(read, "A=1\n");

	let fifo = dir.path().join("to-pipe");
	let err = within_budget(move || open_regular_following_link(&fifo).err())
		.expect("a link to a FIFO is refused");
	assert!(err.to_string().contains("is not a regular file"), "{err}");

	let dangling = dir.path().join("dangling");
	let err = within_budget(move || open_regular_following_link(&dangling).err())
		.expect("a dangling link is refused");
	assert_eq!(err.kind(), std::io::ErrorKind::NotFound, "{err}");
}
