//! Tests of the end of input over a Windows named pipe: the drain against a
//! real message-mode server, and the waits of each step.
#![cfg(windows)]

use std::io::ErrorKind;

/// The longest any single wait of the Windows tests may take. A defect fails
/// with the step that waited, instead of hanging the CI job.
#[cfg(windows)]
const STEP_LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

/// How long a shutdown must stay pending while the other end has not read.
#[cfg(windows)]
pub(super) const HOLD: std::time::Duration = std::time::Duration::from_millis(200);

/// A new name for a pipe, unique within this process.
#[cfg(windows)]
fn fresh_pipe_name() -> String {
	static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
	let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
	format!(r"\\.\pipe\podup-drain-{}-{n}", std::process::id())
}

/// A message-mode server, connected to a client end. Its inbound buffer holds
/// the data the tests write before the server reads, so a write completes
/// without the server reading.
#[cfg(windows)]
pub(super) async fn message_pair() -> (
	tokio::net::windows::named_pipe::NamedPipeServer,
	tokio::net::windows::named_pipe::NamedPipeClient,
) {
	message_pair_out(None).await
}

/// Like `message_pair`, with the server's outbound buffer set to `out_buffer`
/// bytes when given.
#[cfg(windows)]
async fn message_pair_out(
	out_buffer: Option<u32>,
) -> (
	tokio::net::windows::named_pipe::NamedPipeServer,
	tokio::net::windows::named_pipe::NamedPipeClient,
) {
	use tokio::net::windows::named_pipe::{ClientOptions, PipeMode, ServerOptions};

	let name = fresh_pipe_name();
	let mut options = ServerOptions::new();
	options.pipe_mode(PipeMode::Message).in_buffer_size(4 << 20);
	if let Some(size) = out_buffer {
		options.out_buffer_size(size);
	}
	let server = options.create(&name).expect("message-mode server pipe");
	let client = ClientOptions::new().open(&name).expect("client end");
	server.connect().await.expect("client connects");
	(server, client)
}

/// Awaits `fut` for at most `STEP_LIMIT`; a step that does not finish fails by name.
#[cfg(windows)]
pub(super) async fn within<T>(step: &str, fut: impl std::future::Future<Output = T>) -> T {
	tokio::time::timeout(STEP_LIMIT, fut)
		.await
		.unwrap_or_else(|_| panic!("{step}: did not finish within 10 s"))
}

/// Checks that `fut` is still pending after `HOLD`.
#[cfg(windows)]
async fn still_pending<F: std::future::Future + Unpin>(step: &str, fut: &mut F) {
	assert!(
		tokio::time::timeout(HOLD, fut).await.is_err(),
		"{step}: finished before the other end had read"
	);
}

/// Reads whole messages until `want` bytes have arrived. An empty message before
/// that fails the test: it would end the input before the data is complete.
#[cfg(windows)]
pub(super) async fn read_bytes(
	server: &mut tokio::net::windows::named_pipe::NamedPipeServer,
	want: usize,
	step: &str,
) -> Vec<u8> {
	use tokio::io::AsyncReadExt;

	let mut got = Vec::new();
	let mut buf = vec![0u8; 4 << 20];
	while got.len() < want {
		let n = within(step, server.read(&mut buf))
			.await
			.expect("a read of the data");
		assert!(n > 0, "{step}: the empty message came before all the data");
		got.extend_from_slice(&buf[..n]);
	}
	got
}

/// Reads one message and checks that it is the empty message that ends the input.
#[cfg(windows)]
pub(super) async fn read_end(
	server: &mut tokio::net::windows::named_pipe::NamedPipeServer,
	step: &str,
) {
	use tokio::io::AsyncReadExt;

	let mut buf = vec![0u8; 4 << 20];
	let n = within(step, server.read(&mut buf))
		.await
		.expect("a read of the end");
	assert_eq!(n, 0, "{step}: expected the empty message, got data");
}

/// The bytes that `leave_unread` writes: three messages of 8 KiB.
#[cfg(windows)]
pub(super) const UNREAD: usize = 3 * 8192;

/// Writes three messages of 8 KiB that the other end has not read. The read-ahead
/// that mio starts when the pipe is registered holds 4 KiB, so it takes at most
/// part of the first message and the rest stays in the pipe: a flush or a
/// shutdown then waits for the other end. A message of a few bytes would be read
/// ahead whole, leave the pipe empty, and let a flush return at once.
#[cfg(windows)]
pub(super) async fn leave_unread<W: tokio::io::AsyncWrite + Unpin>(writer: &mut W) {
	use tokio::io::AsyncWriteExt;

	for _ in 0..3 {
		writer
			.write_all(&[7u8; 8192])
			.await
			.expect("an unread message is written");
	}
}

/// Reads once and checks that the pipe has ended.
///
/// The server's read reports a closed pipe as `Ok(0)`, because mio maps
/// `ERROR_BROKEN_PIPE` to end of file, so it looks the same as the empty
/// message. To tell them apart, a test keeps a client handle open and checks
/// that the read stays pending, and only then calls this.
#[cfg(windows)]
async fn read_closed(server: &mut tokio::net::windows::named_pipe::NamedPipeServer, step: &str) {
	use tokio::io::AsyncReadExt;

	let next = within(step, server.read(&mut [0u8; 1])).await;
	assert!(
		matches!(&next, Ok(0))
			|| matches!(&next, Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe),
		"{step}: expected the end of the pipe, got {next:?}"
	);
}

/// Writes each block through a `PipeStream`, then checks that the shutdown is
/// still pending while the server has not read. The server reads only after
/// that check, then sees every byte, and the shutdown completes after the read.
/// Only then does the server see the empty message. Without the drain the
/// shutdown would complete at once, before the server reads, so the
/// `still_pending` check fails.
#[cfg(windows)]
async fn writes_then_shutdown_with_a_slow_reader(sizes: &[usize], out_buffer: Option<u32>) {
	use tokio::io::AsyncWriteExt;
	use tokio::sync::oneshot;

	let (mut server, client) = message_pair_out(out_buffer).await;
	let blocks: Vec<Vec<u8>> = sizes
		.iter()
		.map(|&n| (0..n).map(|i| (i % 251) as u8).collect())
		.collect();
	let expected: Vec<u8> = blocks.concat();
	let (go_tx, go_rx) = oneshot::channel::<()>();
	let (done_tx, done_rx) = oneshot::channel::<()>();
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		for block in &blocks {
			stream.write_all(block).await.expect("block is written");
		}
		{
			let mut shutdown = Box::pin(stream.shutdown());
			still_pending("the shutdown before the other end read", &mut shutdown).await;
			go_tx.send(()).expect("the server waits for the go");
			within("the shutdown after the other end read", &mut shutdown)
				.await
				.expect("shutdown");
		}
		done_tx.send(()).expect("the server waits for the end");
	});

	within("the server's go", go_rx)
		.await
		.expect("the writer sends the go");
	let received = read_bytes(&mut server, expected.len(), "reading the data").await;
	assert_eq!(received, expected, "sizes {sizes:?}");
	within("the shutdown after all the data was read", done_rx)
		.await
		.expect("the writer reports the end");
	read_end(&mut server, "reading the end of input").await;
	within("the writer task", writer)
		.await
		.expect("writer task");
}

/// Data written before the shutdown arrives whole, the shutdown waits for the
/// other end's read, and the empty message comes after the data, for each
/// combination of block sizes, 20 times each.
#[cfg(windows)]
#[tokio::test]
async fn data_written_before_the_shutdown_arrives_before_the_end_of_input() {
	let combinations: [&[usize]; 5] = [&[1, 1], &[100, 100], &[8192, 1], &[8192, 8192, 1], &[8192]];
	for sizes in combinations {
		for _round in 0..20 {
			writes_then_shutdown_with_a_slow_reader(sizes, None).await;
		}
	}
}

/// The same as above for blocks of 8192, 8192 and 1 bytes, with the server's
/// outbound buffer at 4 KiB, 20 times.
#[cfg(windows)]
#[tokio::test]
async fn writes_with_a_4_kib_server_out_buffer_arrive_whole_then_the_end() {
	for _round in 0..20 {
		writes_then_shutdown_with_a_slow_reader(&[8192, 8192, 1], Some(4096)).await;
	}
}

/// Starts a drain and drops the stream at once, 200 times, with a server that
/// never reads and keeps its end open. Each drain thread ends on its own, and
/// the server then gets the data and the end of the pipe. No `PipeStream` is
/// involved, so nothing here can write an empty message. Without the repeated
/// cancel, a drop that lands after the drain thread's check of the flag leaves
/// the flush blocked and the pipe open.
#[cfg(windows)]
#[tokio::test]
async fn a_drain_dropped_as_it_starts_always_ends() {
	use super::drain::Drain;
	use std::sync::atomic::Ordering;
	use std::time::{Duration, Instant};

	for round in 0..200 {
		let (mut server, mut client) = message_pair().await;
		leave_unread(&mut client).await;
		let drain = Drain::start(&client).expect("the drain starts");
		let ended = drain.ended();
		let helper_ended = drain.helper_ended();
		drop(drain);
		drop(client);
		let started = Instant::now();
		while !ended.load(Ordering::SeqCst) || !helper_ended.load(Ordering::SeqCst) {
			assert!(
				started.elapsed() < Duration::from_secs(5),
				"round {round}: the drain thread or its helper did not end within 5 s (drain ended: {}, helper ended: {})",
				ended.load(Ordering::SeqCst),
				helper_ended.load(Ordering::SeqCst)
			);
			tokio::time::sleep(Duration::from_millis(10)).await;
		}
		assert_eq!(
			read_bytes(&mut server, UNREAD, "reading the data")
				.await
				.len(),
			UNREAD,
			"round {round}"
		);
		read_closed(&mut server, "reading after the client is gone").await;
	}
}

/// A shutdown abandoned while it drains, then a second one: the second finishes
/// once the other end reads, and the empty message arrives exactly once.
#[cfg(windows)]
#[tokio::test]
async fn a_shutdown_after_an_abandoned_one_sends_the_end_once() {
	use tokio::io::{AsyncReadExt, AsyncWriteExt};
	use tokio::sync::oneshot;

	let (mut server, client) = message_pair().await;
	let (go_tx, go_rx) = oneshot::channel::<()>();
	let (release_tx, release_rx) = oneshot::channel::<()>();
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		leave_unread(&mut stream).await;
		{
			let mut first = Box::pin(stream.shutdown());
			still_pending("the first shutdown while draining", &mut first).await;
		}
		go_tx.send(()).expect("the server waits for the go");
		within("the second shutdown", stream.shutdown())
			.await
			.expect("second shutdown");
		// The client stays open until the server has checked for a second end.
		let _ = release_rx.await;
	});

	within("the server's go", go_rx)
		.await
		.expect("the writer sends the go");
	assert_eq!(
		read_bytes(&mut server, UNREAD, "reading the data")
			.await
			.len(),
		UNREAD
	);
	read_end(&mut server, "reading the end of input").await;
	let again = tokio::time::timeout(HOLD, server.read(&mut [0u8; 1])).await;
	assert!(again.is_err(), "a second empty message was sent");
	let _ = release_tx.send(());
	within("the writer task", writer)
		.await
		.expect("writer task");
}

/// After a shutdown was abandoned while draining, a write is refused as a broken
/// pipe, and the bytes written before it still arrive.
#[cfg(windows)]
#[tokio::test]
async fn a_write_after_an_abandoned_shutdown_is_refused_and_the_data_arrives() {
	use tokio::io::AsyncWriteExt;
	use tokio::sync::oneshot;

	let (mut server, client) = message_pair().await;
	let (go_tx, go_rx) = oneshot::channel::<()>();
	let (release_tx, release_rx) = oneshot::channel::<()>();
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		leave_unread(&mut stream).await;
		{
			let mut first = Box::pin(stream.shutdown());
			still_pending("the abandoned shutdown", &mut first).await;
		}
		let refused = within(
			"the write after the abandoned shutdown",
			stream.write_all(b"x"),
		)
		.await;
		assert!(
			matches!(&refused, Err(e) if e.kind() == ErrorKind::BrokenPipe),
			"a write after the end began: {refused:?}"
		);
		go_tx.send(()).expect("the server waits for the go");
		within("the shutdown after the refused write", stream.shutdown())
			.await
			.expect("shutdown");
		let _ = release_rx.await;
	});

	within("the server's go", go_rx)
		.await
		.expect("the writer sends the go");
	assert_eq!(
		read_bytes(&mut server, UNREAD, "reading the data")
			.await
			.len(),
		UNREAD
	);
	read_end(&mut server, "reading the end of input").await;
	let _ = release_tx.send(());
	within("the writer task", writer)
		.await
		.expect("writer task");
}

/// A stream dropped while it drains sends no empty message: the other end gets
/// the data, then nothing while the pipe is still open, then its end.
///
/// The server reads only after the drop, because a read before it would end the
/// drain and let the shutdown complete. A second handle to the client end keeps
/// the pipe open, so that an empty message cannot be confused with the closing
/// of the pipe (see `read_closed`).
#[cfg(windows)]
#[tokio::test]
async fn a_drop_while_draining_sends_no_end_of_input() {
	use std::os::windows::io::AsHandle;
	use tokio::io::{AsyncReadExt, AsyncWriteExt};

	let (mut server, client) = message_pair().await;
	let held = client
		.as_handle()
		.try_clone_to_owned()
		.expect("a second handle to the client end");
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		leave_unread(&mut stream).await;
		{
			let mut first = Box::pin(stream.shutdown());
			still_pending("the shutdown while draining", &mut first).await;
		}
		drop(stream);
	});
	within("the writer task", writer)
		.await
		.expect("writer task");

	assert_eq!(
		read_bytes(&mut server, UNREAD, "reading the data")
			.await
			.len(),
		UNREAD
	);
	let stray = tokio::time::timeout(HOLD, server.read(&mut [0u8; 1])).await;
	assert!(stray.is_err(), "the empty message arrived after a drop");
	drop(held);
	read_closed(&mut server, "reading after the pipe is closed").await;
}

/// One megabyte written to a server that reads late arrives whole and in order,
/// then the end of input.
#[cfg(windows)]
#[tokio::test]
async fn one_mebibyte_to_a_slow_reader_arrives_whole_then_the_end() {
	use tokio::io::AsyncWriteExt;

	let (mut server, client) = message_pair().await;
	let data: Vec<u8> = (0..1usize << 20).map(|i| (i % 251) as u8).collect();
	let expected = data.clone();
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		stream
			.write_all(&data)
			.await
			.expect("the megabyte is written");
		within("the shutdown after the slow reader", stream.shutdown())
			.await
			.expect("shutdown");
	});

	tokio::time::sleep(std::time::Duration::from_millis(300)).await;
	let received = read_bytes(&mut server, expected.len(), "reading the megabyte").await;
	assert!(
		received == expected,
		"the megabyte arrived out of order or short"
	);
	read_end(&mut server, "reading the end of input").await;
	within("the writer task", writer)
		.await
		.expect("writer task");
}

/// When the server is gone without reading, the shutdown answers Ok at once
/// instead of waiting for a read that never comes.
#[cfg(windows)]
#[tokio::test]
async fn a_shutdown_returns_when_the_other_end_is_gone() {
	use tokio::io::AsyncWriteExt;

	let (server, client) = message_pair().await;
	let mut stream = super::PipeStream::new(client);
	stream
		.write_all(&[7u8; 8193])
		.await
		.expect("data is written");
	drop(server);
	let finished = tokio::time::timeout(std::time::Duration::from_secs(5), stream.shutdown())
		.await
		.expect("the shutdown finished in under 5 s");
	finished.expect("a gone server is not an error");
}

/// While the server holds its end open and never reads, the shutdown waits and
/// the client still reads what the server writes. Dropping the client returns
/// at once.
#[cfg(windows)]
#[tokio::test]
async fn a_server_that_never_reads_keeps_reads_working_and_the_drop_fast() {
	use tokio::io::{AsyncReadExt, AsyncWriteExt};

	let (mut server, client) = message_pair().await;
	let mut stream = super::PipeStream::new(client);
	leave_unread(&mut stream).await;
	let waiting = tokio::time::timeout(HOLD, stream.shutdown()).await;
	assert!(
		waiting.is_err(),
		"the shutdown waits while the server has not read"
	);

	server.write_all(b"hello").await.expect("the server writes");
	let mut buf = [0u8; 5];
	within(
		"the client reads the server's bytes",
		stream.read_exact(&mut buf),
	)
	.await
	.expect("the read");
	assert_eq!(&buf, b"hello");

	let started = std::time::Instant::now();
	drop(stream);
	assert!(
		started.elapsed() < std::time::Duration::from_secs(2),
		"dropping the client returns at once"
	);
}

/// Sizes around the 8 KiB buffer and a multi-megabyte input arrive whole over
/// a message pipe that ends with one empty message, and over a byte pipe.
#[cfg(windows)]
async fn pipe_round_trip(message_mode: bool, size: usize) -> (Vec<u8>, bool) {
	use tokio::io::{AsyncReadExt, AsyncWriteExt};
	use tokio::net::windows::named_pipe::{ClientOptions, PipeMode, ServerOptions};

	let mode = if message_mode {
		PipeMode::Message
	} else {
		PipeMode::Byte
	};
	let name = format!(
		r"\\.\pipe\podup-piped-{}-{size}-{message_mode}",
		std::process::id()
	);
	let mut server = ServerOptions::new()
		.pipe_mode(mode)
		.create(&name)
		.expect("server pipe");
	let client = ClientOptions::new().open(&name).expect("client end");
	server.connect().await.expect("client connects");

	let input: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
	let expected = input.clone();
	let writer = tokio::spawn(async move {
		let mut stream = super::PipeStream::new(client);
		stream.write_all(&input).await.expect("input is written");
		stream.shutdown().await.expect("first shutdown");
		stream.shutdown().await.expect("second shutdown");
	});

	// Reads end at the empty message, or when the writer's end closes the pipe.
	let mut received = Vec::new();
	let mut saw_end = false;
	let mut buf = vec![0u8; 4 << 20];
	loop {
		match server.read(&mut buf).await {
			Ok(0) => {
				saw_end = true;
				break;
			}
			Ok(n) => received.extend_from_slice(&buf[..n]),
			Err(e) if e.kind() == ErrorKind::BrokenPipe => break,
			Err(e) => panic!("read failed: {e}"),
		}
	}
	writer.await.expect("writer task");
	assert_eq!(
		received, expected,
		"size {size}, message mode {message_mode}"
	);
	(received, saw_end)
}

/// Sizes around the 8 KiB buffer and a multi-megabyte input arrive whole over
/// a message pipe that ends with one empty message, and over a byte pipe.
#[cfg(windows)]
#[tokio::test]
async fn every_input_size_arrives_over_a_named_pipe() {
	for message_mode in [true, false] {
		for size in [0usize, 1, 8 * 1024, 8 * 1024 + 1, 8_191, 16_385, 3_000_000] {
			let (_, saw_end) = tokio::time::timeout(
				std::time::Duration::from_secs(30),
				pipe_round_trip(message_mode, size),
			)
			.await
			.unwrap_or_else(|_| panic!("size {size}: the pipe did not finish"));
			if message_mode {
				assert!(saw_end, "size {size}: the end of input was not seen");
			}
		}
	}
}
