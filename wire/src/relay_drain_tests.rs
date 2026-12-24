use super::*;

use std::collections::VecDeque;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Instant;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, ReadBuf};
use tokio::time::timeout;

use crate::testkit::pair;

/// The longest any single wait in these tests may take before the test fails.
const WAIT: Duration = Duration::from_secs(10);

#[tokio::test]
#[allow(deprecated)]
async fn a_destination_reset_bounds_the_drain_in_total_not_per_read() {
	let (client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});

	upstream_far.set_linger(Some(Duration::ZERO)).unwrap();
	drop(upstream_far);
	// The client writes one byte every 50 ms for five seconds. Every read succeeds, so only a bound on the whole drain
	// ends it before the five seconds are over.
	tokio::time::sleep(Duration::from_millis(50)).await;
	let (_client_read, mut client_write) = client_far.into_split();
	let trickle = tokio::spawn(async move {
		for _ in 0..100 {
			if client_write.write_all(b"x").await.is_err() {
				break;
			}
			tokio::time::sleep(Duration::from_millis(50)).await;
		}
	});

	let started = Instant::now();
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	let took = started.elapsed();
	trickle.abort();
	assert!(took < Duration::from_secs(3), "the drain took {took:?}");
	assert_eq!(relayed.end, End::Upstream);
	assert_eq!(relayed.up, 0);
}

#[tokio::test]
#[allow(deprecated)]
async fn a_destination_reset_ends_the_client_with_a_clean_end() {
	let (client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});

	upstream_far.set_linger(Some(Duration::ZERO)).unwrap();
	drop(upstream_far);
	let (mut answer_far, _upload_far) = client_far.into_split();
	let mut got = Vec::new();
	timeout(WAIT, answer_far.read_to_end(&mut got))
		.await
		.unwrap()
		.unwrap();
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(relayed.end, End::Upstream);
	assert!(got.is_empty(), "{got:?}");
}

#[tokio::test]
async fn an_idle_end_with_a_client_still_sending_counts_none_of_the_drain() {
	let (client_far, client_near) = pair().await;
	let (upstream_near, _upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(
			&mut client_near,
			&mut upstream_near,
			Duration::from_millis(300),
		)
		.await
	});

	// The client stays silent past the idle limit, then keeps sending 64 KiB every 50 ms.
	let (_client_read, mut client_write) = client_far.into_split();
	let sender = tokio::spawn(async move {
		tokio::time::sleep(Duration::from_millis(400)).await;
		let block = vec![3u8; 64 * 1024];
		for _ in 0..60 {
			if client_write.write_all(&block).await.is_err() {
				break;
			}
			tokio::time::sleep(Duration::from_millis(50)).await;
		}
	});

	let started = Instant::now();
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	let took = started.elapsed();
	sender.abort();
	assert!(took < Duration::from_secs(3), "the relay took {took:?}");
	assert_eq!(relayed.end, End::Idle);
	assert_eq!(relayed.up, 0);
	assert_eq!(relayed.down, 0);
}

/// One step of a scripted reader: some bytes, the end of the stream, or a reset.
enum Step {
	Bytes(usize),
	Eof,
	Reset,
}

/// A reader that follows its script one read at a time and counts the reads it gets. After the script it ends.
struct Scripted {
	steps: VecDeque<Step>,
	reads: usize,
	given: usize,
}

impl Scripted {
	fn new(steps: Vec<Step>) -> Scripted {
		Scripted {
			steps: steps.into(),
			reads: 0,
			given: 0,
		}
	}
}

impl AsyncRead for Scripted {
	fn poll_read(
		mut self: Pin<&mut Self>,
		_: &mut Context<'_>,
		buf: &mut ReadBuf<'_>,
	) -> Poll<io::Result<()>> {
		self.reads += 1;
		match self.steps.pop_front() {
			Some(Step::Bytes(count)) => {
				let fill = count.min(buf.remaining());
				buf.put_slice(&vec![7u8; fill]);
				self.given += fill;
				Poll::Ready(Ok(()))
			}
			Some(Step::Reset) => Poll::Ready(Err(io::ErrorKind::ConnectionReset.into())),
			Some(Step::Eof) | None => Poll::Ready(Ok(())),
		}
	}
}

#[tokio::test]
async fn a_reader_that_ends_at_once_is_left_after_one_read() {
	let mut reader = Scripted::new(vec![Step::Eof]);
	let started = Instant::now();
	discard_leftover(&mut reader).await;
	assert!(started.elapsed() < DRAIN_TIME / 2);
	assert_eq!(reader.reads, 1);
	assert_eq!(reader.given, 0);
}

#[tokio::test]
async fn a_reader_that_resets_at_once_is_left_after_one_read() {
	let mut reader = Scripted::new(vec![Step::Reset]);
	let started = Instant::now();
	discard_leftover(&mut reader).await;
	assert!(started.elapsed() < DRAIN_TIME / 2);
	assert_eq!(reader.reads, 1);
	assert_eq!(reader.given, 0);
}

#[tokio::test]
async fn a_reader_that_gives_ten_bytes_and_then_ends_is_left_after_them() {
	let mut reader = Scripted::new(vec![Step::Bytes(10), Step::Eof]);
	discard_leftover(&mut reader).await;
	assert_eq!(reader.given, 10);
	assert_eq!(reader.reads, 2);
}

#[tokio::test]
async fn a_destination_that_never_reads_gets_what_the_relay_took() {
	const UPLOAD: usize = 8 * 1024 * 1024;
	const ANSWER: usize = 4096;
	let (client_far, client_near) = pair().await;
	let (upstream_near, mut upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(
			&mut client_near,
			&mut upstream_near,
			Duration::from_millis(300),
		)
		.await
	});
	let (mut answer_far, mut upload_far) = client_far.into_split();
	// The write fails once the relay has closed its socket; that is expected here.
	let uploader = tokio::spawn(async move {
		let _ = upload_far.write_all(&vec![5u8; UPLOAD]).await;
	});
	// The destination writes its answer and never reads the request.
	upstream_far.write_all(&vec![9u8; ANSWER]).await.unwrap();

	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(relayed.end, End::Idle);
	let mut received = Vec::new();
	timeout(WAIT, upstream_far.read_to_end(&mut received))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(received.len() as u64, relayed.up);

	let mut got = Vec::new();
	let read = timeout(WAIT, answer_far.read_to_end(&mut got))
		.await
		.unwrap();
	assert_eq!(got.len(), ANSWER);
	assert!(got.iter().all(|&byte| byte == 9));
	assert!(read.is_ok(), "{read:?}");
	uploader.abort();
}

#[tokio::test]
#[allow(deprecated)]
async fn a_caller_that_cancels_during_the_drain_is_left_at_once() {
	let (client_far, mut client_near) = pair().await;
	let (mut upstream_near, upstream_far) = pair().await;
	let tasks_before = tokio::runtime::Handle::current()
		.metrics()
		.num_alive_tasks();
	// The destination resets, so the relay ends and moves on to the drain. The client keeps sending a byte every 50 ms,
	// which keeps the drain going (a gap of 100 ms ends it); the caller gives up at 500 ms, well inside `DRAIN_TIME`.
	let upstream_far = upstream_far;
	upstream_far.set_linger(Some(Duration::ZERO)).unwrap();
	drop(upstream_far);
	let (_answer, mut upload) = client_far.into_split();
	let trickle = tokio::spawn(async move {
		for _ in 0..40 {
			if upload.write_all(b"x").await.is_err() {
				break;
			}
			tokio::time::sleep(Duration::from_millis(50)).await;
		}
	});
	let started = Instant::now();
	let cancelled = timeout(
		Duration::from_millis(500),
		relay(
			&mut client_near,
			&mut upstream_near,
			Duration::from_millis(50),
		),
	)
	.await;
	let took = started.elapsed();
	assert!(cancelled.is_err(), "the relay ended by itself");
	assert!(took < DRAIN_TIME, "the cancelled relay took {took:?}");
	// The relay starts no task, so the count of live tasks is what it was before.
	assert_eq!(
		tokio::runtime::Handle::current()
			.metrics()
			.num_alive_tasks(),
		tasks_before + 1
	);
	// Both sockets are free again: the caller can use them.
	client_near.write_all(b"x").await.unwrap();
	trickle.abort();
}

#[tokio::test]
#[allow(deprecated)]
async fn a_destination_that_resets_does_not_hold_the_client_for_the_whole_drain() {
	let (client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});
	upstream_far.set_linger(Some(Duration::ZERO)).unwrap();
	drop(upstream_far);
	let (_answer, mut upload) = client_far.into_split();
	upload.write_all(b"GET / HTTP/1.1\r\n\r\n").await.unwrap();
	let started = Instant::now();
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	let took = started.elapsed();
	assert_eq!(relayed.end, End::Upstream);
	assert!(took < Duration::from_millis(200), "the relay took {took:?}");
}

#[tokio::test]
#[allow(deprecated)]
async fn a_client_that_keeps_sending_is_cut_at_the_byte_bound_and_still_sees_a_clean_end() {
	let (client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});
	upstream_far.set_linger(Some(Duration::ZERO)).unwrap();
	drop(upstream_far);
	let (mut answer, mut upload) = client_far.into_split();
	let sender = tokio::spawn(async move {
		let _ = upload.write_all(&vec![b'x'; 2 * 1024 * 1024]).await;
	});
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(relayed.end, End::Upstream);
	let mut got = Vec::new();
	timeout(WAIT, answer.read_to_end(&mut got))
		.await
		.unwrap()
		.unwrap();
	assert!(got.is_empty(), "{} bytes after the end", got.len());
	sender.abort();
}

#[tokio::test]
async fn a_relay_cancelled_while_it_waits_leaves_both_sockets_usable() {
	let (client_far, mut client_near) = pair().await;
	let (upstream_near, mut upstream_far) = pair().await;
	let mut upstream_near = upstream_near;
	let mut client_far = client_far;
	let cancelled = timeout(
		Duration::from_millis(100),
		relay(
			&mut client_near,
			&mut upstream_near,
			Duration::from_secs(60),
		),
	)
	.await;
	assert!(cancelled.is_err());
	client_near.write_all(b"up").await.unwrap();
	let mut got = [0u8; 2];
	timeout(WAIT, client_far.read_exact(&mut got))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(&got, b"up");
	upstream_near.write_all(b"down").await.unwrap();
	let mut back = [0u8; 4];
	timeout(WAIT, upstream_far.read_exact(&mut back))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(&back, b"down");
}
