//! The baseline pack against the running program, second set: the spellings and forms the first set does not reach, the
//! identity headers under the forwarded modes, and what an exception leaves in force.

mod support;

use support::{
	baseline_rules as rules, identity_request, status, upstream_lines, Filter, Upstream, IDENTITY,
	OK,
};

/// A request, the status it gets and the rule that refuses it; an empty rule means it reaches the upstream.
const FORMS: &[(&str, u16, &str)] = &[
	(
		"GET /a%0Db HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.encoded-control",
	),
	(
		"GET /a%7Fb HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.encoded-control",
	),
	(
		"GET /a%09b HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.encoded-control",
	),
	(
		"GET /%ff%fe HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.invalid-utf8",
	),
	(
		"GET /.svn/entries HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository",
	),
	(
		"GET /.hg/requires HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository",
	),
	// Every NTFS stream of a repository folder: the folder's name followed by a colon, whatever follows the colon. The
	// 8.3 short name (.GIT~1) is not modelled and stays open by decision.
	// A repository folder with the ::$DATA stream is also a segment that ends in ::$DATA, so base.alternate-stream, which
	// sorts before base.repository-stream, names it.
	(
		"GET /.git::$DATA HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	(
		"GET /.svn::$DATA HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	(
		"GET /a/.hg::$DATA/x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	(
		"GET /.git::$DATA/config HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	(
		"GET /.git%3a%3a$DATA HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	(
		"GET /.git::$INDEX_ALLOCATION HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository-stream",
	),
	(
		"GET /.git::$INDEX_ROOT HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository-stream",
	),
	(
		"GET /.git:$I30:$INDEX_ALLOCATION/config HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository-stream",
	),
	(
		"GET /.GIT:$i30:$index_allocation/HEAD HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository-stream",
	),
	(
		"GET /.git%3A$I30%3A$INDEX_ALLOCATION/config HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository-stream",
	),
	(
		"GET /a/.svn:x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository-stream",
	),
	(
		"GET /.hg: HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository-stream",
	),
	(
		"GET /.git: HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.repository-stream",
	),
	// The stream of a file is refused by its own rule.
	(
		"GET /app.js.map::$DATA HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	(
		"GET /app.js.map:$DATA HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	(
		"GET /index.html::$data HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	// The one-colon stream of a file is refused too: a segment that ends in :$DATA, in any of its spellings.
	(
		"GET /index.php:$DATA HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	(
		"GET /index.php%3a$DATA HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	(
		"GET /index.php::$DATA HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	(
		"GET /index.php:$data HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.alternate-stream",
	),
	// Names that hold a colon but are not a repository folder's stream pass. .gitignore and .github are not .git:.
	(
		"GET /.github/x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /.gitignore HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /a:b HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /time/12:30 HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /urn:isbn:1 HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /x/git:y HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	// The invalid UTF-8 rule reads the decoded path, so a query is not read by it: /?q=%ff reaches the upstream.
	(
		"GET /?q=%ff HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	// Windows readings outside the claim of the pack (see the comments of rules.policy): a trailing dot or space before
	// the colon, and the default stream of a file written with the colon alone. No rule of the pack names them, and they
	// pass today. The model does not read Windows names, and no clause refuses a colon inside a segment. A stream written
	// with the colon and $DATA is named by base.alternate-stream, so app.js.map:$DATA is refused above, not here.
	(
		"GET /.git.:x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /.git.%20:x HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /app.js.map: HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /%2eenv HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.env",
	),
	(
		"GET /a.envx HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		200,
		"",
	),
	(
		"GET /a// HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.double-slash",
	),
	(
		"GET /app.js.map/ HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.source-map",
	),
	// A decoded ? ends the path (see path.rs): a server that reads the query separator there reads app.js.map as the file,
	// so the source-map rule refuses the spelling too.
	(
		"GET /app.js.map%3f HTTP/1.1\r\nHost: www.example.com\r\n\r\n",
		403,
		"base.source-map",
	),
];

#[test]
fn every_form_is_answered_as_the_rule_that_names_it_says() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &rules());
	for (request, want, rule) in FORMS {
		let bytes = upstream.received().len();
		let got = filter.send(request.as_bytes());
		assert_eq!(status(&got), *want, "{request:?}");
		if rule.is_empty() {
			assert!(upstream.received().len() > bytes, "{request:?}");
		} else {
			let line = filter.line("\"event\":\"refused\"");
			let named = format!("\"rule\":\"{rule}\",\"status\":{want},");
			assert!(line.contains(&named), "{request:?}: {line}");
		}
	}
}

#[test]
fn a_keep_policy_hands_the_clients_own_real_ip_to_the_upstream() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &format!("{}forwarded keep\n", rules()));
	let request = "GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-For: 10.0.0.99\r\nX-Real-IP: 10.0.0.98\r\n\r\n";
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	for want in ["x-forwarded-for: 10.0.0.99", "x-real-ip: 10.0.0.98"] {
		assert!(
			lines.contains(&want.to_string()),
			"{want} is missing: {lines:?}"
		);
	}
}

#[test]
fn a_keep_policy_strips_every_identity_header_with_the_pack_in_force() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &format!("{}forwarded keep\n", rules()));
	assert_eq!(status(&filter.send(identity_request().as_bytes())), 200);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	for (name, _) in IDENTITY {
		let prefix = format!("{}:", name.to_ascii_lowercase());
		assert!(
			!lines.iter().any(|line| line.starts_with(&prefix)),
			"{name} reached the upstream under forwarded keep: {lines:?}"
		);
	}
}

#[test]
fn two_fields_of_one_identity_header_are_both_stripped() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, &rules());
	let request = "GET /login HTTP/1.1\r\nHost: www.example.com\r\nClient-IP: 10.0.0.1\r\nClient-IP: 10.0.0.2\r\n\r\n";
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	assert!(
		!lines.iter().any(|line| line.starts_with("client-ip:")),
		"a Client-IP field reached the upstream: {lines:?}"
	);
}

#[test]
fn a_trusted_proxy_lets_the_identity_header_through_only_when_the_strip_is_excepted() {
	let request =
		"GET /login HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-Client-IP: 10.0.0.11\r\n\r\n";
	let upstream = Upstream::start(OK);
	let filter = Filter::start(
		upstream.port,
		&format!("{}trusted-proxy 127.0.0.1\n", rules()),
	);
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	assert!(
		!lines
			.iter()
			.any(|line| line.starts_with("x-forwarded-client-ip:")),
		"the strip did not remove the header from a trusted proxy: {lines:?}"
	);
	let upstream = Upstream::start(OK);
	let extra = format!(
		"{}trusted-proxy 127.0.0.1\nexcept base.client-identity test\n",
		rules()
	);
	let filter = Filter::start(upstream.port, &extra);
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	upstream.wait_for(1);
	let lines = upstream_lines(&upstream);
	assert!(
		lines.contains(&"x-forwarded-client-ip: 10.0.0.11".to_string()),
		"the excepted header did not reach the upstream from a trusted proxy: {lines:?}"
	);
}

#[test]
fn an_exception_for_the_identity_rule_keeps_the_other_refusals() {
	let extra = format!("{}except base.client-identity test\n", rules());
	let filter = Filter::start(Upstream::start(OK).port, &extra);
	for (path, rule) in [("/.env", "base.env"), ("/.git/config", "base.repository")] {
		let request = format!("GET {path} HTTP/1.1\r\nHost: www.example.com\r\n\r\n");
		assert_eq!(status(&filter.send(request.as_bytes())), 403, "{path}");
		let line = filter.line("\"event\":\"refused\"");
		assert!(
			line.contains(&format!("\"rule\":\"{rule}\"")),
			"{path}: {line}"
		);
	}
}
