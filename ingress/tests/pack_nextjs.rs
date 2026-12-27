//! The Next.js pack against the running program: each rule in force refuses the request it names, and each optional
//! rule refuses its request with its example values. A refused request reaches no upstream. Every rule has a control
//! request near it that passes. The baseline and the pack are read through `packs::find`, and the optional file through
//! `include_str!`, so the file and the cases cannot drift apart.

mod support;

use support::{baseline_rules, status, upstream_lines, Filter, Upstream, OK};

/// The optional file of the pack, which holds the rules an operator may copy.
const OPTIONAL: &str = include_str!("../packs/nextjs/1.0.0/optional.policy");

/// A request, the status it gets and the rule that refuses it; an empty rule means it reaches the upstream.
type Case = (&'static str, u16, &'static str);

/// The rules of the Next.js pack without its header line.
fn nextjs_rules() -> String {
	let pack = podup_ingress::packs::find("nextjs", "1.0.0").expect("the Next.js pack is shipped");
	let mut lines = pack.rules.lines();
	let _ = lines.next();
	lines.collect::<Vec<&str>>().join("\n") + "\n"
}

/// The rules in force: the baseline and the Next.js pack, written into one file.
fn in_force() -> String {
	baseline_rules() + &nextjs_rules()
}

/// The one deny line of the optional file that names `id`, as the file writes it.
fn optional_line(id: &str) -> String {
	let found = OPTIONAL
		.lines()
		.find(|line| line.starts_with("deny ") && line.split_ascii_whitespace().nth(1) == Some(id));
	format!("{}\n", found.expect("the optional file holds the rule"))
}

/// Starts the program with the rules in force and `extra`, and checks each case: its status, the rule the log names,
/// and that a refused request reaches no upstream.
fn check(extra: &str, cases: &[Case]) {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &format!("{}{extra}", in_force()));
	for (request, want, rule) in cases {
		let bytes = upstream.received().len();
		let connections = upstream.connections();
		let got = filter.send(request.as_bytes());
		assert_eq!(status(&got), *want, "{request:?}");
		if rule.is_empty() {
			assert!(upstream.received().len() > bytes, "{request:?}");
		} else {
			assert_eq!(upstream.connections(), connections, "{request:?}");
			let line = filter.line("\"event\":\"refused\"");
			let named = format!("\"rule\":\"{rule}\",\"status\":{want},");
			assert!(line.contains(&named), "{request:?}: {line}");
		}
	}
}

#[test]
fn the_middleware_subrequest_header_is_refused() {
	check(
		"",
		&[
			(
				"GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Middleware-Subrequest: middleware\r\n\r\n",
				403,
				"next.middleware-subrequest",
			),
			(
				"GET /login HTTP/1.1\r\nHost: www.example.com\r\nx-MIDDLEWARE-subrequest: a\r\nX-Middleware-Subrequest: b\r\n\r\n",
				403,
				"next.middleware-subrequest",
			),
			(
				"GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Middleware-Subrequests: 1\r\n\r\n",
				200,
				"",
			),
		],
	);
}

#[test]
fn the_next_resume_header_is_refused() {
	check(
		"",
		&[
			(
				"GET /login HTTP/1.1\r\nHost: www.example.com\r\nNext-Resume: 1\r\n\r\n",
				403,
				"next.resume",
			),
			(
				"GET /login HTTP/1.1\r\nHost: www.example.com\r\nnEXT-rESUME: a\r\nNext-Resume: b\r\n\r\n",
				403,
				"next.resume",
			),
			(
				"GET / HTTP/1.1\r\nHost: www.example.com\r\nNext-Resumed: 1\r\n\r\n",
				200,
				"",
			),
		],
	);
}

#[test]
fn the_inbound_content_security_policy_is_stripped_and_the_request_served() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &in_force());
	let request = "GET /login HTTP/1.1\r\nHost: www.example.com\r\nContent-Security-Policy: default-src 'none'\r\n\
		Content-Security-Policy-Report-Only: default-src 'self'\r\ncontent-SECURITY-policy: a\r\n\r\n";
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	assert!(
		!lines
			.iter()
			.any(|line| line.starts_with("content-security-policy")),
		"a stripped header reached the upstream: {lines:?}"
	);
	assert!(
		lines.contains(&"host: www.example.com".to_string()),
		"{lines:?}"
	);
	let nonce = "GET /login HTTP/1.1\r\nHost: www.example.com\r\nContent-Security-Policy-Nonce: abc\r\n\r\n";
	assert_eq!(status(&filter.send(nonce.as_bytes())), 200);
	upstream.wait_for(2);
	let lines = upstream_lines(&upstream);
	assert!(
		lines.contains(&"content-security-policy-nonce: abc".to_string()),
		"a header the rule does not name was stripped: {lines:?}"
	);
}

#[test]
fn the_image_optimizer_rule_refuses_its_path_when_copied() {
	// The request the optional rule refuses passes while only the pack is in force.
	check(
		"",
		&[(
			"GET /_next/image?url=%2Fa.png&w=64&q=75 HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
			200,
			"",
		)],
	);
	check(
		&optional_line("next.no-image-optimizer"),
		&[
			(
				"GET /_next/image?url=%2Fa.png&w=64&q=75 HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
				403,
				"next.no-image-optimizer",
			),
			(
				"GET /_NEXT/Image HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
				403,
				"next.no-image-optimizer",
			),
			(
				"GET /_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
				200,
				"",
			),
		],
	);
}

#[test]
fn the_no_upgrade_rule_refuses_an_upgrade_when_copied() {
	// The same path without the upgrade passes while only the pack is in force: the program refuses an upgrade on its own.
	check(
		"",
		&[("GET /ws HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 200, "")],
	);
	check(
		&optional_line("next.no-upgrade"),
		&[
			(
				"GET /ws HTTP/1.1\r\nHost: www.example.com\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n",
				403,
				"next.no-upgrade",
			),
			(
				"GET /_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
				200,
				"",
			),
		],
	);
}

#[test]
fn the_null_origin_rule_refuses_a_post_when_copied() {
	// The request the optional rule refuses passes while only the pack is in force.
	check(
		"",
		&[(
			"POST /login HTTP/1.1\r\nHost: www.example.com\r\nOrigin: null\r\nContent-Length: 0\r\n\r\n",
			200,
			"",
		)],
	);
	check(
		&optional_line("next.null-origin"),
		&[
			(
				"POST /login HTTP/1.1\r\nHost: www.example.com\r\nOrigin: null\r\nContent-Length: 0\r\n\r\n",
				403,
				"next.null-origin",
			),
			(
				"POST /login HTTP/1.1\r\nHost: www.example.com\r\norigin: NULL\r\nContent-Length: 0\r\n\r\n",
				403,
				"next.null-origin",
			),
			(
				"POST /login HTTP/1.1\r\nHost: www.example.com\r\nOrigin: https://www.example.com\r\nContent-Length: 0\r\n\r\n",
				200,
				"",
			),
		],
	);
}

#[test]
fn the_development_null_origin_rule_refuses_the_framework_paths_when_copied() {
	// The request the optional rule refuses passes while only the pack is in force.
	check(
		"",
		&[(
			"GET /_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\nOrigin: null\r\n\r\n",
			200,
			"",
		)],
	);
	check(
		&optional_line("next.dev-null-origin"),
		&[
			(
				"GET /_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\nOrigin: null\r\n\r\n",
				403,
				"next.dev-null-origin",
			),
			(
				"GET /__nextjs_original-stack-frame HTTP/1.1\r\nHost: www.example.com\r\nOrigin: null\r\n\r\n",
				403,
				"next.dev-null-origin",
			),
			(
				"GET /_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\nOrigin: https://www.example.com\r\n\r\n",
				200,
				"",
			),
		],
	);
}

#[test]
fn the_locale_rule_refuses_the_locale_prefixed_framework_paths_when_copied() {
	// The request the optional rule refuses passes while only the pack is in force.
	check(
		"",
		&[(
			"GET /en/_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
			200,
			"",
		)],
	);
	check(
		&optional_line("next.no-locale-internal"),
		&[
			(
				"GET /en/_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
				403,
				"next.no-locale-internal",
			),
			(
				"GET /ES/_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
				403,
				"next.no-locale-internal",
			),
			(
				"GET /_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
				200,
				"",
			),
		],
	);
}

#[test]
fn the_chunked_rewrite_rule_refuses_a_chunked_delete_or_options_when_copied() {
	// The request the optional rule refuses passes while only the pack is in force.
	check(
		"",
		&[(
			"DELETE /api/items/1 HTTP/1.1\r\nHost: www.example.com\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
			200,
			"",
		)],
	);
	check(
		&optional_line("next.no-chunked-rewrite"),
		&[
			(
				"DELETE /api/items/1 HTTP/1.1\r\nHost: www.example.com\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
				403,
				"next.no-chunked-rewrite",
			),
			(
				"OPTIONS /api/items HTTP/1.1\r\nHost: www.example.com\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
				403,
				"next.no-chunked-rewrite",
			),
			(
				"DELETE /api/items/1 HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 0\r\n\r\n",
				200,
				"",
			),
		],
	);
}

#[test]
fn the_path_placeholder_rule_refuses_a_bracketed_segment_when_copied() {
	// The request the optional rule refuses passes while only the pack is in force.
	check(
		"",
		&[(
			"GET /blog/[slug] HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
			200,
			"",
		)],
	);
	check(
		&optional_line("next.path-placeholder"),
		&[
			(
				"GET /blog/[slug] HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
				403,
				"next.path-placeholder",
			),
			(
				"GET /blog/%5Bslug%5D HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
				403,
				"next.path-placeholder",
			),
			(
				"GET /blog/slug HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
				200,
				"",
			),
		],
	);
}

#[test]
fn an_excepted_rule_of_the_pack_leaves_the_policy_and_the_request_is_served() {
	check(
		"except next.middleware-subrequest test\n",
		&[(
			"GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Middleware-Subrequest: middleware\r\n\r\n",
			200,
			"",
		)],
	);
}

#[test]
fn ordinary_framework_traffic_reaches_the_upstream_with_the_pack_in_force() {
	check(
		"",
		&[
			(
				"POST / HTTP/1.1\r\nHost: www.example.com\r\nNext-Action: abc\r\nRSC: 1\r\nContent-Length: 0\r\n\r\n",
				200,
				"",
			),
			(
				"GET / HTTP/1.1\r\nHost: www.example.com\r\nRSC: 1\r\nNext-Router-Prefetch: 1\r\n\r\n",
				200,
				"",
			),
			(
				"GET /login HTTP/1.1\r\nHost: www.example.com\r\nRSC: 1\r\n\r\n",
				200,
				"",
			),
		],
	);
}

#[test]
fn a_server_action_on_a_published_port_reaches_the_upstream_with_that_port() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &format!("{}public-port 18092\n", in_force()));
	let got = filter.send(
		b"POST / HTTP/1.1\r\nHost: www.example.com:18092\r\nOrigin: http://www.example.com:18092\r\nNext-Action: abc\r\nRSC: 1\r\nContent-Length: 0\r\n\r\n",
	);
	assert_eq!(status(&got), 200);
	let received = String::from_utf8_lossy(&upstream.received()).into_owned();
	assert!(
		received.contains("Host: www.example.com:18092\r\n"),
		"{received}"
	);
	assert!(
		received.contains("X-Forwarded-Host: www.example.com:18092\r\n"),
		"{received}"
	);
	assert!(
		received.contains("Origin: http://www.example.com:18092\r\n"),
		"{received}"
	);
}
