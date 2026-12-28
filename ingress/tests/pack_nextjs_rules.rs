//! Each rule of the Next.js pack, shipped or optional, against the running program. The attack request is refused and
//! reaches no upstream, a control request passes, and the same attack passes when only that rule is excepted. The
//! judged headers are checked when empty and when repeated, and the response Content-Security-Policy reaches the client
//! untouched. The optional file is read through `include_str!`, so the file and the cases cannot drift apart.

mod support;

use support::{baseline_rules, status, upstream_lines, Filter, Upstream, OK};

/// The optional file of the pack, which holds the rules an operator may copy.
const OPTIONAL: &str = include_str!("../packs/nextjs/1.0.0/optional.policy");

/// One rule of the pack: its id, whether the file holds it as an optional rule, the request it refuses and a request
/// that passes while the rule is in force.
struct Case {
	rule: &'static str,
	optional: bool,
	attack: &'static str,
	control: &'static str,
}

/// The deny rules of the pack, each with the request it refuses.
const RULES: [Case; 11] = [
	Case {
		rule: "next.middleware-subrequest",
		optional: false,
		attack: "GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Middleware-Subrequest: middleware\r\n\r\n",
		control: "GET /login HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
	},
	Case {
		rule: "next.resume",
		optional: false,
		attack: "GET / HTTP/1.1\r\nHost: www.example.com\r\nNext-Resume: 1\r\n\r\n",
		control: "GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
	},
	Case {
		rule: "next.no-image-optimizer",
		optional: true,
		attack: "GET /_next/image?url=%2Fa.png&w=64&q=75 HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		control: "GET /images/a.png HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
	},
	Case {
		rule: "next.no-upgrade",
		optional: true,
		attack: "GET /ws HTTP/1.1\r\nHost: www.example.com\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n",
		control: "GET /ws HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
	},
	Case {
		rule: "next.null-origin",
		optional: true,
		attack: "POST /login HTTP/1.1\r\nHost: www.example.com\r\nOrigin: null\r\nContent-Length: 0\r\n\r\n",
		control: "POST /login HTTP/1.1\r\nHost: www.example.com\r\nOrigin: https://www.example.com\r\nContent-Length: 0\r\n\r\n",
	},
	Case {
		rule: "next.dev-null-origin",
		optional: true,
		attack: "GET /_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\nOrigin: null\r\n\r\n",
		control: "GET /_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
	},
	Case {
		rule: "next.no-locale-internal",
		optional: true,
		attack: "GET /en/_next/static/x.js HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		control: "GET /en/about HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
	},
	Case {
		rule: "next.no-chunked-rewrite",
		optional: true,
		attack: "DELETE /api/items/1 HTTP/1.1\r\nHost: www.example.com\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
		control: "DELETE /api/items/1 HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 0\r\n\r\n",
	},
	Case {
		rule: "next.path-placeholder",
		optional: true,
		attack: "GET /blog/[slug] HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		control: "GET /blog/slug HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
	},
	Case {
		rule: "next.unique-query",
		optional: true,
		attack: "GET /search?tag=a&tag=b HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		control: "GET /search?tag=a HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
	},
	Case {
		rule: "next.no-head-streaming",
		optional: true,
		attack: "HEAD /stream/feed HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		control: "GET /stream/feed HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
	},
];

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

/// The lines that put a rule in force: its optional line when it is optional, nothing otherwise.
fn rule_in_force(case: &Case) -> String {
	if case.optional {
		optional_line(case.rule)
	} else {
		String::new()
	}
}

/// The refusal that stays in force when a rule is excepted, for a request the program refuses on its own. An empty
/// name means the attack passes once the rule is excepted.
fn shadowed_by(rule: &str) -> &'static str {
	if rule == "next.no-upgrade" {
		"upgrade.refused"
	} else {
		""
	}
}

#[test]
fn each_rule_refuses_its_attack_passes_its_control_and_lets_the_attack_through_when_excepted() {
	for case in &RULES {
		let rule = case.rule;
		let upstream = Upstream::start(OK);
		let filter = Filter::start(upstream.port, &(in_force() + &rule_in_force(case)));
		let before = upstream.connections();
		assert_eq!(status(&filter.send(case.attack.as_bytes())), 403, "{rule}");
		assert_eq!(
			upstream.connections(),
			before,
			"{rule}: the attack reached the upstream"
		);
		let line = filter.line("\"event\":\"refused\"");
		let named = format!("\"rule\":\"{rule}\",\"status\":403,");
		assert!(line.contains(&named), "{rule}: {line}");
		assert_eq!(
			status(&filter.send(case.control.as_bytes())),
			200,
			"{rule}: control"
		);
		assert_eq!(
			upstream.connections(),
			before + 1,
			"{rule}: control did not reach the upstream"
		);

		let except = format!("{}except {rule} test\n", in_force() + &rule_in_force(case));
		let upstream = Upstream::start(OK);
		let filter = Filter::start(upstream.port, &except);
		let shadow = shadowed_by(rule);
		let got = filter.send(case.attack.as_bytes());
		if shadow.is_empty() {
			assert_eq!(status(&got), 200, "{rule}: excepted");
			upstream.wait_for(1);
		} else {
			assert_eq!(status(&got), 403, "{rule}: excepted");
			assert_eq!(
				upstream.connections(),
				0,
				"{rule}: excepted attack reached the upstream"
			);
			let line = filter.line("\"event\":\"refused\"");
			let named = format!("\"rule\":\"{shadow}\",\"status\":403,");
			assert!(line.contains(&named), "{rule}: {line}");
		}
	}
}

/// Starts the program with the rules in force and `extra`, sends one request and checks its status. A refused request
/// must name `rule` in the log and reach no upstream; a served request must reach the upstream.
fn send_expect(extra: &str, request: &str, want: u16, rule: &str) {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &(in_force() + extra));
	assert_eq!(
		status(&filter.send(request.as_bytes())),
		want,
		"{request:?}"
	);
	if rule.is_empty() {
		upstream.wait_for(1);
	} else {
		assert_eq!(
			upstream.connections(),
			0,
			"{request:?}: reached the upstream"
		);
		let line = filter.line("\"event\":\"refused\"");
		let named = format!("\"rule\":\"{rule}\",\"status\":{want},");
		assert!(line.contains(&named), "{request:?}: {line}");
	}
}

#[test]
fn a_judged_header_refuses_when_its_value_is_empty_or_repeated() {
	let cases: [(&str, &str); 4] = [
		(
			"GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Middleware-Subrequest:\r\n\r\n",
			"next.middleware-subrequest",
		),
		(
			"GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Middleware-Subrequest: a\r\nX-Middleware-Subrequest: b\r\n\r\n",
			"next.middleware-subrequest",
		),
		(
			"GET /login HTTP/1.1\r\nHost: www.example.com\r\nNext-Resume:\r\n\r\n",
			"next.resume",
		),
		(
			"GET /login HTTP/1.1\r\nHost: www.example.com\r\nNext-Resume: 1\r\nNext-Resume: 1\r\n\r\n",
			"next.resume",
		),
	];
	for (request, rule) in cases {
		send_expect("", request, 403, rule);
	}
}

#[test]
fn a_null_origin_header_is_refused_when_repeated_and_an_empty_one_passes() {
	let extra = optional_line("next.null-origin");
	send_expect(
		&extra,
		"POST /login HTTP/1.1\r\nHost: www.example.com\r\nOrigin: null\r\nOrigin: null\r\nContent-Length: 0\r\n\r\n",
		403,
		"next.null-origin",
	);
	send_expect(
		&extra,
		"POST /login HTTP/1.1\r\nHost: www.example.com\r\nOrigin:\r\nContent-Length: 0\r\n\r\n",
		200,
		"",
	);
}

#[test]
fn the_inbound_content_security_policy_is_stripped_and_is_not_stripped_when_excepted() {
	let request =
		"GET /login HTTP/1.1\r\nHost: www.example.com\r\nContent-Security-Policy:\r\n\r\n";
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &in_force());
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	assert!(
		!lines
			.iter()
			.any(|line| line.starts_with("content-security-policy")),
		"an empty inbound policy reached the upstream: {lines:?}"
	);
	let upstream = Upstream::start(OK);
	let filter = Filter::start(
		upstream.port,
		&(in_force() + "except next.inbound-csp test\n"),
	);
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	assert!(
		lines
			.iter()
			.any(|line| line.starts_with("content-security-policy")),
		"an excepted rule still stripped the header: {lines:?}"
	);
}

/// The response of the service, with a Content-Security-Policy that carries a nonce.
const POLICY_REPLY: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Security-Policy: default-src 'self'; script-src 'nonce-abc123'\r\nContent-Length: 2\r\n\r\nok";

#[test]
fn the_response_content_security_policy_reaches_the_client_untouched() {
	let upstream = Upstream::start(POLICY_REPLY);
	let filter = Filter::start(upstream.port, &in_force());
	let got = String::from_utf8_lossy(
		&filter.send(b"GET /login HTTP/1.1\r\nHost: www.example.com\r\n\r\n"),
	)
	.to_string();
	assert!(
		got.contains("Content-Security-Policy: default-src 'self'; script-src 'nonce-abc123'\r\n"),
		"{got:?}"
	);
}
