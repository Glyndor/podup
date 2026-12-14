//! Tests of `run_with`: the proxy starts, serves, stops in bounded time, and refuses to start when it cannot be sure
//! of its addresses, its ports or its stop signals.

use std::io::{self, Read, Write};
use std::net::{TcpListener as StdListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tokio::sync::oneshot;

use super::{run_with, Limits, Setup};
use crate::rules::Rules;
use crate::serve::testkit::{quick, Fake};

/// The answer a client gets once its tunnel is open.
const ESTABLISHED: &[u8] = b"HTTP/1.1 200 Connection established\r\n\r\n";
/// How long a test waits for the proxy, or for a destination, before it fails.
const WAIT: Duration = Duration::from_secs(5);

/// A log that the test can read while the proxy writes to it.
#[derive(Clone, Default)]
struct Out(Arc<Mutex<Vec<u8>>>);

impl Write for Out {
	fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
		self.0.lock().expect("a log").extend_from_slice(bytes);
		Ok(bytes.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

impl Out {
	/// Everything written so far.
	fn text(&self) -> String {
		let bytes = self.0.lock().expect("a log").clone();
		String::from_utf8_lossy(&bytes).into_owned()
	}
}

/// A port that was free a moment ago.
fn free_port() -> u16 {
	let listener = StdListener::bind("127.0.0.1:0").expect("a free port");
	listener.local_addr().expect("its address").port()
}

/// Setup for a test: the proxy leaves from 10.89.50.2 and binds on the loopback address.
fn setup(fake: Fake, limits: Limits) -> Setup<Fake> {
	Setup {
		outside: fake,
		outbound: "10.89.50.2".parse().expect("the address parses"),
		limits,
		bind: "127.0.0.1".parse().expect("the address parses"),
	}
}

/// Connects to the loopback port, retrying for up to five seconds while the proxy starts.
fn connect(port: u16) -> TcpStream {
	let deadline = Instant::now() + WAIT;
	loop {
		match TcpStream::connect(("127.0.0.1", port)) {
			Ok(stream) => {
				stream.set_read_timeout(Some(WAIT)).expect("a read timeout");
				stream
					.set_write_timeout(Some(WAIT))
					.expect("a write timeout");
				return stream;
			}
			Err(error) => {
				assert!(
					Instant::now() < deadline,
					"cannot connect to the proxy: {error}"
				);
				std::thread::sleep(Duration::from_millis(20));
			}
		}
	}
}

/// Connects to the proxy and opens a tunnel to `example.org:443`, which the proxy answers.
fn open_tunnel(port: u16) -> TcpStream {
	let mut client = connect(port);
	client
		.write_all(b"CONNECT example.org:443 HTTP/1.1\r\n\r\n")
		.expect("the head is sent");
	let mut answer = vec![0u8; ESTABLISHED.len()];
	client
		.read_exact(&mut answer)
		.expect("the tunnel is answered");
	assert_eq!(&answer[..], ESTABLISHED);
	client
}

/// Takes the connection that reached a destination listener, waiting for up to five seconds.
fn accept_within(listener: &StdListener) -> TcpStream {
	listener
		.set_nonblocking(true)
		.expect("a nonblocking listener");
	let deadline = Instant::now() + WAIT;
	loop {
		match listener.accept() {
			Ok((stream, _)) => {
				stream.set_nonblocking(false).expect("a blocking stream");
				stream.set_read_timeout(Some(WAIT)).expect("a read timeout");
				return stream;
			}
			Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
				assert!(Instant::now() < deadline, "nothing reached the destination");
				std::thread::sleep(Duration::from_millis(10));
			}
			Err(error) => panic!("the destination could not accept: {error}"),
		}
	}
}

/// Waits up to five seconds for `needle` to appear in the log.
fn wait_for(out: &Out, needle: &str) {
	let deadline = Instant::now() + WAIT;
	while !out.text().contains(needle) {
		assert!(
			Instant::now() < deadline,
			"the log never said {needle}: {}",
			out.text()
		);
		std::thread::sleep(Duration::from_millis(10));
	}
}

/// Starts the proxy on its own thread. The returned sender stops it.
fn start(
	rules: Rules,
	out: Out,
	setup: Setup<Fake>,
) -> (JoinHandle<io::Result<()>>, oneshot::Sender<()>) {
	let (stop, stopping) = oneshot::channel::<()>();
	let served = std::thread::spawn(move || {
		run_with(rules, out, setup, move || {
			Ok(async move {
				let _ = stopping.await;
			})
		})
	});
	(served, stop)
}

/// Waits for the proxy to end after `stop` was sent, and checks that it ended without an error.
fn finish(served: JoinHandle<io::Result<()>>) {
	let result = served.join().expect("the proxy thread did not panic");
	assert!(result.is_ok(), "the proxy ended with {result:?}");
}

/// A destination listener and the address of the fake network that leads to it.
fn destination(public: &str) -> (StdListener, Fake) {
	let listener = StdListener::bind("127.0.0.1:0").expect("a destination listener");
	let target = listener.local_addr().expect("its address");
	(listener, Fake::default().route(public, target))
}

#[test]
fn it_serves_and_stops() {
	let port = free_port();
	let (destination, fake) = destination("93.184.216.34:443");
	let fake = fake.name("example.org", &["93.184.216.34"]);
	let rules = Rules::parse(&format!(
		"podup-egress 1\nlisten {port}\nallow example.org 443\n"
	))
	.unwrap();
	let out = Out::default();
	let (served, stop) = start(rules, out.clone(), setup(fake, quick()));
	wait_for(&out, "\"event\":\"listening\"");
	let mut client = open_tunnel(port);
	client.write_all(b"ping").expect("the bytes are sent");
	let mut far = accept_within(&destination);
	let mut got = [0u8; 4];
	far.read_exact(&mut got)
		.expect("the destination reads the bytes");
	assert_eq!(&got, b"ping");
	drop((client, far));
	wait_for(&out, "\"event\":\"connect\"");
	let _ = stop.send(());
	finish(served);
	let text = out.text();
	let (first, last) = (
		text.lines().next().unwrap_or(""),
		text.lines().last().unwrap_or(""),
	);
	assert!(
		first.contains("\"event\":\"listening\"") && first.contains("\"doors\":1"),
		"first line: {first}"
	);
	assert!(
		last.contains("\"event\":\"stopped\"") && last.contains("\"open\":0"),
		"last line: {last}"
	);
}

#[test]
fn a_forward_gets_its_own_listener() {
	let port = free_port();
	let forward_port = free_port();
	let (destination, fake) = destination("93.184.216.35:5432");
	let fake = fake.name("db.example.org", &["93.184.216.35"]);
	let rules = Rules::parse(&format!(
		"podup-egress 1\nlisten {port}\nforward {forward_port} db.example.org 5432\n"
	))
	.unwrap();
	let out = Out::default();
	let (served, stop) = start(rules, out.clone(), setup(fake, quick()));
	wait_for(&out, "\"doors\":2");
	let mut client = connect(forward_port);
	client.write_all(b"hello").expect("the bytes are sent");
	let mut far = accept_within(&destination);
	let mut got = [0u8; 5];
	far.read_exact(&mut got)
		.expect("the destination reads the bytes");
	assert_eq!(&got, b"hello");
	drop((client, far));
	wait_for(&out, "\"event\":\"forward\"");
	let _ = stop.send(());
	finish(served);
}

#[test]
fn it_returns_with_a_connection_still_open() {
	let port = free_port();
	let (destination, fake) = destination("93.184.216.34:443");
	let fake = fake.name("example.org", &["93.184.216.34"]);
	let rules = Rules::parse(&format!(
		"podup-egress 1\nlisten {port}\nallow example.org 443\n"
	))
	.unwrap();
	let mut limits = quick();
	limits.idle = Duration::from_secs(30);
	let out = Out::default();
	let (served, stop) = start(rules, out.clone(), setup(fake, limits));
	wait_for(&out, "\"event\":\"listening\"");
	let client = open_tunnel(port);
	let far = accept_within(&destination);
	let _ = stop.send(());
	let started = Instant::now();
	while !served.is_finished() {
		assert!(
			started.elapsed() < WAIT,
			"the proxy was still serving 5 s after it was told to stop"
		);
		std::thread::sleep(Duration::from_millis(20));
	}
	finish(served);
	let last = out.text().lines().last().unwrap_or_default().to_string();
	assert!(
		last.contains("\"event\":\"stopped\"") && last.contains("\"open\":1"),
		"last line: {last}"
	);
	drop((client, far));
}

#[test]
fn the_last_line_counts_every_connection_that_was_cut() {
	let port = free_port();
	let (destination, fake) = destination("93.184.216.34:443");
	let fake = fake.name("example.org", &["93.184.216.34"]);
	let rules = Rules::parse(&format!(
		"podup-egress 1\nlisten {port}\nallow example.org 443\n"
	))
	.unwrap();
	let mut limits = quick();
	limits.idle = Duration::from_secs(30);
	let out = Out::default();
	let (served, stop) = start(rules, out.clone(), setup(fake, limits));
	wait_for(&out, "\"event\":\"listening\"");
	let first = open_tunnel(port);
	let far_first = accept_within(&destination);
	let second = open_tunnel(port);
	let far_second = accept_within(&destination);
	let _ = stop.send(());
	let started = Instant::now();
	while !served.is_finished() {
		assert!(
			started.elapsed() < WAIT,
			"the proxy was still serving 5 s after it was told to stop"
		);
		std::thread::sleep(Duration::from_millis(20));
	}
	finish(served);
	let last = out.text().lines().last().unwrap_or_default().to_string();
	assert!(
		last.contains("\"event\":\"stopped\"") && last.contains("\"open\":2"),
		"last line: {last}"
	);
	drop((first, second, far_first, far_second));
}

#[test]
fn a_port_that_is_taken_stops_the_start() {
	let held = StdListener::bind("127.0.0.1:0").expect("a listener that holds a port");
	let port = held.local_addr().expect("its address").port();
	let rules = Rules::parse(&format!("podup-egress 1\nlisten {port}\n")).unwrap();
	let out = Out::default();
	let result = run_with(rules, out.clone(), setup(Fake::default(), quick()), || {
		Ok(std::future::pending::<()>())
	});
	assert!(result.is_err(), "a taken port must stop the start");
	assert!(
		!out.text().contains("\"event\":\"listening\""),
		"log: {}",
		out.text()
	);
}

#[test]
fn a_forward_port_that_is_taken_stops_the_start() {
	let held = StdListener::bind("127.0.0.1:0").expect("a listener that holds a port");
	let taken = held.local_addr().expect("its address").port();
	let port = free_port();
	let rules = Rules::parse(&format!(
		"podup-egress 1\nlisten {port}\nforward {taken} db.example.org 5432\n"
	))
	.unwrap();
	let out = Out::default();
	let result = run_with(rules, out.clone(), setup(Fake::default(), quick()), || {
		Ok(std::future::pending::<()>())
	});
	assert!(result.is_err(), "a taken forward port must stop the start");
	assert!(
		!out.text().contains("\"event\":\"listening\""),
		"log: {}",
		out.text()
	);
	assert!(
		TcpStream::connect(("127.0.0.1", port)).is_err(),
		"the proxy port that was bound first must not stay open"
	);
}

#[test]
fn every_forward_is_a_door() {
	let port = free_port();
	let first = free_port();
	let second = free_port();
	let rules = Rules::parse(&format!(
		"podup-egress 1\nlisten {port}\nforward {first} db.example.org 5432\nforward {second} db.example.org 5433\n"
	))
	.unwrap();
	let out = Out::default();
	let (served, stop) = start(rules, out.clone(), setup(Fake::default(), quick()));
	wait_for(&out, "\"event\":\"listening\"");
	assert!(
		out.text().contains("\"doors\":3"),
		"the listening line must count three doors: {}",
		out.text()
	);
	let to_first = connect(first);
	let to_second = connect(second);
	drop((to_first, to_second));
	let _ = stop.send(());
	finish(served);
}

#[test]
fn a_stop_that_cannot_be_watched_stops_the_start() {
	let port = free_port();
	let rules = Rules::parse(&format!("podup-egress 1\nlisten {port}\n")).unwrap();
	let result = run_with(
		rules,
		Out::default(),
		setup(Fake::default(), quick()),
		|| Err::<std::future::Pending<()>, io::Error>(io::Error::other("no signals")),
	);
	assert!(
		result.is_err(),
		"a stop that cannot be watched must stop the start"
	);
	assert!(
		TcpStream::connect(("127.0.0.1", port)).is_err(),
		"nothing may be bound"
	);
}

#[test]
fn an_address_that_is_not_of_this_machine_stops_the_start() {
	let port = free_port();
	let rules = Rules::parse(&format!("podup-egress 1\nlisten {port}\n")).unwrap();
	let mut setup = setup(Fake::default(), quick());
	setup.bind = "192.0.2.77".parse().expect("the address parses");
	let out = Out::default();
	let result = run_with(rules, out.clone(), setup, || {
		Ok(std::future::pending::<()>())
	});
	assert!(
		result.is_err(),
		"an address that is not ours must stop the start"
	);
	assert!(
		!out.text().contains("\"event\":\"listening\""),
		"log: {}",
		out.text()
	);
}

#[test]
fn a_client_from_the_outside_is_turned_away() {
	let port = free_port();
	let rules = Rules::parse(&format!("podup-egress 1\nlisten {port}\n")).unwrap();
	let fake = Fake::default().answers_from("10.89.50.2");
	let out = Out::default();
	let (served, stop) = start(rules, out.clone(), setup(fake, quick()));
	wait_for(&out, "\"event\":\"listening\"");
	let mut client = connect(port);
	client
		.write_all(b"CONNECT example.org:443 HTTP/1.1\r\n\r\n")
		.expect("the head is sent");
	let mut buffer = [0u8; 64];
	if let Ok(read) = client.read(&mut buffer) {
		assert_eq!(read, 0, "a turned away client gets no answer");
	}
	wait_for(&out, "\"event\":\"refused\"");
	wait_for(&out, "\"reason\":\"outside\"");
	let _ = stop.send(());
	finish(served);
}

/// A log whose writes wait until the test opens the gate by dropping the sender.
struct Gated(Arc<Mutex<std::sync::mpsc::Receiver<()>>>);

impl Write for Gated {
	fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
		let _ = self.0.lock().expect("a gate").recv();
		Ok(bytes.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

#[test]
fn a_log_nobody_reads_does_not_hold_the_stop() {
	let port = free_port();
	let rules = Rules::parse(&format!("podup-egress 1\nlisten {port}\n")).unwrap();
	let (gate, opened) = std::sync::mpsc::channel::<()>();
	let (answer, answered) = std::sync::mpsc::channel::<io::Result<()>>();
	let served = std::thread::spawn(move || {
		let result = run_with(
			rules,
			Gated(Arc::new(Mutex::new(opened))),
			setup(Fake::default(), quick()),
			|| Ok(std::future::ready(())),
		);
		let _ = answer.send(result);
	});
	let result = answered
		.recv_timeout(WAIT)
		.expect("the proxy ended within 5 s although its log is blocked");
	assert!(result.is_ok(), "the proxy ended with {result:?}");
	drop(gate);
	let _ = served.join();
}
