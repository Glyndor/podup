//! What the tests of the program share: a stand-in upstream, the running filter, and a client.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_podup-ingress");

/// The answer of a stand-in upstream that says yes.
pub const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

/// How long any one wait of a test may take.
pub const WAIT: Duration = Duration::from_secs(10);

/// A stand-in upstream. It answers once a head arrived and the sender paused, and keeps every byte it got.
pub struct Upstream {
	pub port: u16,
	got: Arc<Mutex<Vec<u8>>>,
	taken: Arc<AtomicUsize>,
	ended: Arc<AtomicUsize>,
}

impl Upstream {
	/// Answers `reply`; with an empty reply it says nothing.
	pub fn start(reply: &'static [u8]) -> Upstream {
		Upstream::with(reply, false, false, false)
	}

	/// Answers `reply` and then sends back every byte it gets after it.
	pub fn echo(reply: &'static [u8]) -> Upstream {
		Upstream::with(reply, true, false, false)
	}

	/// Answers `reply` and then sends one byte every 200 milliseconds for as long as the filter keeps the connection.
	pub fn trickle(reply: &'static [u8]) -> Upstream {
		Upstream::with(reply, false, false, true)
	}

	/// Accepts every connection and closes it at once, without a byte.
	pub fn hangup() -> Upstream {
		Upstream::with(b"", false, true, false)
	}

	fn with(reply: &'static [u8], echo: bool, hang: bool, trickle: bool) -> Upstream {
		let listener = TcpListener::bind("127.0.0.1:0").expect("a port for the upstream");
		let port = listener.local_addr().expect("its address").port();
		let got = Arc::new(Mutex::new(Vec::new()));
		let taken = Arc::new(AtomicUsize::new(0));
		let ended = Arc::new(AtomicUsize::new(0));
		let (bytes, count, done) = (Arc::clone(&got), Arc::clone(&taken), Arc::clone(&ended));
		std::thread::spawn(move || {
			for stream in listener.incoming().flatten() {
				count.fetch_add(1, Ordering::SeqCst);
				let (bytes, done) = (Arc::clone(&bytes), Arc::clone(&done));
				std::thread::spawn(move || {
					if hang {
						drop(stream);
					} else {
						answer(stream, reply, echo, trickle, &bytes);
					}
					done.fetch_add(1, Ordering::SeqCst);
				});
			}
		});
		Upstream {
			port,
			got,
			taken,
			ended,
		}
	}

	/// Waits until `count` connections were taken and every one of them has ended, so what the upstream received is
	/// final.
	pub fn wait_for(&self, count: usize) {
		let end = Instant::now() + WAIT;
		while self.taken.load(Ordering::SeqCst) < count || self.ended.load(Ordering::SeqCst) < count
		{
			assert!(Instant::now() < end, "the upstream did not finish");
			std::thread::sleep(Duration::from_millis(10));
		}
	}

	/// Every byte received so far.
	pub fn received(&self) -> Vec<u8> {
		self.got.lock().expect("the bytes").clone()
	}

	/// How many connections were taken.
	pub fn connections(&self) -> usize {
		self.taken.load(Ordering::SeqCst)
	}
}

fn answer(mut stream: TcpStream, reply: &[u8], echo: bool, trickle: bool, got: &Mutex<Vec<u8>>) {
	let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
	let end = Instant::now() + WAIT;
	let mut mine = Vec::new();
	let mut replied = false;
	let mut chunk = [0u8; 4096];
	while Instant::now() < end {
		match stream.read(&mut chunk) {
			Ok(0) => break,
			Ok(read) => {
				let part = chunk.get(..read).unwrap_or_default();
				got.lock().expect("the bytes").extend_from_slice(part);
				mine.extend_from_slice(part);
				if echo && replied {
					let _ = stream.write_all(part);
				}
			}
			Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
				let whole = mine.windows(4).any(|w| w == b"\r\n\r\n");
				if whole && !replied && !reply.is_empty() {
					let _ = stream.write_all(reply);
					replied = true;
				}
				if trickle && replied && stream.write_all(b"x").is_err() {
					break;
				}
			}
			Err(_) => break,
		}
	}
}

/// A port that was free a moment ago.
pub fn free_port() -> u16 {
	let listener = TcpListener::bind("127.0.0.1:0").expect("a free port");
	listener.local_addr().expect("its address").port()
}

/// Writes a policy for `listen` and `upstream` with `extra` lines, and gives its path.
pub fn policy_file(host: &str, listen: u16, upstream: u16, extra: &str) -> std::path::PathBuf {
	let name = format!("podup-ingress-{}-{listen}.policy", std::process::id());
	let path = std::env::temp_dir().join(name);
	let text = format!(
		"podup-ingress 1\nlisten {listen}\nupstream {host} {upstream}\npublic-host www.example.com\n{extra}"
	);
	std::fs::write(&path, text).expect("the policy is written");
	path
}

/// The running program.
pub struct Filter {
	child: Child,
	port: u16,
	lines: Receiver<String>,
	pending: Option<(ChildStdout, Sender<String>)>,
}

impl Drop for Filter {
	fn drop(&mut self) {
		let _ = self.child.kill();
		let _ = self.child.wait();
	}
}

impl Filter {
	/// Starts the program and waits until it listens.
	pub fn start(upstream: u16, extra: &str) -> Filter {
		let filter = Filter::spawn("127.0.0.1", upstream, extra, true, false);
		if extra.contains("log off") {
			filter.connect();
		} else {
			filter.line("\"event\":\"listening\"");
		}
		filter
	}

	/// Starts the program with its output closed: every write to the log fails.
	pub fn start_unread(upstream: u16, extra: &str) -> Filter {
		let filter = Filter::spawn("127.0.0.1", upstream, extra, false, false);
		filter.connect();
		filter
	}

	/// Starts the program with its output open and nobody reading it: the log gets stuck once the pipe is full.
	pub fn start_stuck(upstream: u16, extra: &str) -> Filter {
		let filter = Filter::spawn("127.0.0.1", upstream, extra, false, true);
		filter.connect();
		filter
	}

	/// Starts the program with its upstream at `host`, a literal address, and nothing unusual about its output.
	pub fn start_at(host: &str, upstream: u16, extra: &str) -> Filter {
		let filter = Filter::spawn(host, upstream, extra, true, false);
		filter.line("\"event\":\"listening\"");
		filter
	}

	fn spawn(host: &str, upstream: u16, extra: &str, read: bool, keep: bool) -> Filter {
		let port = free_port();
		let mut child = Command::new(PROGRAM)
			.arg(policy_file(host, port, upstream, extra))
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::inherit())
			.spawn()
			.expect("the program starts");
		let stdout = child.stdout.take().expect("the output is piped");
		let (sender, lines) = channel();
		let pending = if read {
			read_lines(stdout, sender);
			None
		} else if keep {
			Some((stdout, sender))
		} else {
			None
		};
		Filter {
			child,
			port,
			lines,
			pending,
		}
	}

	/// Starts reading the log, when the program was started with nobody reading it.
	pub fn read_now(&mut self) {
		if let Some((stdout, sender)) = self.pending.take() {
			read_lines(stdout, sender);
		}
	}

	/// Every log line the program wrote, up to its end. Only after the program has stopped.
	pub fn lines_to_end(&mut self) -> Vec<String> {
		let mut got = Vec::new();
		loop {
			match self.lines.recv_timeout(WAIT) {
				Ok(line) => got.push(line),
				Err(RecvTimeoutError::Disconnected) => return got,
				Err(RecvTimeoutError::Timeout) => panic!("the log did not end"),
			}
		}
	}

	/// Sends the stop signal and gives the exit code.
	pub fn stop(&mut self) -> Option<i32> {
		self.signal("TERM")
	}

	/// Sends `name`, a signal name such as `INT`, and gives the exit code.
	pub fn signal(&mut self, name: &str) -> Option<i32> {
		let sent = Command::new("kill")
			.args([&format!("-{name}"), &self.child.id().to_string()])
			.status()
			.expect("kill runs");
		assert!(sent.success(), "kill could not send the signal");
		let end = Instant::now() + WAIT;
		loop {
			if let Some(status) = self.child.try_wait().expect("the status is known") {
				return status.code();
			}
			assert!(Instant::now() < end, "the program did not stop");
			std::thread::sleep(Duration::from_millis(50));
		}
	}

	/// The next log line that holds `needle`.
	pub fn line(&self, needle: &str) -> String {
		let end = Instant::now() + WAIT;
		loop {
			let left = end.saturating_duration_since(Instant::now());
			let line = self
				.lines
				.recv_timeout(left)
				.unwrap_or_else(|_| panic!("no log line with {needle}"));
			if line.contains(needle) {
				return line;
			}
		}
	}

	/// The log lines that arrive within `wait`.
	pub fn lines_within(&self, wait: Duration) -> Vec<String> {
		let end = Instant::now() + wait;
		let mut got = Vec::new();
		while let Ok(line) = self
			.lines
			.recv_timeout(end.saturating_duration_since(Instant::now()))
		{
			got.push(line);
		}
		got
	}

	/// A new connection to the filter.
	pub fn connect(&self) -> TcpStream {
		let end = Instant::now() + WAIT;
		loop {
			if let Ok(stream) = TcpStream::connect(("127.0.0.1", self.port)) {
				stream.set_read_timeout(Some(WAIT)).expect("a timeout");
				return stream;
			}
			assert!(Instant::now() < end, "the filter does not listen");
			std::thread::sleep(Duration::from_millis(20));
		}
	}

	/// The port the filter listens on.
	pub fn port(&self) -> u16 {
		self.port
	}

	/// Sends `request` and gives everything the filter answers until it closes.
	pub fn send(&self, request: &[u8]) -> Vec<u8> {
		let mut stream = self.connect();
		let _ = stream.write_all(request);
		let mut got = Vec::new();
		let _ = stream.read_to_end(&mut got);
		got
	}
}

/// Copies the lines of a program's output to `sender` until the output ends.
fn read_lines(stdout: ChildStdout, sender: Sender<String>) {
	std::thread::spawn(move || {
		for line in BufReader::new(stdout).lines().map_while(Result::ok) {
			if sender.send(line).is_err() {
				break;
			}
		}
	});
}

/// The status of an answer; zero when there is none.
pub fn status(answer: &[u8]) -> u16 {
	answer
		.get(9..12)
		.and_then(|code| std::str::from_utf8(code).ok())
		.and_then(|code| code.parse().ok())
		.unwrap_or(0)
}

/// A local listener whose accept queue is full, and the connections that filled it. Nothing accepts on it, so a new
/// connection gets no answer: its SYN is dropped while the queue is full.
pub struct Blocked {
	pub port: u16,
	_listener: std::net::TcpListener,
	_held: Vec<TcpStream>,
}

/// Fills the accept queue of a new local listener, then checks that one more connection gets no answer.
pub fn full_backlog() -> Blocked {
	let listener = TcpListener::bind("127.0.0.1:0").expect("a port for the blocked upstream");
	let port = listener.local_addr().expect("its address").port();
	let address = std::net::SocketAddr::from(([127, 0, 0, 1], port));
	let mut held = Vec::new();
	loop {
		assert!(held.len() < 4096, "the accept queue never filled");
		match TcpStream::connect_timeout(&address, Duration::from_millis(200)) {
			Ok(stream) => held.push(stream),
			Err(_) => break,
		}
	}
	Blocked {
		port,
		_listener: listener,
		_held: held,
	}
}
