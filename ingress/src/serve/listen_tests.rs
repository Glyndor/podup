use super::*;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;

use crate::serve::testkit::shared;

const BAD: &[u8] = b"GET / HTTP/1.1\r\nHost: evil.test\r\n\r\n";

/// A filter under `extra` on a port of its own, and what stops it.
async fn started(extra: &str) -> (SocketAddr, oneshot::Sender<()>) {
	started_on(extra, 1).await
}

/// The same with the upstream on `port`.
async fn started_on(extra: &str, port: u16) -> (SocketAddr, oneshot::Sender<()>) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let address = listener.local_addr().unwrap();
	let (stop, stopped) = oneshot::channel::<()>();
	tokio::spawn(serve(shared(extra, port), listener, async {
		let _ = stopped.await;
	}));
	(address, stop)
}

async fn answer_of(address: SocketAddr, request: &[u8]) -> String {
	let mut client = TcpStream::connect(address).await.unwrap();
	client.write_all(request).await.unwrap();
	let mut got = String::new();
	let _ = client.read_to_string(&mut got).await;
	got
}

/// Holds a seat with half a head, checks that the next one gets `status`, and that the seat comes back.
async fn seat_is_held_and_returned(extra: &str, status: &str) {
	let (address, stop) = started(extra).await;
	let mut first = TcpStream::connect(address).await.unwrap();
	first.write_all(b"GET / HT").await.unwrap();
	sleep(Duration::from_millis(100)).await;
	let second = answer_of(address, BAD).await;
	assert!(second.starts_with(status), "{second}");
	drop(first);
	sleep(Duration::from_millis(200)).await;
	let third = answer_of(address, BAD).await;
	assert!(third.starts_with("HTTP/1.1 421 "), "{third}");
	let _ = stop.send(());
}

#[tokio::test]
async fn a_global_seat() {
	seat_is_held_and_returned("limit connections 1\n", "HTTP/1.1 503 ").await;
}

#[tokio::test]
async fn seats_come_back_after_a_refusal_and_after_a_dead_upstream() {
	let (address, stop) = started("limit connections 1\nlimit client-connections 1\n").await;
	let good: &[u8] = b"GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n";
	for (request, status) in [(BAD, "421"), (good, "503"), (BAD, "421")] {
		let got = answer_of(address, request).await;
		let want = format!("HTTP/1.1 {status} ");
		assert!(got.starts_with(&want), "{got}");
		sleep(Duration::from_millis(200)).await;
	}
	let _ = stop.send(());
}

const ONE: &str = "limit connections 1\nlimit client-connections 1\n";
const GOOD: &[u8] = b"GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n";

/// An upstream that reads once, then answers and waits, or resets when there is no answer.
async fn upstream(answer: Option<&'static [u8]>) -> (u16, oneshot::Receiver<()>) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let port = listener.local_addr().unwrap().port();
	let (heard, hearing) = oneshot::channel();
	tokio::spawn(async move {
		let (mut server, _) = listener.accept().await.unwrap();
		let mut got = [0; 4096];
		let _ = server.read(&mut got).await;
		let _ = heard.send(());
		match answer {
			Some(answer) => {
				let _ = server.write_all(answer).await;
				while matches!(server.read(&mut got).await, Ok(read) if read > 0) {}
			}
			None => server.set_zero_linger().unwrap(),
		}
	});
	(port, hearing)
}

/// The global seat and the client seat are free when a bad request gets as far as the policy.
async fn seats_are_free(address: SocketAddr) {
	sleep(Duration::from_millis(200)).await;
	let got = answer_of(address, BAD).await;
	assert!(got.starts_with("HTTP/1.1 421 "), "{got}");
}

#[tokio::test]
async fn seats_come_back_after_a_relayed_request() {
	let (port, _heard) = upstream(Some(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")).await;
	let (address, stop) = started_on(ONE, port).await;
	let got = answer_of(address, GOOD).await;
	assert!(got.starts_with("HTTP/1.1 200 "), "{got}");
	seats_are_free(address).await;
	let _ = stop.send(());
}

#[tokio::test]
async fn seats_come_back_after_a_client_reset() {
	let (port, heard) = upstream(Some(b"")).await;
	let (address, stop) = started_on(ONE, port).await;
	let mut client = TcpStream::connect(address).await.unwrap();
	let request = b"POST / HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 5\r\n\r\nab";
	client.write_all(request).await.unwrap();
	heard.await.unwrap();
	client.set_zero_linger().unwrap();
	drop(client);
	seats_are_free(address).await;
	let _ = stop.send(());
}

#[tokio::test]
async fn seats_come_back_after_an_upstream_reset() {
	let (port, _heard) = upstream(None).await;
	let (address, stop) = started_on(ONE, port).await;
	let got = answer_of(address, GOOD).await;
	assert!(got.starts_with("HTTP/1.1 502 "), "{got}");
	seats_are_free(address).await;
	let _ = stop.send(());
}

#[tokio::test]
async fn a_client_seat() {
	seat_is_held_and_returned("limit client-connections 1\n", "HTTP/1.1 429 ").await;
}
