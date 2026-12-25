use super::*;

use std::future::Future;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::serve::testkit::{listener, quick, rules, Fake};
use crate::serve::Limits;

/// The output of a sink, which a test can read back while the writer thread still holds it.
#[derive(Clone, Default)]
pub(super) struct Out(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Out {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		let mut bytes = self.0.lock().expect("the output is not poisoned");
		bytes.extend_from_slice(buf);
		Ok(buf.len())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

impl Out {
	/// Everything written so far, as text.
	fn text(&self) -> String {
		let bytes = self.0.lock().expect("the output is not poisoned");
		String::from_utf8_lossy(&bytes).into_owned()
	}
}

/// A proxy serving on one listener, with what a test needs to reach it.
pub(super) struct Running {
	pub(super) address: SocketAddr,
	pub(super) doors: Arc<Doors<Fake>>,
	pub(super) out: Out,
	pub(super) stop: oneshot::Sender<()>,
	pub(super) served: JoinHandle<usize>,
}

/// Starts a proxy on the proxy port.
pub(super) async fn start(rules_body: &str, fake: Fake, outbound: &str, limits: Limits) -> Running {
	start_at(rules_body, fake, outbound, limits, Door::Proxy).await
}

/// Starts a proxy whose only listener leads to `door`.
pub(super) async fn start_at(
	rules_body: &str,
	fake: Fake,
	outbound: &str,
	limits: Limits,
	door: Door,
) -> Running {
	let (bound, address) = listener().await;
	let out = Out::default();
	let (sink, _writer) = Sink::with_queue(out.clone(), 64);
	let shared = Shared {
		rules: rules(rules_body),
		outside: fake,
		limits,
	};
	let outbound: IpAddr = outbound.parse().expect("the outbound address parses");
	let doors = Doors::new(shared, outbound, sink);
	let (stop, receiver) = oneshot::channel();
	let served = tokio::spawn(serve(doors.clone(), vec![(bound, door)], async {
		let _ = receiver.await;
	}));
	Running {
		address,
		doors,
		out,
		stop,
		served,
	}
}

/// Waits for a step of a test, which must end within 10 seconds.
pub(super) async fn within<T>(step: impl Future<Output = T>) -> T {
	timeout(Duration::from_secs(10), step)
		.await
		.expect("the step finished within 10 seconds")
}

/// Waits until the output has at least `wanted` lines, up to 5 seconds, and returns them. The writer is a thread,
/// so a line shows up a moment after it was sent.
async fn lines(out: &Out, wanted: usize) -> Vec<String> {
	let wait = async {
		loop {
			let text = out.text();
			let found: Vec<String> = text.lines().map(str::to_string).collect();
			if found.len() >= wanted {
				return found;
			}
			sleep(Duration::from_millis(10)).await;
		}
	};
	timeout(Duration::from_secs(5), wait)
		.await
		.expect("the expected log lines arrived")
}

/// Reads to the end of the stream, or to the first read error, and returns the bytes it had.
pub(super) async fn read_all(stream: &mut TcpStream) -> Vec<u8> {
	let mut bytes = Vec::new();
	let mut chunk = [0u8; 1024];
	loop {
		match within(stream.read(&mut chunk)).await {
			Ok(0) | Err(_) => return bytes,
			Ok(read) => bytes.extend_from_slice(&chunk[..read]),
		}
	}
}

/// Reads one head, up to and including its blank line, or less if the stream ends first.
async fn read_head(stream: &mut TcpStream) -> Vec<u8> {
	let mut bytes = Vec::new();
	let mut byte = [0u8; 1];
	while !bytes.ends_with(b"\r\n\r\n") {
		match within(stream.read(&mut byte)).await {
			Ok(1) => bytes.push(byte[0]),
			_ => break,
		}
	}
	bytes
}

/// Connects to the proxy and asks for `target`, and returns the client with the answer it got.
pub(super) async fn ask(address: SocketAddr, target: &str) -> (TcpStream, Vec<u8>) {
	let mut client = within(TcpStream::connect(address))
		.await
		.expect("the proxy accepts");
	let head = format!("CONNECT {target} HTTP/1.1\r\n\r\n");
	let _ = within(client.write_all(head.as_bytes())).await;
	let answer = read_head(&mut client).await;
	(client, answer)
}

/// Opens a tunnel to `target` through the proxy and accepts it at `destination`.
pub(super) async fn tunnel(
	running: &Running,
	destination: &TcpListener,
	target: &str,
) -> (TcpStream, TcpStream) {
	let (client, answer) = ask(running.address, target).await;
	assert!(answer.starts_with(b"HTTP/1.1 200"), "answer: {answer:?}");
	let (upstream, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	(client, upstream)
}

/// Waits until no connection is served.
pub(super) async fn wait_until_idle(running: &Running) {
	within(async {
		while running.doors.open() != 0 {
			sleep(Duration::from_millis(10)).await;
		}
	})
	.await;
}

/// A client that sends a valid head is closed at the door: no byte comes back, the log says why, and no name was
/// looked up.
async fn assert_turned_away(running: &Running, reason: &str) {
	let mut client = within(TcpStream::connect(running.address))
		.await
		.expect("the proxy accepts");
	let _ = within(client.write_all(b"CONNECT example.org:443 HTTP/1.1\r\n\r\n")).await;
	assert!(read_all(&mut client).await.is_empty());
	let logged = lines(&running.out, 1).await;
	assert_eq!(logged.len(), 1, "log: {logged:?}");
	assert!(
		logged[0].contains(r#""event":"refused""#),
		"log: {logged:?}"
	);
	assert!(
		logged[0].contains(&format!(r#""reason":"{reason}""#)),
		"log: {logged:?}"
	);
	assert!(
		logged[0].contains(r#""client":"127.0.0.1""#),
		"log: {logged:?}"
	);
	assert_eq!(running.doors.shared.outside.lookups(), 0);
}

/// The fake network of the examples: `example.org` resolves to the public address, which is routed to `to`.
pub(super) fn example_network(to: SocketAddr) -> Fake {
	Fake::default()
		.name("example.org", &["93.184.216.34"])
		.route("93.184.216.34:443", to)
}

#[tokio::test]
async fn a_connection_is_served_and_logged() {
	let (destination, to) = listener().await;
	let running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		quick(),
	)
	.await;
	let (mut client, mut upstream) = tunnel(&running, &destination, "example.org:443").await;
	within(client.write_all(b"ping"))
		.await
		.expect("the client writes");
	let mut ping = [0u8; 4];
	within(upstream.read_exact(&mut ping))
		.await
		.expect("the destination reads");
	assert_eq!(&ping, b"ping");
	drop(client);
	drop(upstream);
	let logged = lines(&running.out, 1).await;
	assert_eq!(logged.len(), 1, "log: {logged:?}");
	let line = &logged[0];
	assert!(line.contains(r#""event":"connect""#), "log: {line}");
	assert!(line.contains(r#""client":"127.0.0.1""#), "log: {line}");
	assert!(line.contains(r#""host":"example.org""#), "log: {line}");
	assert!(line.contains(r#""verdict":"allowed""#), "log: {line}");
	assert!(line.contains(r#""up":4"#), "log: {line}");
	assert!(line.ends_with('}'), "log: {line}");
}

#[tokio::test]
async fn a_client_answered_from_the_outbound_address_is_closed_unread() {
	let fake = Fake::default().answers_from("10.89.50.2");
	let running = start("allow example.org 443\n", fake, "10.89.50.2", quick()).await;
	assert_turned_away(&running, "outside").await;
}

#[tokio::test]
async fn a_client_with_no_way_back_is_closed_unread() {
	let fake = Fake::default().no_way_back();
	let running = start("allow example.org 443\n", fake, "10.89.50.2", quick()).await;
	assert_turned_away(&running, "outside").await;
}

#[tokio::test]
async fn a_client_that_connected_to_the_outbound_address_is_closed_unread() {
	let running = start(
		"allow example.org 443\n",
		Fake::default(),
		"127.0.0.1",
		quick(),
	)
	.await;
	assert_turned_away(&running, "outside").await;
}

#[tokio::test]
async fn a_full_proxy_closes_the_next_connection() {
	let (destination, to) = listener().await;
	let limits = Limits {
		idle: Duration::from_secs(5),
		connections: 1,
		..quick()
	};
	let running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		limits,
	)
	.await;
	let (first_client, first_upstream) = tunnel(&running, &destination, "example.org:443").await;
	assert_eq!(running.doors.open(), 1);

	let mut second = within(TcpStream::connect(running.address))
		.await
		.expect("the proxy accepts");
	let _ = within(second.write_all(b"CONNECT example.org:443 HTTP/1.1\r\n\r\n")).await;
	assert!(read_all(&mut second).await.is_empty());
	let logged = lines(&running.out, 1).await;
	assert!(
		logged[0].contains(r#""event":"refused""#),
		"log: {logged:?}"
	);
	assert!(logged[0].contains(r#""reason":"busy""#), "log: {logged:?}");

	drop(first_client);
	drop(first_upstream);
	wait_until_idle(&running).await;
	let (third_client, third_upstream) = tunnel(&running, &destination, "example.org:443").await;
	drop(third_client);
	drop(third_upstream);
}

#[tokio::test]
async fn the_seat_is_freed_when_a_connection_is_refused_by_the_rules() {
	let (destination, to) = listener().await;
	let limits = Limits {
		connections: 1,
		..quick()
	};
	let running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		limits,
	)
	.await;
	let (refused, answer) = ask(running.address, "other.example:443").await;
	assert!(answer.starts_with(b"HTTP/1.1 403"), "answer: {answer:?}");
	drop(refused);
	wait_until_idle(&running).await;
	let (client, upstream) = tunnel(&running, &destination, "example.org:443").await;
	drop(client);
	drop(upstream);
}

#[tokio::test]
async fn stopping_with_nothing_open_is_clean() {
	let running = start(
		"allow example.org 443\n",
		Fake::default(),
		"10.89.50.2",
		quick(),
	)
	.await;
	let address = running.address;
	running.stop.send(()).expect("the proxy is still running");
	let finished = timeout(Duration::from_secs(1), running.served)
		.await
		.expect("the proxy stopped within 1 second")
		.expect("the proxy task did not panic");
	assert_eq!(finished, 0);
	match TcpStream::connect(address).await {
		Err(_) => {}
		Ok(mut stream) => assert!(read_all(&mut stream).await.is_empty()),
	}
}

#[tokio::test]
async fn stopping_waits_for_an_open_connection_to_end() {
	let (destination, to) = listener().await;
	let limits = Limits {
		drain: Duration::from_secs(5),
		idle: Duration::from_secs(10),
		..quick()
	};
	let running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		limits,
	)
	.await;
	let (client, upstream) = tunnel(&running, &destination, "example.org:443").await;
	let began = tokio::time::Instant::now();
	running.stop.send(()).expect("the proxy is still running");
	sleep(Duration::from_millis(200)).await;
	drop(client);
	drop(upstream);
	let finished = within(running.served)
		.await
		.expect("the proxy task did not panic");
	assert_eq!(finished, 0);
	assert!(
		began.elapsed() < Duration::from_secs(4),
		"took {:?}",
		began.elapsed()
	);
}

#[tokio::test]
async fn stopping_does_not_wait_past_the_limit() {
	let (destination, to) = listener().await;
	let limits = Limits {
		drain: Duration::from_millis(300),
		idle: Duration::from_secs(5),
		..quick()
	};
	let running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		limits,
	)
	.await;
	let (mut client, upstream) = tunnel(&running, &destination, "example.org:443").await;
	let began = tokio::time::Instant::now();
	running.stop.send(()).expect("the proxy is still running");
	let finished = within(running.served)
		.await
		.expect("the proxy task did not panic");
	let waited = began.elapsed();
	assert_eq!(finished, 1);
	assert!(waited >= Duration::from_millis(250), "waited {waited:?}");
	assert!(waited < Duration::from_secs(5), "waited {waited:?}");
	assert!(read_all(&mut client).await.is_empty());
	within(async {
		while running.doors.open() != 0 {
			sleep(Duration::from_millis(10)).await;
		}
	})
	.await;
	drop(client);
	drop(upstream);
}

#[tokio::test]
async fn a_forward_door_is_served() {
	let (destination, to) = listener().await;
	let fake = Fake::default()
		.name("db.example.org", &["93.184.216.34"])
		.route("93.184.216.34:5432", to);
	let forward = rules("forward 5432 db.example.org 5432\n").forwards()[0].clone();
	let running = start_at(
		"forward 5432 db.example.org 5432\n",
		fake,
		"10.89.50.2",
		quick(),
		Door::Forward(forward),
	)
	.await;
	let mut client = within(TcpStream::connect(running.address))
		.await
		.expect("the forward accepts");
	within(client.write_all(b"hello"))
		.await
		.expect("the client writes");
	let (mut upstream, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	let mut hello = [0u8; 5];
	within(upstream.read_exact(&mut hello))
		.await
		.expect("the destination reads");
	assert_eq!(&hello, b"hello");
	drop(client);
	drop(upstream);
	let logged = lines(&running.out, 1).await;
	let line = &logged[0];
	assert!(line.contains(r#""event":"forward""#), "log: {line}");
	assert!(line.contains(r#""host":"db.example.org""#), "log: {line}");
	assert!(line.contains(r#""up":5"#), "log: {line}");
}

#[test]
fn the_line_of_a_connection_turned_away() {
	let client: IpAddr = "::ffff:10.0.0.5".parse().unwrap();
	let line = turned_away(client, "busy");
	assert!(line.starts_with("{\"v\":1,\"time\":"), "line: {line}");
	assert!(
		line.contains(r#""event":"refused","client":"10.0.0.5","reason":"busy""#),
		"line: {line}"
	);
	assert!(line.ends_with("}\n"), "line: {line}");
}

#[tokio::test]
async fn the_outside_is_judged_before_the_room() {
	let limits = Limits {
		connections: 1,
		..quick()
	};
	let fake = Fake::default().answers_from("10.89.50.2");
	let running = start("allow example.org 443\n", fake, "10.89.50.2", limits).await;
	assert_turned_away(&running, "outside").await;
	assert_eq!(running.doors.open(), 0);
}

#[tokio::test]
async fn a_full_proxy_looks_nothing_up() {
	let (destination, to) = listener().await;
	let limits = Limits {
		idle: Duration::from_secs(5),
		connections: 1,
		..quick()
	};
	let running = start(
		"allow example.org 443\n",
		example_network(to),
		"10.89.50.2",
		limits,
	)
	.await;
	let (first_client, first_upstream) = tunnel(&running, &destination, "example.org:443").await;
	let mut second = within(TcpStream::connect(running.address))
		.await
		.expect("the proxy accepts");
	let _ = within(second.write_all(b"CONNECT example.org:443 HTTP/1.1\r\n\r\n")).await;
	assert!(read_all(&mut second).await.is_empty());
	let logged = lines(&running.out, 1).await;
	assert!(logged[0].contains(r#""reason":"busy""#), "log: {logged:?}");
	assert_eq!(running.doors.shared.outside.lookups(), 1);
	drop(first_client);
	drop(first_upstream);
}

#[tokio::test]
async fn a_forward_door_turns_the_outside_away() {
	let fake = Fake::default().answers_from("10.89.50.2");
	let forward = rules("forward 5432 db.example.org 5432\n").forwards()[0].clone();
	let running = start_at(
		"forward 5432 db.example.org 5432\n",
		fake,
		"10.89.50.2",
		quick(),
		Door::Forward(forward),
	)
	.await;
	let mut client = within(TcpStream::connect(running.address))
		.await
		.expect("the forward accepts");
	assert!(read_all(&mut client).await.is_empty());
	let logged = lines(&running.out, 1).await;
	assert!(
		logged[0].contains(r#""event":"refused""#),
		"log: {logged:?}"
	);
	assert!(
		logged[0].contains(r#""reason":"outside""#),
		"log: {logged:?}"
	);
	assert_eq!(running.doors.shared.outside.lookups(), 0);
}
