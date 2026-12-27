//! Tests for the end of input on a named pipe: which shutdown sends the empty
//! message, and that no other write is empty.
use super::{may_write, shutdown_action, write_after_end, Shutdown};
use std::io::ErrorKind;

/// A message-mode pipe that has not been shut down sends the end of input.
#[test]
fn a_message_pipe_sends_the_end_once() {
	assert_eq!(shutdown_action(true, false), Shutdown::SendEnd);
}

/// A byte-mode pipe cannot carry the end of input, so none is sent.
#[test]
fn a_byte_pipe_sends_no_end() {
	assert_eq!(shutdown_action(false, false), Shutdown::NotSignalable);
}

/// Once the end was sent, a second shutdown sends nothing, in either mode.
#[test]
fn a_second_shutdown_sends_nothing() {
	assert_eq!(shutdown_action(true, true), Shutdown::AlreadySent);
	assert_eq!(shutdown_action(false, true), Shutdown::AlreadySent);
}

/// An empty buffer is never written, because an empty message ends the input.
#[test]
fn an_empty_write_is_refused() {
	assert!(!may_write(0));
	assert!(may_write(1));
	assert!(may_write(8 * 1024));
}

/// Data over a message-mode pipe arrives whole, then exactly one empty message
/// ends the input. A second shutdown sends nothing more.
/// A write of data after the end of input is a broken pipe: the other end has
/// stopped reading, so the bytes would be lost. An empty write and a write
/// before the end are not refused.
#[test]
fn a_write_of_data_after_the_end_of_input_is_a_broken_pipe() {
	assert_eq!(write_after_end(true, 3), Some(ErrorKind::BrokenPipe));
	assert_eq!(write_after_end(true, 0), None);
	assert_eq!(write_after_end(false, 3), None);
}

#[cfg(windows)]
#[tokio::test]
async fn shutdown_sends_one_empty_message_after_the_data() {
	use tokio::io::{AsyncReadExt, AsyncWriteExt};
	use tokio::net::windows::named_pipe::{ClientOptions, PipeMode, ServerOptions};

	let name = format!(r"\\.\pipe\podup-end-of-input-{}", std::process::id());
	let mut server = ServerOptions::new()
		.pipe_mode(PipeMode::Message)
		.create(&name)
		.expect("message-mode server pipe");
	let client = ClientOptions::new().open(&name).expect("client end");
	server.connect().await.expect("client connects");

	let mut stream = super::PipeStream::new(client);
	stream.write_all(b"abc").await.expect("data is written");
	stream.shutdown().await.expect("first shutdown");
	stream.shutdown().await.expect("second shutdown");

	let mut buf = [0u8; 16];
	let n = server.read(&mut buf).await.expect("the data");
	assert_eq!(&buf[..n], b"abc");
	let n = server.read(&mut buf).await.expect("the end of input");
	assert_eq!(n, 0, "the end of input is an empty message");
}
