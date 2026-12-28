use super::*;

/// A reader that yields zero bytes forever, used to exercise the cap.
struct Endless;
impl Read for Endless {
	fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
		for b in buf.iter_mut() {
			*b = 0;
		}
		Ok(buf.len())
	}
}

/// Whether `message` names a refused TCP connection, in either wording
/// `ureq` can hand back.
///
/// `ureq` 3.4.0 manufactured the literal `Connection refused` itself and
/// returned it on every platform. From 3.4.2 it forwards the platform's
/// own connect error instead. Unix still says `Connection refused`, so
/// the wording there is unchanged. Winsock does not, so its message
/// carries `(os error 10061)` instead. `10061` is `WSAECONNREFUSED`, a
/// numeric code that does not move with the system language, and the
/// scheme-side rejection (`configured for https only`) carries neither
/// fragment, so the two failure paths stay distinguishable.
///
/// A connect that times out is accepted too. The port is picked and given
/// up, and the tests of this crate run in parallel: another test can bind
/// the same ephemeral port in between, and a connect to a socket that is
/// listening but never accepted ends in `timeout: connect` instead of a
/// refusal (seen once in the merge queue, under coverage). It is still the
/// transport that failed, and the scheme rejection carries none of these
/// fragments.
fn names_a_refused_connection(message: &str) -> bool {
	message.contains("Connection refused")
		|| message.contains("(os error 10061)")
		|| message.contains("timeout: connect")
}

/// Pick a TCP port the OS just allocated, then give it up so any connect
/// attempt afterwards is refused. Replaces the `127.0.0.1:1` shortcut that
/// assumed the host's "discard" service is absent and that nothing else has
/// claimed port 1.
fn unused_local_port() -> u16 {
	let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind ephemeral port");
	let port = listener
		.local_addr()
		.expect("ephemeral listener addr")
		.port();
	drop(listener);
	port
}

/// `https://127.0.0.1:<port>` pointing at a port nothing is listening on,
/// chosen by [`unused_local_port`]. `https_only` on the agent still applies;
/// the scheme guard passes and the connect fails on the socket.
fn closed_https_base() -> String {
	format!("https://127.0.0.1:{}", unused_local_port())
}

#[test]
fn read_capped_accepts_small() {
	let data = b"hello world".to_vec();
	let got = read_capped(&data[..], MAX_ASSET_BYTES).unwrap();
	assert_eq!(got, data);
}

#[test]
fn read_capped_rejects_oversize() {
	assert!(read_capped(Endless, MAX_ASSET_BYTES).is_err());
}

#[test]
fn read_capped_enforces_metadata_cap() {
	// The metadata cap is far smaller than the asset cap; an endless stream
	// must be rejected once it crosses the 1 MiB metadata bound.
	assert!(read_capped(Endless, MAX_METADATA_BYTES).is_err());
}

#[test]
fn read_capped_accepts_up_to_cap() {
	// Exactly `cap` bytes is allowed; cap+1 is rejected.
	let exactly = [0u8; 8];
	assert!(read_capped(&exactly[..], 8).is_ok());
	let over = [0u8; 9];
	assert!(read_capped(&over[..], 8).is_err());
}

#[test]
fn default_uses_canonical_repo() {
	let src = GitHubSource::default();
	assert_eq!(src.repo, REPO);
}

#[test]
fn parse_latest_tag_extracts_tag() {
	let tag = parse_latest_tag(br#"{"tag_name":"v1.2.3","name":"r"}"#).unwrap();
	assert_eq!(tag, "v1.2.3");
}

#[test]
fn parse_latest_tag_rejects_malformed_json() {
	assert!(parse_latest_tag(b"not json at all").is_err());
	assert!(parse_latest_tag(b"").is_err());
}

#[test]
fn parse_latest_tag_rejects_missing_field() {
	// Well-formed JSON object without `tag_name` must fail, not default.
	let err = parse_latest_tag(br#"{"name":"release"}"#).unwrap_err();
	assert!(err.to_string().contains("malformed release metadata"));
}

#[test]
fn latest_version_maps_transport_error() {
	// https so the request reaches a socket. The base points at a port the
	// test itself picked, so the OS answers with a connection refusal:
	// offline, deterministic, and genuinely the transport path this test is
	// named for. An http base would never get that far: the agent rejects
	// the scheme first, which is what this test used to measure while
	// claiming to measure the socket.
	use crate::update::ReleaseSource;
	let base = closed_https_base();
	let src = GitHubSource::with_bases_no_proxy(REPO, &base, &base);
	let err = src.latest_version().unwrap_err();
	assert!(
		err.to_string().contains("cannot reach GitHub releases API"),
		"got: {err}"
	);
	assert!(
		names_a_refused_connection(&err.to_string()),
		"the transport path must be the one that failed, got: {err}"
	);
}

#[test]
fn fetch_maps_transport_error() {
	use crate::update::ReleaseSource;
	let base = closed_https_base();
	let src = GitHubSource::with_bases_no_proxy(REPO, &base, &base);
	let err = src.fetch("podup-linux-x86_64").unwrap_err();
	assert!(err.to_string().contains("download failed"), "got: {err}");
	assert!(
		names_a_refused_connection(&err.to_string()),
		"the transport path must be the one that failed, got: {err}"
	);
}

/// A plaintext base must be refused for being plaintext, not for anything
/// else. `https_only(true)` is the only thing standing between a hostile
/// redirect and a downgraded download, and until this test existed the line
/// could be deleted with the whole suite staying green.
///
/// The assertion names the agent's own wording rather than the friendly
/// prefix: every failure on this path carries the prefix, so asserting it
/// proves only that something went wrong.
#[test]
fn plaintext_base_is_refused_for_being_plaintext() {
	use crate::update::ReleaseSource;
	let src = GitHubSource::with_bases(REPO, "http://127.0.0.1:1", "http://127.0.0.1:1");

	let err = src.latest_version().unwrap_err();
	assert!(
		err.to_string().contains("configured for https only"),
		"the metadata read must be refused on the scheme, got: {err}"
	);

	let err = src.fetch("podup-linux-x86_64").unwrap_err();
	assert!(
		err.to_string().contains("configured for https only"),
		"the download must be refused on the scheme, got: {err}"
	);
}

/// The acceptance half of the pair above, one step inside the limit: the
/// same closed port over https gets past the scheme check and fails on the
/// socket instead. Without it, a plaintext URL rejected for some unrelated
/// reason would satisfy the rejection test and prove nothing.
#[test]
fn https_base_passes_the_scheme_check() {
	use crate::update::ReleaseSource;
	let base = closed_https_base();
	let src = GitHubSource::with_bases_no_proxy(REPO, &base, &base);
	let err = src.latest_version().unwrap_err();
	assert!(
		!err.to_string().contains("configured for https only"),
		"https must not be refused on the scheme, got: {err}"
	);
	assert!(
		names_a_refused_connection(&err.to_string()),
		"it must fail on the socket instead, got: {err}"
	);
}

/// Pins the helper's accept/reject decisions on three planted strings, so
/// the wording the three tests above depend on cannot drift without this
/// test going red. The transport-error tests distinguish the socket from
/// the scheme guard by name; a helper that accepted the scheme rejection
/// would collapse that distinction and prove nothing.
#[test]
fn refused_connection_is_recognised_in_both_wordings() {
	assert!(names_a_refused_connection(
		"io: Connection refused (os error 111)"
	));
	assert!(names_a_refused_connection(
		"No connection could be made because the target machine actively refused it. (os error 10061)"
	));
	assert!(!names_a_refused_connection(
		"this agent is configured for https only"
	));
}

/// A canned HTTP answer: status line, extra headers, body. `Content-Length` is
/// computed from the body.
fn reply(status: &str, extra: &str, body: &str) -> String {
	format!(
		"HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{extra}\r\n{body}",
		body.len()
	)
}

/// A loopback server answering connection `n` with `script[n]` (the last one
/// for every connection after). `script` receives the server's own base, so
/// a `Location` can name it.
struct Fake {
	base: String,
	connections: std::sync::Arc<std::sync::atomic::AtomicUsize>,
	/// Request line of every request, in arrival order.
	paths: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

fn fake(script: impl FnOnce(&str) -> Vec<String>) -> Fake {
	use std::io::Write;
	use std::sync::atomic::{AtomicUsize, Ordering};
	use std::sync::{Arc, Mutex};

	let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
	let base = format!("http://{}", listener.local_addr().expect("addr"));
	let replies = script(&base);
	let connections = Arc::new(AtomicUsize::new(0));
	let paths = Arc::new(Mutex::new(Vec::new()));
	let (count, seen) = (connections.clone(), paths.clone());
	std::thread::spawn(move || {
		for mut stream in listener.incoming().flatten() {
			let n = count.fetch_add(1, Ordering::SeqCst);
			let answer = replies[n.min(replies.len() - 1)].clone();
			let seen = seen.clone();
			std::thread::spawn(move || {
				use std::io::Read;
				let mut request = Vec::new();
				let mut buf = [0u8; 1024];
				while !request.windows(4).any(|w| w == b"\r\n\r\n") {
					match stream.read(&mut buf) {
						Ok(0) | Err(_) => return,
						Ok(read) => request.extend_from_slice(&buf[..read]),
					}
				}
				let line = String::from_utf8_lossy(&request);
				seen.lock()
					.expect("paths")
					.push(line.lines().next().unwrap_or_default().to_string());
				let _ = stream.write_all(answer.as_bytes());
			});
		}
	});
	Fake {
		base,
		connections,
		paths,
	}
}

impl Fake {
	fn connections(&self) -> usize {
		self.connections.load(std::sync::atomic::Ordering::SeqCst)
	}
}

/// The API answers `api` and the releases page answers `page`; returns the
/// outcome of `latest_version` and the fake server.
fn ask(api: String, page: impl FnOnce(&str) -> String) -> (crate::Result<String>, Fake) {
	let server = fake(|base| vec![api, page(base)]);
	let source = GitHubSource::loopback(&server.base, MAX_METADATA_BYTES, 0);
	(source.latest_version(), server)
}

fn tag_page(base: &str) -> String {
	reply(
		"302 Found",
		&format!("Location: {base}/Glyndor/podup/releases/tag/v1.2.3\r\n"),
		"",
	)
}

#[test]
fn a_forbidden_api_answer_is_answered_by_the_releases_page() {
	let api = reply("403 Forbidden", "", "");
	let (got, server) = ask(api, tag_page);
	assert_eq!(got.unwrap(), "v1.2.3");
	assert_eq!(server.connections(), 2);
	let paths = server.paths.lock().unwrap().clone();
	assert!(
		paths[0].contains("/repos/Glyndor/podup/releases/latest"),
		"{paths:?}"
	);
	assert!(
		paths[1].contains("/Glyndor/podup/releases/latest"),
		"{paths:?}"
	);
}

#[test]
fn a_rate_limited_api_answer_is_answered_by_the_releases_page() {
	let api = reply("429 Too Many Requests", "retry-after: 60\r\n", "");
	let (got, server) = ask(api, tag_page);
	assert_eq!(got.unwrap(), "v1.2.3");
	assert_eq!(server.connections(), 2);
}

#[test]
fn a_releases_page_redirect_to_another_host_is_refused() {
	let api = reply("403 Forbidden", "", "");
	let (got, _) = ask(api, |_| {
		reply(
			"302 Found",
			"Location: https://example.com/Glyndor/podup/releases/tag/v1.2.3\r\n",
			"",
		)
	});
	let error = got.unwrap_err().to_string();
	assert!(error.contains("GitHub limited the questions"), "{error}");
}

#[test]
fn a_releases_page_redirect_to_another_repository_is_refused() {
	let api = reply("403 Forbidden", "", "");
	let (got, _) = ask(api, |base| {
		reply(
			"302 Found",
			&format!("Location: {base}/Someone/else/releases/tag/v1.2.3\r\n"),
			"",
		)
	});
	assert!(got.unwrap_err().to_string().contains("GitHub limited"));
}

#[test]
fn a_releases_page_redirect_without_a_tag_is_refused() {
	let api = reply("403 Forbidden", "", "");
	let (got, _) = ask(api, |base| {
		reply(
			"302 Found",
			&format!("Location: {base}/Glyndor/podup/releases\r\n"),
			"",
		)
	});
	assert!(got.unwrap_err().to_string().contains("GitHub limited"));
}

#[test]
fn a_releases_page_tag_that_is_not_a_version_is_refused() {
	let api = reply("403 Forbidden", "", "");
	let (got, _) = ask(api, |base| {
		reply(
			"302 Found",
			&format!("Location: {base}/Glyndor/podup/releases/tag/vnext\r\n"),
			"",
		)
	});
	assert!(got.unwrap_err().to_string().contains("GitHub limited"));
}

#[test]
fn a_releases_page_answer_without_redirect_is_refused() {
	let api = reply("403 Forbidden", "", "");
	let (got, _) = ask(api, |_| reply("200 OK", "", "<html>v1.2.3</html>"));
	assert!(got.unwrap_err().to_string().contains("GitHub limited"));
}

#[test]
fn a_missing_api_release_does_not_ask_the_releases_page() {
	let server = fake(|_| vec![reply("404 Not Found", "", "")]);
	let source = GitHubSource::loopback(&server.base, MAX_METADATA_BYTES, 0);
	let error = source.latest_version().unwrap_err().to_string();
	assert!(
		error.contains("cannot reach GitHub releases API"),
		"{error}"
	);
	assert_eq!(server.connections(), 1);
}

#[test]
fn a_one_megabyte_location_is_refused_without_being_read_whole() {
	let api = reply("403 Forbidden", "", "");
	let (got, _) = ask(api, |base| {
		let padding = "a".repeat(1024 * 1024);
		reply(
			"302 Found",
			&format!("Location: {base}/Glyndor/podup/releases/tag/v1.2.3{padding}\r\n"),
			"",
		)
	});
	let error = got.unwrap_err().to_string();
	assert!(error.contains("GitHub limited"), "{error}");
	assert!(!error.contains("aaaa"), "{error}");
}

#[test]
fn the_refusal_gives_minutes_and_not_the_header() {
	let reset = unix_now() + 600;
	let api = reply(
		"403 Forbidden",
		&format!("x-ratelimit-reset: {reset}\r\n"),
		"",
	);
	let (got, _) = ask(api, |_| reply("200 OK", "", ""));
	let error = got.unwrap_err().to_string();
	assert!(error.contains("try again in about 10 minutes"), "{error}");
	assert!(error.contains("/Glyndor/podup/releases"), "{error}");
	assert!(!error.contains("x-ratelimit"), "{error}");
	assert!(!error.contains(&reset.to_string()), "{error}");
}

#[test]
fn a_tag_is_taken_only_from_this_repositorys_tag_page() {
	let base = "https://github.com";
	let repo = "Glyndor/podup";
	assert_eq!(
		tag_from_location(&format!("{base}/{repo}/releases/tag/v1.2.3"), base, repo).as_deref(),
		Some("v1.2.3")
	);
	for refused in [
		"https://github.com.evil.example/Glyndor/podup/releases/tag/v1.2.3",
		"http://github.com/Glyndor/podup/releases/tag/v1.2.3",
		"https://github.com/Glyndor/other/releases/tag/v1.2.3",
		"https://github.com/Glyndor/podup/releases",
		"https://github.com/Glyndor/podup/releases/tag/vnext",
		"https://github.com/Glyndor/podup/releases/tag/v1.2.3?x=1",
		"/Glyndor/podup/releases/tag/v1.2.3",
	] {
		assert_eq!(tag_from_location(refused, base, repo), None, "{refused}");
	}
}

#[test]
fn the_wait_is_read_from_the_reset_time_or_retry_after_and_bounded() {
	let now = 1_000;
	let mut headers = ureq::http::HeaderMap::new();
	assert_eq!(wait_minutes(&headers, now), None);
	headers.insert("retry-after", "90".parse().unwrap());
	assert_eq!(wait_minutes(&headers, now), Some(2));
	headers.insert("x-ratelimit-reset", "1300".parse().unwrap());
	assert_eq!(wait_minutes(&headers, now), Some(5));
	headers.insert("x-ratelimit-reset", "999999999".parse().unwrap());
	assert_eq!(wait_minutes(&headers, now), Some(60));
	headers.insert("x-ratelimit-reset", "900".parse().unwrap());
	assert_eq!(wait_minutes(&headers, now), Some(1));
}

#[test]
fn a_releases_page_tag_serves_the_download_without_asking_the_api_again() {
	let server = fake(|base| {
		vec![
			reply("403 Forbidden", "", ""),
			tag_page(base),
			reply("200 OK", "", "binary"),
		]
	});
	let source = GitHubSource::loopback(&server.base, MAX_METADATA_BYTES, 1024);
	assert_eq!(source.latest_version().unwrap(), "v1.2.3");
	assert_eq!(source.fetch("podup-linux").unwrap(), b"binary".to_vec());
	assert_eq!(server.connections(), 3);
	let paths = server.paths.lock().unwrap().clone();
	assert!(
		paths[2].contains("/Glyndor/podup/releases/download/v1.2.3/podup-linux"),
		"{paths:?}"
	);
	assert!(!paths[2].contains("/repos/"), "{paths:?}");
}

#[test]
fn a_refusal_with_seconds_to_wait_says_about_two_minutes() {
	let api = reply(
		"403 Forbidden",
		"x-ratelimit-reset: soon\r\nretry-after: 120\r\n",
		"",
	);
	let (got, _) = ask(api, |_| reply("200 OK", "", ""));
	let error = got.unwrap_err().to_string();
	assert!(error.contains("try again in about 2 minutes"), "{error}");
}

#[test]
fn a_refusal_with_a_date_to_wait_until_says_try_again_later_with_the_releases_address() {
	let api = reply(
		"403 Forbidden",
		"retry-after: Wed, 21 Oct 2026 07:28:00 GMT\r\n",
		"",
	);
	let (got, server) = ask(api, |_| reply("200 OK", "", ""));
	let error = got.unwrap_err().to_string();
	assert!(error.contains("try again later"), "{error}");
	assert!(
		error.contains(&format!("{}/Glyndor/podup/releases", server.base)),
		"{error}"
	);
	assert!(!error.contains("minute"), "{error}");
	assert!(!error.contains("None"), "{error}");
}

#[test]
fn a_302_without_a_location_names_no_tag_and_says_github_limited() {
	let server = fake(|_| vec![reply("302 Found", "", "")]);
	let source = GitHubSource::loopback(&server.base, MAX_METADATA_BYTES, 0);
	assert!(source.tag_from_releases_page().is_none());

	let api = reply("403 Forbidden", "", "");
	let (got, _) = ask(api, |_| reply("302 Found", "", ""));
	let error = got.unwrap_err().to_string();
	assert!(error.contains("GitHub limited"), "{error}");
	assert!(error.contains("try again later"), "{error}");
}

#[test]
fn a_reset_30_seconds_ahead_says_about_1_minute() {
	let api = reply(
		"403 Forbidden",
		&format!("x-ratelimit-reset: {}\r\n", unix_now() + 30),
		"",
	);
	let (got, _) = ask(api, |_| reply("200 OK", "", ""));
	let error = got.unwrap_err().to_string();
	assert!(error.contains("try again in about 1 minute"), "{error}");
}

#[test]
fn wait_minutes_uses_the_reset_when_both_headers_are_present() {
	let now = 1_000;
	let mut headers = ureq::http::HeaderMap::new();
	headers.insert("retry-after", "90".parse().unwrap());
	headers.insert("x-ratelimit-reset", "1300".parse().unwrap());
	assert_eq!(wait_minutes(&headers, now), Some(5));
}

#[test]
fn a_reset_that_is_not_a_number_alone_gives_no_wait() {
	let now = 1_000;
	let mut headers = ureq::http::HeaderMap::new();
	headers.insert("x-ratelimit-reset", "soon".parse().unwrap());
	assert_eq!(wait_minutes(&headers, now), None);
}
