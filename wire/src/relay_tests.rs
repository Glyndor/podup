use super::*;

use std::time::Duration;

use std::pin::Pin;
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

/// The longest any single wait in these tests may take before the test fails.
const WAIT: Duration = Duration::from_secs(10);

/// Two connected sockets: the connecting end first, the accepted end second.
async fn pair() -> (TcpStream, TcpStream) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let addr = listener.local_addr().unwrap();
	let connecting = TcpStream::connect(addr).await.unwrap();
	let (accepted, _) = listener.accept().await.unwrap();
	(connecting, accepted)
}

#[tokio::test]
async fn bytes_pass_both_ways_and_are_counted() {
	let (mut client_far, client_near) = pair().await;
	let (upstream_near, mut upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});

	client_far.write_all(b"hello").await.unwrap();
	let mut hello = [0u8; 5];
	timeout(WAIT, upstream_far.read_exact(&mut hello))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(&hello, b"hello");

	upstream_far.write_all(b"welcome").await.unwrap();
	let mut welcome = [0u8; 7];
	timeout(WAIT, client_far.read_exact(&mut welcome))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(&welcome, b"welcome");

	drop(client_far);
	drop(upstream_far);
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(
		relayed,
		Relayed {
			up: 5,
			down: 7,
			end: End::Closed
		}
	);
}

#[tokio::test]
async fn a_close_of_one_direction_is_passed_on_and_the_other_keeps_going() {
	let (mut client_far, client_near) = pair().await;
	let (upstream_near, mut upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});

	client_far.write_all(b"ask").await.unwrap();
	client_far.shutdown().await.unwrap();
	let mut ask = [0u8; 3];
	timeout(WAIT, upstream_far.read_exact(&mut ask))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(&ask, b"ask");
	let mut end_of_stream = [0u8; 1];
	let read = timeout(WAIT, upstream_far.read(&mut end_of_stream))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(
		read, 0,
		"the close of the client direction must reach the destination"
	);

	upstream_far.write_all(b"answer").await.unwrap();
	let mut answer = [0u8; 6];
	timeout(WAIT, client_far.read_exact(&mut answer))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(&answer, b"answer");

	drop(upstream_far);
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(
		relayed,
		Relayed {
			up: 3,
			down: 6,
			end: End::Closed
		}
	);
	drop(client_far);
}

#[tokio::test]
async fn silence_on_both_sides_ends_as_idle() {
	let (client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
	let started = std::time::Instant::now();
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(
			&mut client_near,
			&mut upstream_near,
			Duration::from_millis(150),
		)
		.await
	});

	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	let elapsed = started.elapsed();
	assert_eq!(
		relayed,
		Relayed {
			up: 0,
			down: 0,
			end: End::Idle
		}
	);
	assert!(
		elapsed >= Duration::from_millis(140),
		"ended after {elapsed:?}"
	);
	assert!(elapsed < Duration::from_secs(3), "ended after {elapsed:?}");
	drop(client_far);
	drop(upstream_far);
}

#[tokio::test]
async fn bytes_in_one_direction_keep_a_silent_side_alive() {
	let (mut client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
	let started = std::time::Instant::now();
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(
			&mut client_near,
			&mut upstream_near,
			Duration::from_millis(300),
		)
		.await
	});
	let writer = tokio::spawn(async move {
		let mut upstream_far = upstream_far;
		for _ in 0..15 {
			upstream_far.write_all(&[1u8]).await.unwrap();
			tokio::time::sleep(Duration::from_millis(60)).await;
		}
		upstream_far
	});

	let mut received = vec![0u8; 15];
	timeout(WAIT, client_far.read_exact(&mut received))
		.await
		.unwrap()
		.unwrap();
	assert!(received.iter().all(|byte| *byte == 1));

	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	let elapsed = started.elapsed();
	assert_eq!(
		relayed,
		Relayed {
			up: 0,
			down: 15,
			end: End::Idle
		}
	);
	assert!(
		elapsed >= Duration::from_millis(900),
		"cut after {elapsed:?}"
	);
	let upstream_far = timeout(WAIT, writer).await.unwrap().unwrap();
	drop(upstream_far);
	drop(client_far);
}

#[tokio::test]
async fn both_directions_run_at_the_same_time() {
	const SIZE: usize = 2 * 1024 * 1024;
	let (client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});

	let (client_read, client_write) = client_far.into_split();
	let (upstream_read, upstream_write) = upstream_far.into_split();
	let client_sender = tokio::spawn(async move {
		let mut client_write = client_write;
		client_write.write_all(&vec![7u8; SIZE]).await.unwrap();
		client_write.shutdown().await.unwrap();
	});
	let upstream_sender = tokio::spawn(async move {
		let mut upstream_write = upstream_write;
		upstream_write.write_all(&vec![7u8; SIZE]).await.unwrap();
		upstream_write.shutdown().await.unwrap();
	});
	let client_receiver = tokio::spawn(async move {
		let mut client_read = client_read;
		let mut got = Vec::new();
		client_read.read_to_end(&mut got).await.unwrap();
		got.len()
	});
	let upstream_receiver = tokio::spawn(async move {
		let mut upstream_read = upstream_read;
		let mut got = Vec::new();
		upstream_read.read_to_end(&mut got).await.unwrap();
		got.len()
	});

	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(
		relayed,
		Relayed {
			up: SIZE as u64,
			down: SIZE as u64,
			end: End::Closed
		}
	);
	assert_eq!(timeout(WAIT, client_receiver).await.unwrap().unwrap(), SIZE);
	assert_eq!(
		timeout(WAIT, upstream_receiver).await.unwrap().unwrap(),
		SIZE
	);
	timeout(WAIT, client_sender).await.unwrap().unwrap();
	timeout(WAIT, upstream_sender).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_destination_that_stops_reading_ends_as_idle() {
	const BLOCK: usize = 64 * 1024;
	const LIMIT: u64 = 64 * 1024 * 1024;
	let (client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(
			&mut client_near,
			&mut upstream_near,
			Duration::from_millis(300),
		)
		.await
	});
	let writer = tokio::spawn(async move {
		let mut client_far = client_far;
		let block = vec![3u8; BLOCK];
		let mut written: u64 = 0;
		while written < LIMIT {
			if client_far.write_all(&block).await.is_err() {
				break;
			}
			written += BLOCK as u64;
		}
		client_far
	});

	let started = std::time::Instant::now();
	let relayed = timeout(Duration::from_secs(8), task)
		.await
		.unwrap()
		.unwrap();
	assert!(started.elapsed() < Duration::from_secs(8));
	assert_eq!(relayed.end, End::Idle);
	assert!(
		relayed.up < LIMIT,
		"moved {} bytes into a reader that never read",
		relayed.up
	);
	writer.abort();
	drop(upstream_far);
}

#[test]
fn end_words() {
	assert_eq!(End::Closed.as_str(), "closed");
	assert_eq!(End::Idle.as_str(), "idle");
	assert_eq!(End::Client.as_str(), "client");
	assert_eq!(End::Upstream.as_str(), "upstream");
}

#[tokio::test]
async fn the_clock_counts_from_the_last_byte() {
	let clock = Clock::new();
	let fresh = clock.left(Duration::from_millis(200));
	assert!(
		fresh >= Duration::from_millis(150) && fresh <= Duration::from_millis(200),
		"left {fresh:?}"
	);

	tokio::time::sleep(Duration::from_millis(120)).await;
	clock.touch();
	let after_touch = clock.left(Duration::from_millis(200));
	assert!(
		after_touch > Duration::from_millis(150),
		"left {after_touch:?}"
	);

	tokio::time::sleep(Duration::from_millis(250)).await;
	assert!(clock.left(Duration::from_millis(200)).is_zero());
}

#[tokio::test]
async fn the_destination_may_close_its_side_first() {
	let (mut client_far, client_near) = pair().await;
	let (upstream_near, mut upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});

	upstream_far.shutdown().await.unwrap();
	client_far.write_all(b"tail").await.unwrap();
	let mut tail = [0u8; 4];
	timeout(WAIT, upstream_far.read_exact(&mut tail))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(&tail, b"tail");

	drop(client_far);
	drop(upstream_far);
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(
		relayed,
		Relayed {
			up: 4,
			down: 0,
			end: End::Closed
		}
	);
}

#[tokio::test]
async fn two_sides_that_say_nothing_and_close() {
	let (mut client_far, client_near) = pair().await;
	let (upstream_near, mut upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});

	client_far.shutdown().await.unwrap();
	upstream_far.shutdown().await.unwrap();
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(
		relayed,
		Relayed {
			up: 0,
			down: 0,
			end: End::Closed
		}
	);
}

#[tokio::test]
async fn a_client_that_stops_reading_ends_as_idle() {
	const BLOCK: usize = 64 * 1024;
	const LIMIT: u64 = 64 * 1024 * 1024;
	let (client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(
			&mut client_near,
			&mut upstream_near,
			Duration::from_millis(300),
		)
		.await
	});
	let writer = tokio::spawn(async move {
		let mut upstream_far = upstream_far;
		let block = vec![5u8; BLOCK];
		let mut written: u64 = 0;
		while written < LIMIT {
			if upstream_far.write_all(&block).await.is_err() {
				break;
			}
			written += BLOCK as u64;
		}
		upstream_far
	});

	let started = std::time::Instant::now();
	let relayed = timeout(Duration::from_secs(8), task)
		.await
		.unwrap()
		.unwrap();
	assert!(started.elapsed() < Duration::from_secs(8));
	assert_eq!(relayed.end, End::Idle);
	assert!(
		relayed.down < LIMIT,
		"moved {} bytes to a client that never read",
		relayed.down
	);
	writer.abort();
	drop(client_far);
}

#[tokio::test]
async fn bytes_cross_a_chunk_boundary_whole() {
	const FIRST: usize = 16 * 1024;
	const SECOND: usize = 16 * 1024 + 1;
	let (mut client_far, client_near) = pair().await;
	let (upstream_near, mut upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});
	let expected: Vec<u8> = (0..FIRST + SECOND).map(|i| (i % 251) as u8).collect();

	client_far.write_all(&expected[..FIRST]).await.unwrap();
	client_far.write_all(&expected[FIRST..]).await.unwrap();
	client_far.shutdown().await.unwrap();
	let mut got = Vec::new();
	timeout(WAIT, upstream_far.read_to_end(&mut got))
		.await
		.unwrap()
		.unwrap();
	assert!(got == expected, "the bytes differ or are missing");

	drop(upstream_far);
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(relayed.up, 32769);
	drop(client_far);
}

#[tokio::test]
#[allow(deprecated)]
async fn a_client_that_resets_ends_the_relay() {
	let (client_far, client_near) = pair().await;
	let (upstream_near, _upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});

	client_far.set_linger(Some(Duration::ZERO)).unwrap();
	drop(client_far);
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(relayed.end, End::Client);
}

#[tokio::test]
#[allow(deprecated)]
async fn a_destination_that_resets_ends_the_relay() {
	let (_client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
	let task = tokio::spawn(async move {
		let (mut client_near, mut upstream_near) = (client_near, upstream_near);
		relay(&mut client_near, &mut upstream_near, Duration::from_secs(5)).await
	});

	upstream_far.set_linger(Some(Duration::ZERO)).unwrap();
	drop(upstream_far);
	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(relayed.end, End::Upstream);
}

// Linux only: the client reads after the relay is gone, so what it has not received yet must still be delivered by the
// closed socket. That needs the drain to have taken all the client sent before the close, which depends on how the stack
// paces the upload; on Windows only the first 128 KiB arrived. The portable case reads while the relay is up.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn the_answer_reaches_a_client_that_is_still_sending() {
	const UPLOAD: usize = 512 * 1024;
	const ANSWER: usize = 1024 * 1024;
	let (client_far, client_near) = pair().await;
	let (upstream_near, upstream_far) = pair().await;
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
	// The client sends part of its request, keeps its side open and never reads the answer.
	let uploader = tokio::spawn(async move {
		upload_far.write_all(&vec![5u8; UPLOAD]).await.unwrap();
		upload_far
	});
	// The destination answers in full and keeps its side open.
	let answerer = tokio::spawn(async move {
		let mut upstream_far = upstream_far;
		upstream_far.write_all(&vec![9u8; ANSWER]).await.unwrap();
		upstream_far
	});

	let relayed = timeout(WAIT, task).await.unwrap().unwrap();
	assert_eq!(relayed.end, End::Idle);
	assert_eq!(relayed.down, ANSWER as u64);
	let mut got = Vec::new();
	timeout(WAIT, answer_far.read_to_end(&mut got))
		.await
		.unwrap()
		.unwrap();
	assert_eq!(got.len(), ANSWER);
	assert!(got.iter().all(|&byte| byte == 9));
	drop(uploader.await);
	drop(answerer.await);
}

/// A reader that never runs out: each read fills the buffer and counts what it gave.
struct Endless {
	given: usize,
}

impl AsyncRead for Endless {
	fn poll_read(
		mut self: Pin<&mut Self>,
		_: &mut Context<'_>,
		buf: &mut ReadBuf<'_>,
	) -> Poll<std::io::Result<()>> {
		let fill = buf.remaining();
		buf.put_slice(&vec![0u8; fill]);
		self.given += fill;
		Poll::Ready(Ok(()))
	}
}

#[tokio::test]
async fn the_drain_stops_at_its_byte_bound() {
	let mut endless = Endless { given: 0 };
	discard_leftover(&mut endless).await;
	assert_eq!(endless.given, DRAIN_BYTES);
}
