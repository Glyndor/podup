//! What the tests of the program share: a stand-in upstream, the running filter, and a client.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::{Child, ChildStderr, ChildStdout, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const PROGRAM: &str = env!("CARGO_BIN_EXE_podup-ingress");

/// The answer of a stand-in upstream that says yes.
pub const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";

/// How long any one wait of a test may take. It only bounds a wait that would otherwise never end, so it is far above
/// what a loaded machine needs: a stop alone may take the program 9 seconds.
pub const WAIT: Duration = Duration::from_secs(30);

/// How many ports are tried when the chosen one is taken before the program binds it.
const TRIES: usize = 5;

/// How much of the program's standard error a failure quotes.
const STDERR_KEPT: usize = 4096;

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

/// The ports `free_port` hands out, 20000 to 29999. Linux gives a bind of port 0 from 32768 up and macOS from 49152 up,
/// so none of these is picked by the system for a listener of its own.
const PORTS: std::ops::Range<usize> = 20000..30000;

/// A port that was free a moment ago on the wildcard and on the loopback address, so the filter can bind it beside any
/// other listener of the test. The walk starts at an offset of the process id, and each port tried moves it on, so a busy
/// port that is passed over does not make the next call give the same one again.
pub fn free_port() -> u16 {
	static NEXT: AtomicUsize = AtomicUsize::new(0);
	let first = std::process::id() as usize;
	(0..PORTS.len())
		.map(|_| PORTS.start + (first + NEXT.fetch_add(1, Ordering::SeqCst)) % PORTS.len())
		.find(|&port| both_addresses_free(port))
		.expect("a free port from 20000 to 29999") as u16
}

/// Whether `port` binds on the wildcard and on the loopback address, one bind after the other; each listener is dropped
/// at once.
fn both_addresses_free(port: usize) -> bool {
	let free = |host: &str| TcpListener::bind((host, port as u16)).is_ok();
	free("0.0.0.0") && free("127.0.0.1")
}

/// Writes a policy for `listen` and `upstream` with `extra` lines, and gives its path.
pub fn policy_file(host: &str, listen: u16, upstream: u16, extra: &str) -> std::path::PathBuf {
	// Two tests can be handed the same port, one after the other; the count keeps their files apart.
	static WRITTEN: AtomicUsize = AtomicUsize::new(0);
	let written = WRITTEN.fetch_add(1, Ordering::SeqCst);
	let name = format!(
		"podup-ingress-{}-{written}-{listen}.policy",
		std::process::id()
	);
	let path = std::env::temp_dir().join(name);
	let text = format!(
		"podup-ingress 1\nlisten {listen}\nupstream {host} {upstream}\npublic-host www.example.com\n{extra}"
	);
	std::fs::write(&path, text).expect("the policy is written");
	path
}

/// What the test does with the output of the program once it listens.
#[derive(Clone, Copy)]
enum Output {
	/// Read it to its end.
	Read,
	/// Close it: every later write to the log fails.
	Closed,
	/// Keep it open and read nothing.
	Unread,
}

/// A program that closed its output: how it exited, if it did, and what it said on its standard error.
struct Ended {
	status: Option<ExitStatus>,
	stderr: String,
}

impl Ended {
	/// Whether the program gave up only because another socket holds its port. The text is the one this platform
	/// gives for a second bind of one address, taken here rather than spelled out.
	fn port_was_taken(&self) -> bool {
		let held = TcpListener::bind("0.0.0.0:0").expect("a port");
		let address = held.local_addr().expect("its address");
		let taken = TcpListener::bind(address).expect_err("the port is held");
		self.status.and_then(|status| status.code()) == Some(1)
			&& self.stderr == format!("podup-ingress: cannot serve: {taken}\n")
	}
}

impl std::fmt::Display for Ended {
	fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self.status {
			Some(status) => write!(out, "the program ended with {status}")?,
			None => write!(out, "the program is still running")?,
		}
		write!(out, "; its standard error: {}", self.stderr)
	}
}

/// The running program.
pub struct Filter {
	child: Mutex<Child>,
	port: u16,
	lines: Receiver<String>,
	errors: Receiver<String>,
	pending: Option<(ChildStdout, Sender<String>)>,
}

impl Drop for Filter {
	fn drop(&mut self) {
		if let Ok(child) = self.child.get_mut() {
			let _ = child.kill();
			let _ = child.wait();
		}
	}
}

impl Filter {
	/// Starts the program and waits until it listens.
	pub fn start(upstream: u16, extra: &str) -> Filter {
		Filter::start_from(free_port, upstream, extra)
	}

	/// As `start`, listening on the first port `ports` gives that the program can bind.
	pub fn start_from(ports: impl FnMut() -> u16, upstream: u16, extra: &str) -> Filter {
		Filter::launch(ports, "127.0.0.1", upstream, extra, Output::Read)
	}

	/// Starts the program and closes its output once it listens: every later write to the log fails.
	pub fn start_unread(upstream: u16, extra: &str) -> Filter {
		Filter::launch(free_port, "127.0.0.1", upstream, extra, Output::Closed)
	}

	/// Starts the program with its output open and nobody reading it: the log gets stuck once the pipe is full.
	pub fn start_stuck(upstream: u16, extra: &str) -> Filter {
		Filter::launch(free_port, "127.0.0.1", upstream, extra, Output::Unread)
	}

	/// Starts the program with its upstream at `host`, a literal address, and nothing unusual about its output.
	pub fn start_at(host: &str, upstream: u16, extra: &str) -> Filter {
		Filter::launch(free_port, host, upstream, extra, Output::Read)
	}

	/// Starts the program until it listens. A port is free only until another test or process takes it, so a program
	/// that found its port held is started again on another; any other early end fails the test.
	fn launch(
		mut ports: impl FnMut() -> u16,
		host: &str,
		upstream: u16,
		extra: &str,
		output: Output,
	) -> Filter {
		let mut left = TRIES;
		loop {
			left -= 1;
			match Filter::attempt(ports(), host, upstream, extra, output) {
				Ok(filter) => return filter,
				Err(ended) if left > 0 && ended.port_was_taken() => {}
				Err(ended) => panic!("the filter did not start: {ended}"),
			}
		}
	}

	fn attempt(
		port: u16,
		host: &str,
		upstream: u16,
		extra: &str,
		output: Output,
	) -> Result<Filter, Ended> {
		// With its log off the program says nothing when it listens. A rule only this start knows tells it apart from
		// whatever else may answer on the port.
		let silent = extra.contains("log off");
		let marker = format!("/__ready-{}-{port}", std::process::id());
		let rules = if silent {
			format!("{extra}deny ready.probe prefix={marker}\n")
		} else {
			extra.to_string()
		};
		let mut child = Command::new(PROGRAM)
			.arg(policy_file(host, port, upstream, &rules))
			.stdin(Stdio::null())
			.stdout(Stdio::piped())
			.stderr(Stdio::piped())
			.spawn()
			.expect("the program starts");
		let stdout = child.stdout.take().expect("the output is piped");
		let errors = read_errors(child.stderr.take().expect("the errors are piped"));
		let (sender, lines) = channel();
		let mut filter = Filter {
			child: Mutex::new(child),
			port,
			lines,
			errors,
			pending: None,
		};
		let stdout = if silent {
			filter.answers(&marker)?;
			stdout
		} else {
			filter.listening(stdout)?
		};
		match output {
			Output::Read => read_lines(stdout, sender),
			Output::Closed => drop(stdout),
			Output::Unread => filter.pending = Some((stdout, sender)),
		}
		Ok(filter)
	}

	/// Waits for the first line of the log, which the program writes once it has bound its port, and gives back the
	/// output with nothing past that line read.
	fn listening(&self, mut stdout: ChildStdout) -> Result<ChildStdout, Ended> {
		let (sender, first) = channel();
		std::thread::spawn(move || {
			let mut line = Vec::new();
			let mut byte = [0u8; 1];
			while line.last() != Some(&b'\n') && matches!(stdout.read(&mut byte), Ok(1)) {
				line.push(byte[0]);
			}
			let _ = sender.send((String::from_utf8_lossy(&line).into_owned(), stdout));
		});
		let (line, stdout) = first
			.recv_timeout(WAIT)
			.unwrap_or_else(|_| panic!("the filter did not say it listens within {WAIT:?}"));
		if !line.ends_with('\n') {
			return Err(self.ended());
		}
		assert!(line.contains("\"event\":\"listening\""), "{line}");
		Ok(stdout)
	}

	/// Waits until the filter on the port refuses `marker`.
	fn answers(&self, marker: &str) -> Result<(), Ended> {
		let request = format!("GET {marker} HTTP/1.1\r\nHost: www.example.com\r\n\r\n");
		let end = Instant::now() + WAIT;
		loop {
			if self.exit_status().is_some() {
				return Err(self.ended());
			}
			if let Ok(mut stream) = TcpStream::connect(("127.0.0.1", self.port)) {
				let _ = stream.set_read_timeout(Some(Duration::from_secs(1)));
				let _ = stream.write_all(request.as_bytes());
				let mut got = Vec::new();
				let _ = stream.read_to_end(&mut got);
				if status(&got) == 403 {
					return Ok(());
				}
			}
			assert!(
				Instant::now() < end,
				"the filter did not listen within {WAIT:?}"
			);
			std::thread::sleep(Duration::from_millis(20));
		}
	}

	fn exit_status(&self) -> Option<ExitStatus> {
		let mut child = self.child.lock().expect("the program");
		child.try_wait().expect("the status is known")
	}

	/// How a program that closed its output ended.
	fn ended(&self) -> Ended {
		let end = Instant::now() + WAIT;
		let mut status = self.exit_status();
		while status.is_none() && Instant::now() < end {
			std::thread::sleep(Duration::from_millis(20));
			status = self.exit_status();
		}
		// A program still running has not closed its standard error, so there is nothing to wait for.
		let stderr = match status {
			Some(_) => self.errors.recv_timeout(WAIT).unwrap_or_default(),
			None => String::new(),
		};
		Ended { status, stderr }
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
			.args([&format!("-{name}"), &self.pid().to_string()])
			.status()
			.expect("kill runs");
		assert!(sent.success(), "kill could not send the signal");
		let end = Instant::now() + WAIT;
		loop {
			if let Some(status) = self.exit_status() {
				return status.code();
			}
			assert!(Instant::now() < end, "the program did not stop");
			std::thread::sleep(Duration::from_millis(50));
		}
	}

	fn pid(&self) -> u32 {
		self.child.lock().expect("the program").id()
	}

	/// The next log line that holds `needle`.
	pub fn line(&self, needle: &str) -> String {
		let end = Instant::now() + WAIT;
		loop {
			let left = end.saturating_duration_since(Instant::now());
			let line = match self.lines.recv_timeout(left) {
				Ok(line) => line,
				Err(RecvTimeoutError::Timeout) => {
					panic!("no log line with {needle} within {WAIT:?}")
				}
				Err(RecvTimeoutError::Disconnected) => {
					panic!("the log ended with no line with {needle}: {}", self.ended())
				}
			};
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

	/// Sends `request` and gives everything the filter answers until it closes. An empty answer that ended with an error
	/// is reported on the standard error, with its kind and how long the wait was, so a test that never got an answer
	/// says why.
	pub fn send(&self, request: &[u8]) -> Vec<u8> {
		let started = Instant::now();
		let mut stream = self.connect();
		let _ = stream.write_all(request);
		let mut got = Vec::new();
		if let (Err(error), true) = (stream.read_to_end(&mut got), got.is_empty()) {
			let _ = writeln!(
				std::io::stderr(),
				"no answer {:?} after {:?}",
				error.kind(),
				started.elapsed()
			);
		}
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

/// Reads the standard error to its end, so the program is never held by a full pipe, and gives its beginning.
fn read_errors(mut stderr: ChildStderr) -> Receiver<String> {
	let (sender, receiver) = channel();
	std::thread::spawn(move || {
		let mut kept = Vec::new();
		let mut chunk = [0u8; 1024];
		while let Ok(read @ 1..) = stderr.read(&mut chunk) {
			let room = STDERR_KEPT.saturating_sub(kept.len()).min(read);
			kept.extend_from_slice(chunk.get(..room).unwrap_or_default());
		}
		let _ = sender.send(String::from_utf8_lossy(&kept).into_owned());
	});
	receiver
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

/// The rules of the baseline pack without its header line. The program reads one file, and the file of the
/// operator carries the rules of the pack.
pub fn baseline_rules() -> String {
	let pack = podup_ingress::packs::find("baseline", "1.0.0").expect("the baseline is shipped");
	let mut lines = pack.rules.lines();
	let _ = lines.next();
	lines.collect::<Vec<&str>>().join("\n") + "\n"
}

/// The fifteen identity headers the baseline strips, each with the value the test gives it.
pub const IDENTITY: [(&str, &str); 15] = [
	("Client-IP", "10.0.0.1"),
	("True-Client-IP", "10.0.0.2"),
	("CF-Connecting-IP", "10.0.0.3"),
	("X-Client-IP", "10.0.0.4"),
	("X-Cluster-Client-IP", "10.0.0.5"),
	("Fly-Client-IP", "10.0.0.6"),
	("Fastly-Client-IP", "10.0.0.7"),
	("X-Original-Forwarded-For", "10.0.0.8"),
	("X-Originating-IP", "10.0.0.9"),
	("X-Real-Client-IP", "10.0.0.10"),
	("X-Forwarded-Client-IP", "10.0.0.11"),
	("X-Envoy-External-Address", "10.0.0.12"),
	("X-Appengine-User-Ip", "10.0.0.13"),
	("CloudFront-Viewer-Address", "10.0.0.14"),
	("CloudFront-Forwarded-For", "10.0.0.15"),
];

/// A request from the loopback peer that carries every identity header, and a `X-Forwarded-For` of its own.
pub fn identity_request() -> String {
	let mut request = String::from("GET /login HTTP/1.1\r\nHost: www.example.com\r\n");
	for (name, value) in IDENTITY {
		request.push_str(&format!("{name}: {value}\r\n"));
	}
	request.push_str("X-Forwarded-For: 10.0.0.99\r\n\r\n");
	request
}

/// The lines of the head the upstream received, lower case, so a header is found by its name and value.
pub fn upstream_lines(upstream: &Upstream) -> Vec<String> {
	String::from_utf8_lossy(&upstream.received())
		.split("\r\n")
		.map(str::to_ascii_lowercase)
		.collect()
}
