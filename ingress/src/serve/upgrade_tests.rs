use super::*;
use tokio::io::AsyncReadExt;
use tokio::task::JoinHandle;

use crate::request::testkit::policy;
use crate::serve::testkit::pair;

/// A relay under `extra`: the outer end of the client, the outer end of the upstream, and the relay.
async fn relaying(extra: &str, held: &'static [u8]) -> (TcpStream, TcpStream, JoinHandle<()>) {
	let (outer_client, mut client, _) = pair().await;
	let (mut upstream, outer_upstream, _) = pair().await;
	let limits = policy(extra).limits;
	let task = tokio::spawn(async move {
		run(&mut client, &mut upstream, b"", held, &limits).await;
	});
	(outer_client, outer_upstream, task)
}

async fn ends(task: JoinHandle<()>) {
	timeout(Duration::from_secs(10), task)
		.await
		.expect("the relay ends")
		.unwrap();
}

async fn take<const N: usize>(from: &mut TcpStream) -> [u8; N] {
	let mut got = [0; N];
	from.read_exact(&mut got).await.unwrap();
	got
}

#[tokio::test]
async fn held_bytes_go_first_and_then_both_ways() {
	let (mut client, mut upstream, task) = relaying("", b"early").await;
	assert_eq!(&take::<5>(&mut upstream).await, b"early");
	client.write_all(b"ping").await.unwrap();
	assert_eq!(&take::<4>(&mut upstream).await, b"ping");
	upstream.write_all(b"pong").await.unwrap();
	assert_eq!(&take::<4>(&mut client).await, b"pong");
	drop(client);
	drop(upstream);
	ends(task).await;
}

#[tokio::test]
async fn silence_ends_it() {
	let (_client, _upstream, task) = relaying("limit upgrade-idle-secs 1\n", b"").await;
	ends(task).await;
}

#[tokio::test]
async fn the_lifetime_ends_it_while_bytes_move() {
	let (mut client, _upstream, task) = relaying("limit upgrade-max-secs 1\n", b"").await;
	let talking = tokio::spawn(async move {
		while client.write_all(b"x").await.is_ok() {
			tokio::time::sleep(Duration::from_millis(100)).await;
		}
	});
	ends(task).await;
	talking.abort();
}

#[tokio::test]
async fn both_limits_off_keep_the_connection_open() {
	let extra = "limit upgrade-idle-secs off\nlimit upgrade-max-secs off\n";
	let (mut client, mut upstream, task) = relaying(extra, b"").await;
	tokio::time::sleep(Duration::from_secs(2)).await;
	assert!(!task.is_finished());
	client.write_all(b"ping").await.unwrap();
	assert_eq!(&take::<4>(&mut upstream).await, b"ping");
	drop(client);
	drop(upstream);
	ends(task).await;
}

#[tokio::test]
async fn the_lifetime_covers_the_handover() {
	let (_unread, mut client, _) = pair().await;
	let (mut upstream, _outer_upstream, _) = pair().await;
	let limits = policy("limit upgrade-max-secs 1\nlimit response-idle-secs off\n").limits;
	let first = vec![b'x'; 32 << 20];
	let task = tokio::spawn(async move {
		run(&mut client, &mut upstream, &first, b"", &limits).await;
	});
	ends(task).await;
}

#[tokio::test]
async fn a_half_close_is_passed_on() {
	let (mut client, mut upstream, task) = relaying("", b"").await;
	client.shutdown().await.unwrap();
	let mut got = Vec::new();
	upstream.read_to_end(&mut got).await.unwrap();
	upstream.write_all(b"late").await.unwrap();
	assert_eq!(&take::<4>(&mut client).await, b"late");
	drop(upstream);
	ends(task).await;
}

#[tokio::test]
async fn a_client_gone_before_the_101_stops_the_handover_and_reports_it() {
	// The client is reset, not merely closed: a close alone leaves the first write to succeed on Windows, which buffers
	// it, and only the next one fails. The reset is observed (the read reports it) before the handover writes.
	let (outer_client, mut client, _) = pair().await;
	outer_client.set_zero_linger().unwrap();
	drop(outer_client);
	let mut probe = [0u8; 1];
	assert!(client.read(&mut probe).await.is_err());
	let (mut upstream, mut outer_upstream, _) = pair().await;
	let limits = policy("").limits;
	let first = vec![b'x'; 32 * 1024 * 1024];
	assert!(!run(&mut client, &mut upstream, &first, b"early", &limits).await);
	let mut got = Vec::new();
	let _ = timeout(
		Duration::from_millis(200),
		outer_upstream.read_to_end(&mut got),
	)
	.await;
	assert!(got.is_empty());
}

// Unix only, and on purpose: the test relies on a client that never reads to fill the socket buffers before 32 MiB
// are written. Windows buffers far more than that on loopback, so the 101 is written inside the lifetime there and the
// answer is `true`. The filter runs in a Linux container, where the buffers are the size the test assumes.
#[cfg(unix)]
#[tokio::test]
async fn a_lifetime_that_ends_while_the_101_is_written_reports_false() {
	let (_outer_client, mut client, _) = pair().await;
	let (mut upstream, _outer_upstream, _) = pair().await;
	let limits = policy("limit upgrade-max-secs 1\nlimit response-idle-secs off\n").limits;
	let first = vec![b'x'; 32 * 1024 * 1024];
	assert!(!run(&mut client, &mut upstream, &first, b"", &limits).await);
}

#[tokio::test]
async fn an_upstream_gone_before_the_held_bytes_ends_with_the_client_as_a_half_close_is_passed_on()
{
	// A half-close is passed on (see `a_half_close_is_passed_on`), so the relay ends when the client closes too.
	let (outer_client, mut client, _) = pair().await;
	let (mut upstream, outer_upstream, _) = pair().await;
	drop(outer_upstream);
	let limits = policy("limit upgrade-idle-secs 5\n").limits;
	let closing = tokio::spawn(async move {
		tokio::time::sleep(Duration::from_millis(100)).await;
		drop(outer_client);
	});
	let started = std::time::Instant::now();
	assert!(
		run(
			&mut client,
			&mut upstream,
			b"HTTP/1.1 101 X\r\n\r\n",
			b"early",
			&limits
		)
		.await
	);
	assert!(started.elapsed() < Duration::from_secs(3));
	closing.await.unwrap();
}

#[tokio::test]
async fn an_upstream_that_never_reads_the_held_bytes_times_out_at_the_idle_limit() {
	let (_outer_client, mut client, _) = pair().await;
	let (mut upstream, _outer_upstream, _) = pair().await;
	let limits = policy("limit upgrade-idle-secs 1\n").limits;
	let held = vec![b'x'; 32 * 1024 * 1024];
	let started = std::time::Instant::now();
	assert!(run(&mut client, &mut upstream, b"", &held, &limits).await);
	assert!(started.elapsed() < Duration::from_secs(5));
}

#[tokio::test]
async fn a_lifetime_that_ends_after_the_101_went_out_still_reports_it_delivered() {
	let (mut outer_client, mut client, _) = pair().await;
	let (mut upstream, _outer_upstream, _) = pair().await;
	let limits = policy("limit upgrade-max-secs 1\n").limits;
	let head = b"HTTP/1.1 101 X\r\n\r\n";
	assert!(run(&mut client, &mut upstream, head, b"", &limits).await);
	let mut got = vec![0; head.len()];
	outer_client.read_exact(&mut got).await.unwrap();
	assert_eq!(got, head);
}
