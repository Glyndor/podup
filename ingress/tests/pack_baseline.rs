//! The baseline pack against the running program: every rule of the pack refuses the request it names, an exception
//! lets that request through, and the identity headers are stripped unless an exception names their rule.
//!
//! The program reads one file, so these cases hand it the pack's lines after the operator's header, in one file. The
//! single-file form is the one the generator will write when it composes the pack with the operator's rules. The crate
//! has no renderer for a composed policy, so these cases do not compose two sources themselves. The pack's lines are
//! read through `packs::find`, so the file and the cases cannot drift apart.

mod support;

use support::{
	baseline_rules as rules, identity_request, status, upstream_lines, Filter, Upstream, IDENTITY,
	OK,
};

/// A request, the status it gets and the rule that refuses it; an empty rule means it reaches the upstream.
const CASES: &[(&str, u16, &str)] = &[
	// base.double-slash
	(
		"GET //login HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.double-slash",
	),
	(
		"GET /a//b HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.double-slash",
	),
	// base.dot-segment
	(
		"GET /a/../login HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.dot-segment",
	),
	(
		"GET /a/%2e%2E/login HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.dot-segment",
	),
	(
		"GET /a/./login HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.dot-segment",
	),
	// base.encoded-separator. The decoded `/%2Flogin` reads `//login`, which base.double-slash refuses first.
	(
		"GET /a%2Flogin HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.encoded-separator",
	),
	(
		"GET /a%2flogin HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.encoded-separator",
	),
	(
		"GET /a%5cb HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.encoded-separator",
	),
	(
		"GET /a%5Cb HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.encoded-separator",
	),
	// base.double-encoding
	(
		"GET /%252e%252e/x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.double-encoding",
	),
	(
		"GET /%25%32%65 HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.double-encoding",
	),
	(
		"GET /%25%32e HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.double-encoding",
	),
	(
		"GET /%252%65 HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.double-encoding",
	),
	// base.encoded-control
	(
		"GET /a%0Ab HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.encoded-control",
	),
	// A NUL in the path is refused before any rule is read, with the status 400.
	(
		"GET /a%00b HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		400,
		"core.malformed",
	),
	// base.trailing. A lenient reading drops the trailing dots and spaces, so `/app.js.map.` also names
	// base.source-map and `/.git./config` also names base.repository; these paths name the trailing rule alone.
	(
		"GET /docs/readme.txt. HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.trailing",
	),
	(
		"GET /docs/readme.txt%20 HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.trailing",
	),
	(
		"GET /docs./config HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.trailing",
	),
	// base.source-map
	(
		"GET /assets/app.js.map HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.source-map",
	),
	(
		"GET /app.js.map;x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.source-map",
	),
	(
		"GET /assets/app.js%2Emap HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.source-map",
	),
	(
		"GET /A.MAP HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.source-map",
	),
	// base.repository
	(
		"GET /.git/config HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository",
	),
	(
		"GET /x/.GIT/HEAD HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository",
	),
	(
		"GET /.git HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository",
	),
	// base.env
	(
		"GET /.env HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.env",
	),
	(
		"GET /.env.local HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.env",
	),
	(
		"GET /app/.env HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.env",
	),
	// The paths no rule of the pack names.
	(
		"GET /login HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /a..b/.well-known/x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /caf%C3%A9 HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /100%25 HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /a%20b HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /a.b HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /assets/app.js HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /.github/x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /environment HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /git HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /app.map.html HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
];

/// The request one rule of the pack names, and the rule that names it. Each request names no other rule of the pack, so
/// excepting that rule lets it through; a path such as `/a/../login` also reads as `//login`, and is not used here.
const NAMED: &[(&str, &str)] = &[
	(
		"GET /%ff%fe HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.invalid-utf8",
	),
	(
		"GET /.git::$INDEX_ROOT HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.repository-stream",
	),
	(
		"GET /index.html::$data HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.alternate-stream",
	),
	(
		"GET //login HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.double-slash",
	),
	(
		"GET /a/.. HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.dot-segment",
	),
	(
		"GET /a%2fb HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.encoded-separator",
	),
	(
		"GET /%252e%252e/x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.double-encoding",
	),
	(
		"GET /a%0Ab HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.encoded-control",
	),
	(
		"GET /docs/readme.txt. HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.trailing",
	),
	(
		"GET /assets/app.js.map HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.source-map",
	),
	(
		"GET /.git/config HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.repository",
	),
	(
		"GET /.env HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"base.env",
	),
	// base.identity
	(
		"GET /login HTTP/1.1\r\nHost: www.example.com\r\nRemote-User: admin\r\n\r\n",
		"base.identity",
	),
	(
		"GET /login HTTP/1.1\r\nHost: www.example.com\r\nRemote_User: admin\r\n\r\n",
		"base.identity",
	),
	(
		"GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Remote-User: admin\r\n\r\n",
		"base.identity-x-remote-user",
	),
	(
		"GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-User: admin\r\n\r\n",
		"base.identity-x-forwarded-user",
	),
	(
		"GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Authenticated-User: admin\r\n\r\n",
		"base.identity-x-authenticated-user",
	),
	(
		"GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-WEBAUTH-USER: admin\r\n\r\n",
		"base.identity-x-webauth-user",
	),
];

#[test]
fn the_baseline_refuses_a_request_that_carries_a_remote_user_header() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &rules());
	for name in ["Remote-User", "Remote_User"] {
		let request =
			format!("GET /login HTTP/1.1\r\nHost: www.example.com\r\n{name}: admin\r\n\r\n");
		let bytes = upstream.received().len();
		let connections = upstream.connections();
		assert_eq!(status(&filter.send(request.as_bytes())), 403, "{name}");
		assert_eq!(upstream.connections(), connections, "{name}");
		assert_eq!(upstream.received().len(), bytes, "{name}");
		let line = filter.line("\"event\":\"refused\"");
		assert!(
			line.contains("\"rule\":\"base.identity\",\"status\":403,"),
			"{name}: {line}"
		);
	}
}

#[test]
fn every_rule_of_the_baseline_refuses_what_it_names() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &rules());
	for (request, want, rule) in CASES {
		let bytes = upstream.received().len();
		let connections = upstream.connections();
		let got = filter.send(request.as_bytes());
		assert_eq!(status(&got), *want, "{request:?}");
		if rule.is_empty() {
			assert!(upstream.received().len() > bytes, "{request:?}");
		} else {
			assert_eq!(upstream.connections(), connections, "{request:?}");
			assert_eq!(upstream.received().len(), bytes, "{request:?}");
			let line = filter.line("\"event\":\"refused\"");
			let named = format!("\"rule\":\"{rule}\",\"status\":{want},");
			assert!(line.contains(&named), "{request:?}: {line}");
		}
	}
}

#[test]
fn the_path_forms_of_the_double_slash_and_dot_rules_refuse_and_login_passes() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &rules());
	// Each form is refused by the rule that names it: the double-slash rule for the two slashes, the dot-segment rule
	// for `/a/../login`. The rule id is checked so that a 403 from another rule cannot hide a rule that is off.
	let refused = [
		("//login", "base.double-slash"),
		("/%2Flogin", "base.double-slash"),
		("/a/../login", "base.dot-segment"),
		("/a//b", "base.double-slash"),
	];
	for (path, rule) in refused {
		let request = format!("GET {path} HTTP/1.1\r\nHost: www.example.com\r\n\r\n");
		let bytes = upstream.received().len();
		let connections = upstream.connections();
		let got = filter.send(request.as_bytes());
		assert_eq!(status(&got), 403, "{path}");
		assert_eq!(upstream.connections(), connections, "{path}");
		assert_eq!(upstream.received().len(), bytes, "{path}");
		let line = filter.line("\"event\":\"refused\"");
		let named = format!("\"rule\":\"{rule}\",\"status\":403,");
		assert!(line.contains(&named), "{path}: {line}");
	}
	let bytes = upstream.received().len();
	let request = "GET /login HTTP/1.1\r\nHost: www.example.com\r\n\r\n";
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	assert!(upstream.received().len() > bytes);
}

#[test]
fn an_excepted_rule_lets_its_request_through() {
	for (request, rule) in NAMED {
		let upstream = Upstream::start(OK);
		let extra = format!("{}except {rule} test\n", rules());
		let filter = Filter::start(upstream.port, &extra);
		let got = filter.send(request.as_bytes());
		assert_eq!(status(&got), 200, "{request:?} with {rule} excepted");
		upstream.wait_for(1);
		assert!(
			!upstream.received().is_empty(),
			"{request:?} with {rule} excepted"
		);
	}
}

#[test]
fn without_the_pack_no_baseline_rule_refuses() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	for request in [
		"GET /.env HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"GET /.git/config HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"GET //login HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		"GET /app.js.map HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
	] {
		assert_eq!(status(&filter.send(request.as_bytes())), 200, "{request:?}");
	}
}

#[test]
fn the_baseline_keeps_every_identity_header_from_the_upstream() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &rules());
	assert_eq!(status(&filter.send(identity_request().as_bytes())), 200);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	for (name, _) in IDENTITY {
		let prefix = format!("{}:", name.to_ascii_lowercase());
		assert!(
			!lines.iter().any(|line| line.starts_with(&prefix)),
			"{name} reached the upstream: {lines:?}"
		);
	}
	assert!(
		lines.contains(&"x-forwarded-for: 127.0.0.1".to_string()),
		"the filter's own X-Forwarded-For is missing: {lines:?}"
	);
}

#[test]
fn an_exception_lets_every_identity_header_through_as_sent() {
	let upstream = Upstream::start(OK);
	let extra = format!("{}except base.client-identity test\n", rules());
	let filter = Filter::start(upstream.port, &extra);
	assert_eq!(status(&filter.send(identity_request().as_bytes())), 200);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	for (name, value) in IDENTITY {
		// The forwarded rewrite drops every `X-Forwarded-*` name from a client, so that one does not reach the upstream
		// with or without the exception; the strip rule is what removes it under `forwarded keep`.
		if name.eq_ignore_ascii_case("X-Forwarded-Client-IP") {
			continue;
		}
		let want = format!("{name}: {value}").to_ascii_lowercase();
		assert!(
			lines.contains(&want),
			"{want} did not reach the upstream: {lines:?}"
		);
	}
	assert!(
		lines.contains(&"x-forwarded-for: 127.0.0.1".to_string()),
		"the filter's own X-Forwarded-For is missing: {lines:?}"
	);
}

#[test]
fn a_keep_policy_hands_the_clients_own_forwarded_headers_to_the_upstream() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &format!("{}forwarded keep\n", rules()));
	assert_eq!(
		status(&filter.send(
			b"GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-For: 10.0.0.99\r\n\r\n"
		)),
		200
	);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	assert!(
		lines.contains(&"x-forwarded-for: 10.0.0.99".to_string()),
		"{lines:?}"
	);
}

#[test]
fn an_except_for_a_rule_the_file_does_not_hold_stops_the_program() {
	let path = support::policy_file(
		"127.0.0.1",
		support::free_port(),
		9,
		"except base.env test\n",
	);
	let mut child = std::process::Command::new(env!("CARGO_BIN_EXE_podup-ingress"))
		.arg(&path)
		.stdout(std::process::Stdio::null())
		.stderr(std::process::Stdio::piped())
		.spawn()
		.expect("the program runs");
	// A program that starts serves until it is stopped, so the wait is bounded: a start is a failure, not a hang.
	let end = std::time::Instant::now() + support::WAIT;
	let code = loop {
		if let Some(status) = child.try_wait().expect("the status is known") {
			break status.code();
		}
		if std::time::Instant::now() >= end {
			// The deadline has passed: the program is killed and reaped, as the bounded helper of `program.rs` does.
			let _ = child.kill();
			let _ = child.wait();
			panic!("the program started with an except for a rule its file does not hold");
		}
		std::thread::sleep(std::time::Duration::from_millis(20));
	};
	let mut stderr = String::new();
	if let Some(mut pipe) = child.stderr.take() {
		std::io::Read::read_to_string(&mut pipe, &mut stderr).expect("the error output is read");
	}
	assert_eq!(code, Some(2), "{stderr}");
	assert!(
		stderr.contains("except names an unknown rule: base.env"),
		"{stderr}"
	);
}
