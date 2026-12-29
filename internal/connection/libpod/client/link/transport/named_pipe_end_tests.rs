//! Tests of the state of a Windows named pipe after a shutdown has completed,
//! of a second shutdown, and of a flush that is not a shutdown.
#![cfg(windows)]

use std::io::ErrorKind;
use std::time::Duration;

use super::tests::{message_pair, read_bytes, read_end, within, HOLD};

/// A write after a completed shutdown is refused as a broken pipe, and its byte
/// never reaches the other end.
#[tokio::test]
async fn a_write_after_a_completed_shutdown_is_refused_and_never_arrives() {
	use tokio::io::{AsyncReadExt, AsyncWriteExt};
	use tokio::sync::oneshot;

	let (mut server, client) = message_pair().await;
	let (done_tx, done_rx) = oneshot::channel::<std::io::Result<()>>();
	let (release_tx, release_rx) = oneshot::channel::<()>();
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		stream.write_all(b"abc").await.expect("data is written");
		stream
			.shutdown()
			.await
			.expect("the shutdown completes after the read");
		let refused = stream.write_all(b"x").await;
		let _ = done_tx.send(refused);
		// The client stays open until the server has checked for a stray byte.
		let _ = release_rx.await;
	});

	assert_eq!(read_bytes(&mut server, 3, "reading the data").await, b"abc");
	read_end(&mut server, "reading the end of input").await;
	let refused = within("the write after the completed shutdown", done_rx)
		.await
		.expect("the writer reports the write");
	assert!(
		matches!(&refused, Err(e) if e.kind() == ErrorKind::BrokenPipe),
		"a write after a completed shutdown must be a broken pipe, got {refused:?}"
	);
	let stray = tokio::time::timeout(HOLD, server.read(&mut [0u8; 1])).await;
	assert!(stray.is_err(), "the refused byte reached the other end");
	let _ = release_tx.send(());
	within("the writer task", writer)
		.await
		.expect("writer task");
}

/// A second shutdown after a completed one returns at once and sends no second
/// empty message.
#[tokio::test]
async fn a_second_shutdown_after_a_completed_one_sends_no_second_end() {
	use tokio::io::{AsyncReadExt, AsyncWriteExt};
	use tokio::sync::oneshot;

	let (mut server, client) = message_pair().await;
	let (done_tx, done_rx) = oneshot::channel::<std::io::Result<()>>();
	let (release_tx, release_rx) = oneshot::channel::<()>();
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		stream.write_all(b"abc").await.expect("data is written");
		stream
			.shutdown()
			.await
			.expect("the first shutdown completes");
		let second = tokio::time::timeout(Duration::from_secs(5), stream.shutdown())
			.await
			.expect("the second shutdown returns within 5 s");
		let _ = done_tx.send(second);
		// The client stays open until the server has checked for a second end.
		let _ = release_rx.await;
	});

	assert_eq!(read_bytes(&mut server, 3, "reading the data").await, b"abc");
	read_end(&mut server, "reading the end of input").await;
	within("the second shutdown", done_rx)
		.await
		.expect("the writer reports the second shutdown")
		.expect("the second shutdown is Ok");
	let again = tokio::time::timeout(HOLD, server.read(&mut [0u8; 1])).await;
	assert!(again.is_err(), "a second empty message was sent");
	let _ = release_tx.send(());
	within("the writer task", writer)
		.await
		.expect("writer task");
}

/// The other end reads all the data before the first poll of the shutdown: the
/// shutdown still completes Ok, and the empty message follows the data.
#[tokio::test]
async fn a_shutdown_whose_data_was_read_before_it_started_still_sends_the_end() {
	use tokio::io::AsyncWriteExt;
	use tokio::sync::oneshot;

	let (mut server, client) = message_pair().await;
	let (go_tx, go_rx) = oneshot::channel::<()>();
	let (done_tx, done_rx) = oneshot::channel::<std::io::Result<()>>();
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		stream.write_all(b"abc").await.expect("data is written");
		// The first poll of the shutdown comes only after the server has read.
		go_rx.await.expect("the server sends the go");
		let _ = done_tx.send(stream.shutdown().await);
	});

	assert_eq!(
		read_bytes(&mut server, 3, "reading the data before the shutdown").await,
		b"abc"
	);
	go_tx.send(()).expect("the writer waits for the go");
	within("the shutdown after the data was read", done_rx)
		.await
		.expect("the writer reports the shutdown")
		.expect("the shutdown is Ok");
	read_end(&mut server, "reading the end of input").await;
	within("the writer task", writer)
		.await
		.expect("writer task");
}

/// The other end reads all the data and then closes its end: the shutdown
/// answers Ok within 5 s.
#[tokio::test]
async fn a_shutdown_answers_ok_when_the_other_end_reads_all_and_closes() {
	use tokio::io::AsyncWriteExt;
	use tokio::sync::oneshot;

	let (mut server, client) = message_pair().await;
	let (go_tx, go_rx) = oneshot::channel::<()>();
	let (done_tx, done_rx) = oneshot::channel::<std::io::Result<()>>();
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		stream.write_all(b"abc").await.expect("data is written");
		go_rx.await.expect("the server sends the go");
		let finished = tokio::time::timeout(Duration::from_secs(5), stream.shutdown())
			.await
			.expect("the shutdown finishes within 5 s");
		let _ = done_tx.send(finished);
	});

	go_tx.send(()).expect("the writer waits for the go");
	assert_eq!(read_bytes(&mut server, 3, "reading the data").await, b"abc");
	drop(server);
	let result = within("the shutdown after the other end closed", done_rx)
		.await
		.expect("the writer reports the shutdown");
	assert!(
		result.is_ok(),
		"a closed other end is not an error: {result:?}"
	);
	within("the writer task", writer)
		.await
		.expect("writer task");
}

/// A flush of written data sends no end of input: the other end gets the data
/// and then nothing.
#[tokio::test]
async fn a_flush_alone_sends_no_end_of_input() {
	use tokio::io::{AsyncReadExt, AsyncWriteExt};
	use tokio::sync::oneshot;

	let (mut server, client) = message_pair().await;
	let (done_tx, done_rx) = oneshot::channel::<std::io::Result<()>>();
	let (release_tx, release_rx) = oneshot::channel::<()>();
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		stream.write_all(b"abc").await.expect("data is written");
		let _ = done_tx.send(stream.flush().await);
		// The client stays open until the server has checked for an end.
		let _ = release_rx.await;
	});

	assert_eq!(read_bytes(&mut server, 3, "reading the data").await, b"abc");
	within("the flush", done_rx)
		.await
		.expect("the writer reports the flush")
		.expect("the flush is Ok");
	let stray = tokio::time::timeout(HOLD, server.read(&mut [0u8; 1])).await;
	assert!(stray.is_err(), "a flush sent an end of input");
	let _ = release_tx.send(());
	within("the writer task", writer)
		.await
		.expect("writer task");
}

/// A message of three bytes is taken whole by the read-ahead that starts when the
/// pipe is registered, so the pipe is empty before the server reads anything. The
/// shutdown then completes at once, and the data and the end arrive afterwards.
#[tokio::test]
async fn a_three_byte_message_is_read_ahead_and_the_shutdown_completes() {
	use tokio::io::AsyncWriteExt;

	let (mut server, client) = message_pair().await;
	let mut stream = super::PipeStream::new(client);
	stream.write_all(b"abc").await.expect("data is written");
	within(
		"the shutdown with the server not reading",
		stream.shutdown(),
	)
	.await
	.expect("the shutdown completes without a server read");
	assert_eq!(read_bytes(&mut server, 3, "reading the data").await, b"abc");
	read_end(&mut server, "reading the end of input").await;
}
