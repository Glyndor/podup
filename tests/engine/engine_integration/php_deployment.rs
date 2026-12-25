//! Runs the PHP deployment example in `tests/fixtures/php-deployment` through
//! the built podup, the same files `docs/php-deployment.md` documents. The test
//! reads those files in place and asserts only what the guide claims: the
//! settings FPM serves, an upload that comes back as bytes and never runs, the
//! routes that must stay 404, a read-only code directory, and no outbound
//! connection from the FastCGI service.
//!
//! The web service publishes 8080 in the fixture. A second compose file in a
//! temporary directory replaces that port with a free one (`!override`), and
//! names the built image with a per-run tag so it cannot collide with another
//! build.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::*;

/// The fixture directory, read where it lives so the guide and the test cannot drift.
fn fixture_dir() -> PathBuf {
	PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/php-deployment/")
}

/// One HTTP/1.1 exchange over a plain socket. Returns the status code, the
/// header block in lower case, and the body bytes exactly as they arrived.
/// Raw bytes, not text: the upload check compares the body byte for byte.
fn exchange(port: u16, head: &str, body: &[u8]) -> Option<(u16, String, Vec<u8>)> {
	let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
	stream
		.set_read_timeout(Some(Duration::from_secs(15)))
		.ok()?;
	stream.write_all(head.as_bytes()).ok()?;
	stream.write_all(body).ok()?;
	let mut raw = Vec::new();
	stream.read_to_end(&mut raw).ok()?;
	let split = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
	let head_text = String::from_utf8_lossy(&raw[..split]).to_string();
	let status = head_text.split_whitespace().nth(1)?.parse().ok()?;
	let headers = head_text.to_ascii_lowercase();
	let rest = &raw[split + 4..];
	let body = if headers.contains("transfer-encoding: chunked") {
		dechunk(rest)?
	} else {
		rest.to_vec()
	};
	Some((status, headers, body))
}

/// Undo chunked transfer encoding: FPM answers through nginx in chunks, so the
/// body bytes are not the wire bytes.
fn dechunk(mut raw: &[u8]) -> Option<Vec<u8>> {
	let mut out = Vec::new();
	loop {
		let end = raw.windows(2).position(|w| w == b"\r\n")?;
		let size = usize::from_str_radix(std::str::from_utf8(&raw[..end]).ok()?.trim(), 16).ok()?;
		raw = &raw[end + 2..];
		if size == 0 {
			return Some(out);
		}
		if raw.len() < size + 2 {
			return None;
		}
		out.extend_from_slice(&raw[..size]);
		raw = &raw[size + 2..];
	}
}

fn get(port: u16, path: &str) -> Option<(u16, String, Vec<u8>)> {
	exchange(
		port,
		&format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"),
		&[],
	)
}

/// Poll until nginx answers its health route. The web service only becomes
/// healthy after FPM is up, so this also waits for the whole chain.
fn wait_until_serving(port: u16) -> bool {
	let deadline = Instant::now() + Duration::from_secs(120);
	while Instant::now() < deadline {
		if matches!(get(port, "/healthz"), Some((200, _, _))) {
			return true;
		}
		std::thread::sleep(Duration::from_millis(500));
	}
	false
}

/// The marker a client sends as "the uploaded file". It must come back exactly
/// as sent, and must never be run.
const MARKER: &[u8] = b"<?php echo \"PHP-MARKER-EXECUTED\\n\"; ?>";

/// Tears the stack down when the test ends, including on a panic, the same way
/// `DownGuard` does for its own projects. The override directory lives in it,
/// so it is removed after `down -v` has read the files.
struct Stack {
	base: PathBuf,
	over: PathBuf,
	name: String,
	_dir: tempfile::TempDir,
}

impl Stack {
	fn args<'a>(&'a self, rest: &[&'a str]) -> Vec<&'a str> {
		let mut out = vec![
			"-f",
			self.base.to_str().expect("base utf8"),
			"-f",
			self.over.to_str().expect("override utf8"),
			"-p",
			self.name.as_str(),
		];
		out.extend_from_slice(rest);
		out
	}
}

impl Drop for Stack {
	fn drop(&mut self) {
		match std::process::Command::new(bin())
			.args(self.args(&["down", "-v"]))
			.output()
		{
			Ok(out) if out.status.success() => {}
			Ok(out) => eprintln!(
				"Stack: `down -v` for {} exited {}: {}",
				self.name,
				out.status,
				String::from_utf8_lossy(&out.stderr)
			),
			Err(e) => eprintln!("Stack: could not run `down -v` for {}: {e}", self.name),
		}
	}
}

#[tokio::test]
async fn php_deployment_example_serves_and_refuses_what_the_guide_says() {
	let _build_lock = BUILD_IMAGES.lock().await;
	if podman().await.is_none() {
		return;
	}
	let name = proj("php");
	let tag = format!("podup-test-php-{}-fpm:latest", std::process::id());
	let _image = TestImage::new(&tag);
	let port = free_port();

	let dir = tempfile::tempdir().expect("tempdir");
	let over = dir.path().join("override.yaml");
	fs::write(
		&over,
		format!(
			"services:\n  web:\n    ports: !override\n      - \"127.0.0.1:{port}:8080\"\n  fpm:\n    image: {tag}\n"
		),
	)
	.expect("write override");
	let stack = Stack {
		base: fixture_dir().join("compose.yaml"),
		over,
		name: name.clone(),
		_dir: dir,
	};

	let up = stack.args(&["up", "-d", "--build"]);
	run_ok(&up);
	assert!(
		wait_until_serving(port),
		"nginx did not answer /healthz on 127.0.0.1:{port}"
	);

	// The settings served by FPM itself, not the CLI.
	let (status, _, body) = get(port, "/index.php").expect("GET /index.php");
	let text = String::from_utf8_lossy(&body);
	assert_eq!(status, 200, "GET /index.php: {text}");
	assert!(
		text.contains("fpm-fcgi"),
		"index.php not served by FPM: {text}"
	);

	// Upload the marker under a hostile client name. The stored name is random.
	let boundary = "podupphpboundary";
	let mut form = Vec::new();
	form.extend_from_slice(
		format!(
			"--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"../../evil.php\"\r\nContent-Type: application/x-php\r\n\r\n"
		)
		.as_bytes(),
	);
	form.extend_from_slice(MARKER);
	form.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
	let head = format!(
		"POST /upload.php HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
		form.len()
	);
	let (status, _, reply) = exchange(port, &head, &form).expect("POST /upload.php");
	assert_eq!(status, 201, "upload: {}", String::from_utf8_lossy(&reply));
	let reply: serde_json::Value = serde_json::from_slice(&reply).expect("upload reply is JSON");
	let stored = reply["stored_as"].as_str().expect("stored_as").to_string();
	assert!(
		stored.len() == 36 && stored.ends_with(".bin"),
		"stored name is not random .bin: {stored}"
	);

	// Served back as data: same bytes, never a script, never sniffed.
	let (status, headers, body) = get(port, &format!("/uploads/{stored}")).expect("GET upload");
	assert_eq!(status, 200, "GET /uploads/{stored}");
	assert!(
		headers.contains("content-type: application/octet-stream"),
		"upload not served as octet-stream: {headers}"
	);
	assert!(
		headers.contains("x-content-type-options: nosniff"),
		"{headers}"
	);
	assert!(
		headers.contains("content-disposition: attachment"),
		"{headers}"
	);
	assert_eq!(
		body, MARKER,
		"stored upload does not come back byte for byte"
	);

	// Only the exact stored-name shape and the two scripts reach anything; the rest is 404.
	for path in ["/uploads/x.php", "/other.php"] {
		let (status, _, _) = get(port, path).expect("GET");
		assert_eq!(status, 404, "{path} must answer 404");
	}

	// The code directory is read-only inside fpm.
	let write = std::process::Command::new(bin())
		.args(stack.args(&[
			"exec",
			"fpm",
			"sh",
			"-c",
			"echo x > /var/www/app/public/new.php",
		]))
		.output()
		.expect("run exec");
	assert!(
		!write.status.success(),
		"writing into the code directory succeeded inside fpm"
	);

	// fpm sits on the internal backend network only: no outbound connection.
	let outbound = run_ok(&stack.args(&[
		"exec",
		"fpm",
		"php",
		"-r",
		"var_dump(@fsockopen(\"1.1.1.1\", 443, $e, $s, 3));",
	]));
	assert!(
		String::from_utf8_lossy(&outbound.stdout).contains("bool(false)"),
		"outbound connection from fpm did not fail: {}",
		String::from_utf8_lossy(&outbound.stdout)
	);
}
