//! The local daemon of the `post_start` and `pre_stop` budget tests: a Unix
//! socket that answers each hook's exec with a behaviour the test chooses, and
//! that the test can release or observe at a chosen virtual instant.

use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Notify;

use super::restart_fixtures::{listed_as, Rejection, Reply};
use tokio::task::JoinHandle;

use super::restart_fixtures::CURRENT;

const REAL_BOUND: Duration = Duration::from_secs(1);

/// What the local daemon does when a hook's exec starts. The nth exec created
/// (counting from one) answers as the nth entry; execs past the list are clean.
#[derive(Clone)]
pub(super) enum Hook {
	/// A clean, empty stream and an exit of zero, at once.
	Clean,
	/// Holds its answer until the gate is notified, then answers clean.
	Gated(Arc<Notify>),
	/// Sends the stream head and holds the body open, as a hook that never returns.
	Hang,
}

/// What the connection tasks share with the test.
struct Shared {
	requests: Mutex<Vec<String>>,
	bodies: Mutex<Vec<Vec<u8>>>,
	execs: AtomicUsize,
	hooks: Vec<Hook>,
	started: Vec<Arc<Notify>>,
	connections: Mutex<Vec<JoinHandle<()>>>,
	/// The container list answered to `GET /containers/json`.
	listing: Mutex<String>,
	/// A container the daemon has created when a held create arrives: its answer is
	/// still held, but the container is listed from then on.
	materialize: Option<serde_json::Value>,
	/// A container whose create answers 500 when its request names it.
	refuse_create: Option<String>,
	/// A container whose start answers 500 once the gate is notified.
	refuse_start: Option<(String, Arc<Notify>)>,
	/// Requests whose target contains the text wait for the gate before they are answered.
	hold: Option<(String, Arc<Notify>)>,
	/// The create whose request body names the container waits for the gate.
	hold_create: Option<(String, Arc<Notify>)>,
	/// Requests answered with a fixed reply, and whether they still take effect.
	rejections: Vec<Rejection>,
	/// The counter that gives every container created by a request its own id.
	next_id: AtomicUsize,
}

/// The switches a daemon answers with, besides its listing and its hooks.
#[derive(Default)]
struct Switches {
	refuse_create: Option<String>,
	refuse_start: Option<(String, Arc<Notify>)>,
	hold: Option<(String, Arc<Notify>)>,
	hold_create: Option<(String, Arc<Notify>)>,
	materialize: Option<serde_json::Value>,
	rejections: Vec<Rejection>,
}

/// A daemon on a real Unix socket, one task per connection, so a hook's answer
/// can wait on the test. It answers the container routes `up` uses and the exec
/// routes of its hooks.
pub(super) struct Local {
	sock: PathBuf,
	shared: Arc<Shared>,
	accept: JoinHandle<()>,
	_dir: tempfile::TempDir,
}

impl Local {
	pub(super) fn start(hooks: Vec<Hook>) -> Self {
		Self::with(hooks, "[]", None, None)
	}

	/// A daemon that answers the container list `listing`, refuses the create
	/// of `refuse_create`, and refuses the start of `refuse_start`'s container
	/// once its gate is notified.
	pub(super) fn with(
		hooks: Vec<Hook>,
		listing: &str,
		refuse_create: Option<&str>,
		refuse_start: Option<(&str, Arc<Notify>)>,
	) -> Self {
		Self::with_hold(hooks, listing, refuse_create, refuse_start, None)
	}

	/// As [`Self::with`], and the requests whose target contains `hold`'s text wait
	/// for its gate before they are answered.
	pub(super) fn with_hold(
		hooks: Vec<Hook>,
		listing: &str,
		refuse_create: Option<&str>,
		refuse_start: Option<(&str, Arc<Notify>)>,
		hold: Option<(&str, Arc<Notify>)>,
	) -> Self {
		Self::with_all(
			hooks,
			listing,
			refuse_create,
			refuse_start,
			hold,
			None,
			None,
		)
	}

	/// As [`Self::with`], and the create of the container `hold_create` names waits
	/// for its gate before it is answered.
	pub(super) fn with_hold_create(
		hooks: Vec<Hook>,
		listing: &str,
		refuse_start: Option<(&str, Arc<Notify>)>,
		hold_create: (&str, Arc<Notify>),
	) -> Self {
		Self::with_all(
			hooks,
			listing,
			None,
			refuse_start,
			None,
			Some(hold_create),
			None,
		)
	}

	pub(super) fn with_all(
		hooks: Vec<Hook>,
		listing: &str,
		refuse_create: Option<&str>,
		refuse_start: Option<(&str, Arc<Notify>)>,
		hold: Option<(&str, Arc<Notify>)>,
		hold_create: Option<(&str, Arc<Notify>)>,
		materialize: Option<serde_json::Value>,
	) -> Self {
		Self::start_with(
			hooks,
			listing,
			Switches {
				refuse_create: refuse_create.map(str::to_string),
				refuse_start: refuse_start.map(|(name, gate)| (name.to_string(), gate)),
				hold: hold.map(|(text, gate)| (text.to_string(), gate)),
				hold_create: hold_create.map(|(name, gate)| (name.to_string(), gate)),
				materialize,
				rejections: Vec::new(),
			},
		)
	}

	/// A daemon that answers each request matching a [`Rejection`] with its status
	/// and message, and everything else as [`Local::with`] does.
	pub(super) fn with_rejections(
		hooks: Vec<Hook>,
		listing: &str,
		rejections: Vec<Rejection>,
	) -> Self {
		Self::start_with(
			hooks,
			listing,
			Switches {
				rejections,
				..Switches::default()
			},
		)
	}

	/// As [`Local::with_rejections`], and a start of `refuse_start`'s container
	/// answers 500 once its gate is notified.
	pub(super) fn with_rejections_gated(
		hooks: Vec<Hook>,
		listing: &str,
		rejections: Vec<Rejection>,
		refuse_start: Option<(&str, Arc<Notify>)>,
	) -> Self {
		Self::start_with(
			hooks,
			listing,
			Switches {
				rejections,
				refuse_start: refuse_start.map(|(name, gate)| (name.to_string(), gate)),
				..Switches::default()
			},
		)
	}

	fn start_with(hooks: Vec<Hook>, listing: &str, switches: Switches) -> Self {
		let dir = tempfile::tempdir().expect("a temp dir for the socket");
		let sock = dir.path().join("podman.sock");
		let listener = UnixListener::bind(&sock).expect("bind the fake socket");
		let started = (0..hooks.len()).map(|_| Arc::new(Notify::new())).collect();
		let shared = Arc::new(Shared {
			requests: Mutex::new(Vec::new()),
			bodies: Mutex::new(Vec::new()),
			execs: AtomicUsize::new(0),
			hooks,
			started,
			connections: Mutex::new(Vec::new()),
			listing: Mutex::new(listing.to_string()),
			materialize: switches.materialize,
			refuse_create: switches.refuse_create,
			refuse_start: switches.refuse_start,
			hold: switches.hold,
			hold_create: switches.hold_create,
			rejections: switches.rejections,
			next_id: AtomicUsize::new(0),
		});
		let accepting = shared.clone();
		let accept = tokio::spawn(async move {
			while let Ok((stream, _)) = listener.accept().await {
				let connection = tokio::spawn(answer(stream, accepting.clone()));
				accepting.connections.lock().unwrap().push(connection);
			}
		});
		Self {
			sock,
			shared,
			accept,
			_dir: dir,
		}
	}

	pub(super) fn client(&self) -> crate::libpod::Client {
		crate::libpod::Client::new(self.sock.to_string_lossy().into_owned())
	}

	/// Notified when the nth hook's exec start has been read.
	pub(super) fn started(&self, nth: usize) -> Arc<Notify> {
		self.shared.started[nth - 1].clone()
	}

	pub(super) fn execs(&self) -> usize {
		self.shared.execs.load(Ordering::SeqCst)
	}

	/// Whether a request whose line contains `needle` was read.
	/// Every request the daemon read, in the order it read them, as `METHOD target`.
	pub(super) fn requests(&self) -> Vec<String> {
		self.shared.requests.lock().unwrap().clone()
	}

	pub(super) fn requested(&self, needle: &str) -> bool {
		self.shared
			.requests
			.lock()
			.unwrap()
			.iter()
			.any(|request| request.contains(needle))
	}

	/// Whether a request body contains `needle`.
	pub(super) fn bodied(&self, needle: &str) -> bool {
		self.shared
			.bodies
			.lock()
			.unwrap()
			.iter()
			.any(|body| String::from_utf8_lossy(body).contains(needle))
	}
}

impl Local {
	/// How many requests the daemon read that contain `needle`.
	pub(super) fn count(&self, needle: &str) -> usize {
		self.shared
			.requests
			.lock()
			.unwrap()
			.iter()
			.filter(|request| request.contains(needle))
			.count()
	}

	/// The config hash of each container this daemon was asked to create.
	/// The container list the daemon holds now, after the run.
	pub(super) fn listing(&self) -> serde_json::Value {
		serde_json::from_str(&self.shared.listing.lock().unwrap()).expect("the listing is JSON")
	}

	pub(super) fn created_hashes(&self) -> HashMap<String, String> {
		let requests = self.shared.requests.lock().unwrap().clone();
		let bodies = self.shared.bodies.lock().unwrap().clone();
		requests
			.iter()
			.zip(bodies.iter())
			.filter(|(request, _)| request.contains("/containers/create"))
			.map(|(_, body)| {
				let payload: serde_json::Value =
					serde_json::from_slice(body).expect("the create payload is JSON");
				(
					payload["name"].as_str().expect("named create").to_string(),
					payload["labels"]["podup.config-hash"]
						.as_str()
						.expect("hash label")
						.to_string(),
				)
			})
			.collect()
	}
}

impl Drop for Local {
	fn drop(&mut self) {
		self.accept.abort();
		for connection in self.shared.connections.lock().unwrap().drain(..) {
			connection.abort();
		}
	}
}

const STREAM_HEAD: &str = "HTTP/1.1 200 OK\r\nContent-Type: application/vnd.docker.multiplexed-stream\r\nConnection: close\r\nTransfer-Encoding: chunked\r\n\r\n";

/// Reads one request and answers it, then closes the connection.
async fn answer(mut stream: UnixStream, shared: Arc<Shared>) {
	let Some((method, target, body)) = read_request(&mut stream).await else {
		return;
	};
	let refused_create = shared.refuse_create.as_deref().is_some_and(|name| {
		method == "POST"
			&& target.ends_with("/containers/create")
			&& String::from_utf8_lossy(&body).contains(name)
	});
	let held_create = shared.hold_create.as_ref().is_some_and(|(name, _)| {
		method == "POST"
			&& target.ends_with("/containers/create")
			&& String::from_utf8_lossy(&body).contains(name.as_str())
	});
	shared
		.requests
		.lock()
		.unwrap()
		.push(format!("{method} {target}"));
	let body_text = String::from_utf8_lossy(&body).into_owned();
	shared.bodies.lock().unwrap().push(body);
	let rejected = shared.rejections.iter().find(|rejection| {
		method == rejection.method
			&& target.contains(rejection.target)
			&& body_text.contains(rejection.body_needle)
	});
	if let Some(rejection) = rejected {
		if rejection.applied {
			apply_request(&shared, &method, &target, &body_text);
		}
		return match rejection.reply {
			Reply::Status(status, body) => respond(&mut stream, status, body).await,
			Reply::Silent => {}
			Reply::Held => {
				let mut rest = [0u8; 1];
				let _ = stream.read(&mut rest).await;
			}
		};
	}
	if refused_create {
		return respond(&mut stream, 500, r#"{"message":"create refused"}"#).await;
	}
	if held_create {
		if let Some(entry) = shared.materialize.as_ref() {
			let mut listed: Vec<serde_json::Value> =
				serde_json::from_str(&shared.listing.lock().unwrap()).expect("the listing is JSON");
			listed.push(entry.clone());
			*shared.listing.lock().unwrap() = serde_json::Value::Array(listed).to_string();
		}
		if let Some((_, gate)) = shared.hold_create.as_ref() {
			gate.notified().await;
		}
	}
	if let Some((text, gate)) = shared.hold.as_ref() {
		if target.contains(text.as_str()) {
			gate.notified().await;
		}
	}
	if let (true, Some((name, gate))) = (method == "POST", shared.refuse_start.as_ref()) {
		if target.contains(&format!("/containers/{name}/start")) {
			gate.notified().await;
			return respond(&mut stream, 500, r#"{"message":"start refused"}"#).await;
		}
	}

	if method == "POST" && target.ends_with("/exec") {
		let n = shared.execs.fetch_add(1, Ordering::SeqCst) + 1;
		return respond(&mut stream, 200, &format!(r#"{{"Id":"exec-{n}"}}"#)).await;
	}
	if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
		let index = exec_index(&target);
		if let Some(started) = shared.started.get(index) {
			started.notify_one();
		}
		match shared.hooks.get(index).cloned().unwrap_or(Hook::Clean) {
			Hook::Clean => stream_clean(&mut stream).await,
			Hook::Gated(gate) => {
				gate.notified().await;
				stream_clean(&mut stream).await;
			}
			Hook::Hang => hold_open(&mut stream).await,
		}
		return;
	}
	// A request the daemon accepts takes effect: a removal drops the container, a
	// create lists the new one under its own id and answers with that id.
	if method == "POST" && target.ends_with("/containers/create") {
		let id = apply_request(&shared, &method, &target, &body_text);
		return respond(&mut stream, 201, &format!(r#"{{"Id":"{id}"}}"#)).await;
	}
	apply_request(&shared, &method, &target, &body_text);
	let listing = shared.listing.lock().unwrap().clone();
	let (status, reply) = route(&method, &target, &listing);
	respond(&mut stream, status, &reply).await;
}

/// The zero-based index of the hook an exec route names: `exec-N` is hook N-1.
fn exec_index(target: &str) -> usize {
	let id = target
		.split('/')
		.find(|part| part.starts_with("exec-"))
		.expect("an exec route names its exec");
	id["exec-".len()..]
		.parse::<usize>()
		.expect("the exec number")
		- 1
}

/// The reply to every request that is not an exec creation or start.
fn route(method: &str, target: &str, listing: &str) -> (u16, String) {
	if method == "GET" && target.contains("/containers/json") {
		return (200, listing.to_string());
	}
	if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
		return (200, format!(r#"{{"Id":"{CURRENT}"}}"#));
	}
	if method == "GET" && (target.contains("/networks") || target.contains("/volumes")) {
		return (200, "[]".to_string());
	}
	if method == "GET" && target.contains("/exec/") && target.ends_with("/json") {
		return (200, r#"{"ExitCode":0}"#.to_string());
	}
	// A container's inspect: the project label makes it this project's, so an
	// existing container is removed before its replacement is created.
	if method == "GET"
		&& target.contains("/containers/")
		&& target.ends_with("/json")
		&& super::restart_fixtures::holds_target(listing, target)
	{
		return (
			200,
			r#"{"Config":{"Labels":{"podup.project":"proj"}}}"#.to_string(),
		);
	}
	if method == "GET" {
		return (404, r#"{"message":"not found"}"#.to_string());
	}
	(200, "{}".to_string())
}

async fn respond(stream: &mut UnixStream, status: u16, body: &str) {
	let head = format!(
		"HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
		body.len()
	);
	let _ = stream.write_all(head.as_bytes()).await;
	let _ = stream.write_all(body.as_bytes()).await;
	let _ = stream.shutdown().await;
}

/// A hook that ends cleanly: an empty stream, then the end of the body.
async fn stream_clean(stream: &mut UnixStream) {
	let _ = stream
		.write_all(format!("{STREAM_HEAD}0\r\n\r\n").as_bytes())
		.await;
	let _ = stream.shutdown().await;
}

/// A hook that never returns: the head goes out and the body stays open until
/// the client closes it, within the same 600-second watchdog the fake uses.
async fn hold_open(stream: &mut UnixStream) {
	let _ = stream.write_all(STREAM_HEAD.as_bytes()).await;
	let _ = stream.flush().await;
	let mut byte = [0u8; 1];
	let _ = tokio::time::timeout(Duration::from_secs(600), async {
		while matches!(stream.read(&mut byte).await, Ok(n) if n > 0) {}
	})
	.await;
}

/// Reads one request: its method, its target and its body, as `Content-Length` says.
async fn read_request(stream: &mut UnixStream) -> Option<(String, String, Vec<u8>)> {
	let mut buf = Vec::new();
	let mut chunk = [0u8; 1024];
	let head_end = loop {
		if let Some(at) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
			break at + 4;
		}
		let n = stream.read(&mut chunk).await.ok()?;
		if n == 0 {
			return None;
		}
		buf.extend_from_slice(&chunk[..n]);
	};
	let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
	let mut line = head.lines().next()?.split_whitespace();
	let method = line.next()?.to_string();
	let target = line.next()?.to_string();
	let length = head
		.lines()
		.filter_map(|header| header.split_once(':'))
		.find(|(name, _)| name.trim().eq_ignore_ascii_case("content-length"))
		.and_then(|(_, value)| value.trim().parse::<usize>().ok())
		.unwrap_or(0);
	let mut body = buf[head_end..].to_vec();
	while body.len() < length {
		let n = stream.read(&mut chunk).await.ok()?;
		if n == 0 {
			break;
		}
		body.extend_from_slice(&chunk[..n]);
	}
	body.truncate(length);
	Some((method, target, body))
}

/// Drives `operation` until `signal` is notified. The operation must not end first.
pub(super) async fn until_signalled<F>(signal: &Notify, operation: &mut Pin<&mut F>)
where
	F: Future,
	F::Output: std::fmt::Debug,
{
	let begun = Instant::now();
	loop {
		tokio::select! {
			biased;
			() = signal.notified() => return,
			result = operation.as_mut() => {
				panic!("the operation ended before the signal: {result:?}");
			}
			() = tokio::task::yield_now() => {}
		}
		assert!(begun.elapsed() < REAL_BOUND, "the signal never came");
	}
}

/// The change a request makes when the daemon lets it take effect: a removal drops
/// the container it names, and a create lists a new container, under a fresh id,
/// unless a container already stands for that name (a materialized one). Returns
/// the id the create gave; empty for any other request.
fn apply_request(shared: &Shared, method: &str, target: &str, body_text: &str) -> String {
	let mut listed: Vec<serde_json::Value> =
		serde_json::from_str(&shared.listing.lock().unwrap()).expect("the listing is JSON");
	let mut id = String::new();
	if method == "DELETE" {
		if let Some(rest) = target.split("/containers/").nth(1) {
			let name = rest.split(['?', '/']).next().unwrap_or("");
			listed.retain(|entry| !listed_as(entry, name));
		}
	} else if method == "POST" && target.ends_with("/containers/create") {
		let spec: serde_json::Value = serde_json::from_str(body_text).unwrap_or_default();
		let name = spec["name"].as_str().unwrap_or_default().to_string();
		let n = shared.next_id.fetch_add(1, Ordering::SeqCst) + 1;
		id = format!("new-{n}");
		if !listed.iter().any(|entry| listed_as(entry, &name)) {
			let labels = if spec["labels"].is_object() {
				spec["labels"].clone()
			} else {
				serde_json::json!({})
			};
			listed.push(serde_json::json!({
				"Id": id,
				"Names": [format!("/{name}")],
				"ImageID": CURRENT,
				"State": "running",
				"Labels": labels,
			}));
		}
	}
	super::restart_fixtures::apply_rename(&mut listed, method, target);
	*shared.listing.lock().unwrap() = serde_json::Value::Array(listed).to_string();
	id
}
