use std::io::{self, Write};

use super::copy_log_frame;
use crate::error::ComposeError;

/// A sink whose reader has closed the pipe: every write fails with `BrokenPipe`.
struct ClosedReader;

impl Write for ClosedReader {
	fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
		Err(io::Error::from(io::ErrorKind::BrokenPipe))
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

/// A sink whose disk is full: every write fails with `StorageFull`.
struct FullDisk;

impl Write for FullDisk {
	fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
		Err(io::Error::from(io::ErrorKind::StorageFull))
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

/// A frame that is written goes out whole and reports that the copy goes on.
#[test]
fn a_written_frame_goes_out_and_the_copy_goes_on() {
	let mut out: Vec<u8> = Vec::new();
	assert!(matches!(copy_log_frame(&mut out, b"row\n"), Ok(true)));
	assert_eq!(out, b"row\n");
}

/// A closed reader stops the copy without an error. The run then waits for its
/// container and removes it, so the status is the command's own.
#[test]
fn a_closed_reader_stops_the_copy_without_an_error() {
	assert!(matches!(
		copy_log_frame(&mut ClosedReader, b"row\n"),
		Ok(false)
	));
}

/// A full disk is still a failed write, and the run reports it.
#[test]
fn a_full_disk_is_an_error_and_not_a_stop() {
	let err = copy_log_frame(&mut FullDisk, b"row\n").expect_err("a full disk fails the run");
	assert!(
		matches!(&err, ComposeError::Io(e) if e.kind() == io::ErrorKind::StorageFull),
		"expected the write error, got {err:?}"
	);
}

/// A sink that takes every write and fails the flush: the frame is not out.
struct FullOnFlush;

impl Write for FullOnFlush {
	fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
		Ok(buf.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Err(io::Error::from(io::ErrorKind::StorageFull))
	}
}

/// A flush that fails is an error as a write that fails is: the frame did not
/// reach the reader.
#[test]
fn a_failing_flush_is_an_error_too() {
	let err = copy_log_frame(&mut FullOnFlush, b"row\n").expect_err("a failed flush fails the run");
	assert!(
		matches!(&err, ComposeError::Io(e) if e.kind() == io::ErrorKind::StorageFull),
		"expected the flush error, got {err:?}"
	);
}
