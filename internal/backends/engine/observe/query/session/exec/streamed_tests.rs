use std::io::{self, Write};

use bytes::Bytes;
use futures_util::StreamExt;

use super::copy_frames;
use crate::error::ComposeError;
use crate::libpod::{LogOutput, PodmanError};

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

/// A sink that takes every write and refuses the flush that follows it.
struct FlushFails;

impl Write for FlushFails {
	fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
		Ok(buf.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Err(io::Error::from(io::ErrorKind::StorageFull))
	}
}

/// A sink whose writes fail as a closed terminal's do.
struct ClosedTerminal;

impl Write for ClosedTerminal {
	fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
		Err(io::Error::from(io::ErrorKind::Other))
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

/// A stream of stdout frames, one per payload.
fn stdout_frames(
	payloads: &[&[u8]],
) -> futures_util::stream::Iter<std::vec::IntoIter<Result<LogOutput, PodmanError>>> {
	let frames: Vec<Result<LogOutput, PodmanError>> = payloads
		.iter()
		.map(|p| {
			Ok(LogOutput::StdOut {
				message: Bytes::copy_from_slice(p),
			})
		})
		.collect();
	futures_util::stream::iter(frames)
}

/// A failed write to the caller's stdout ends the copy with an I/O error, rather
/// than being dropped while the command is reported as successful.
#[tokio::test]
async fn a_full_disk_ends_the_copy_with_an_io_error() {
	let mut frames = stdout_frames(&[b"row 1\n", b"row 2\n"]);
	let err = copy_frames(&mut frames, &mut FullDisk, &mut io::sink())
		.await
		.expect_err("a frame that cannot be written is not a success");
	assert!(
		matches!(&err, ComposeError::Io(e) if e.kind() == io::ErrorKind::StorageFull),
		"expected the write error, got {err:?}"
	);
}

/// A closed reader ends the copy at once with 141, and no frame after the one
/// that hit the closed pipe is read: the command's output has nowhere left to go.
#[tokio::test]
async fn a_closed_reader_ends_the_copy_with_141_before_the_next_frame() {
	let mut frames = stdout_frames(&[b"row 1\n", b"row 2\n"]);
	let err = copy_frames(&mut frames, &mut ClosedReader, &mut io::sink())
		.await
		.expect_err("a closed reader stops the copy");
	assert!(matches!(err, ComposeError::RunExited(141)), "{err:?}");
	assert!(
		frames.next().await.is_some(),
		"the second frame was read after the reader had closed"
	);
}

/// The closest legitimate case still succeeds: when every write goes through,
/// each frame arrives in order and the copy ends with the stream.
#[tokio::test]
async fn the_frames_arrive_in_order_when_the_writes_succeed() {
	let mut frames = stdout_frames(&[b"row 1\n", b"row 2\n"]);
	let mut out: Vec<u8> = Vec::new();
	copy_frames(&mut frames, &mut out, &mut io::sink())
		.await
		.expect("every write succeeds");
	assert_eq!(out, b"row 1\nrow 2\n");
}

/// A flush that fails after a write went through is a failed copy, as a failed
/// write is: the output may not have reached the reader.
#[tokio::test]
async fn a_flush_that_fails_after_a_write_ends_the_copy_with_an_io_error() {
	let mut frames = stdout_frames(&[b"row 1\n"]);
	let err = copy_frames(&mut frames, &mut FlushFails, &mut io::sink())
		.await
		.expect_err("a flush that fails is not a success");
	assert!(
		matches!(&err, ComposeError::Io(e) if e.kind() == io::ErrorKind::StorageFull),
		"expected the flush error, got {err:?}"
	);
}

/// A stream error after a frame ends the copy with the Podman error, and the
/// frames after it are not written.
#[tokio::test]
async fn a_stream_error_ends_the_copy_and_later_frames_are_not_written() {
	let mut frames = futures_util::stream::iter(vec![
		Ok(LogOutput::StdOut {
			message: Bytes::from_static(b"row 1\n"),
		}),
		Err(PodmanError::Api {
			status: 500,
			message: "boom".to_string(),
		}),
		Ok(LogOutput::StdOut {
			message: Bytes::from_static(b"row 2\n"),
		}),
	]);
	let mut out: Vec<u8> = Vec::new();
	let err = copy_frames(&mut frames, &mut out, &mut io::sink())
		.await
		.expect_err("a broken stream is not a clean end");
	assert!(matches!(err, ComposeError::Podman(_)), "{err:?}");
	assert_eq!(out, b"row 1\n");
}

/// A stderr that cannot be written does not end the session: the stdout frames
/// after it are still delivered, and the command's status is still reported.
#[tokio::test]
async fn a_failed_stderr_write_does_not_end_the_copy() {
	let mut frames = futures_util::stream::iter(vec![
		Ok(LogOutput::StdErr {
			message: Bytes::from_static(b"warning\n"),
		}),
		Ok(LogOutput::StdOut {
			message: Bytes::from_static(b"row 1\n"),
		}),
	]);
	let mut out: Vec<u8> = Vec::new();
	copy_frames(&mut frames, &mut out, &mut ClosedTerminal)
		.await
		.expect("a closed stderr is not a failure of the session");
	assert_eq!(out, b"row 1\n");
}

/// A sink that takes every write and then finds its reader gone at the flush.
struct FlushFindsReaderGone;

impl Write for FlushFindsReaderGone {
	fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
		Ok(buf.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Err(io::Error::from(io::ErrorKind::BrokenPipe))
	}
}

/// A reader that closes between the last write and its flush is a closed reader:
/// the copy ends at once with 141, as it does when a write finds the reader gone.
#[tokio::test]
async fn a_flush_that_finds_the_reader_gone_ends_the_copy_with_141() {
	let mut frames = stdout_frames(&[b"row 1\n"]);
	let err = copy_frames(&mut frames, &mut FlushFindsReaderGone, &mut io::sink())
		.await
		.expect_err("a reader that closed at the flush stops the copy");
	assert!(matches!(err, ComposeError::RunExited(141)), "{err:?}");
}
