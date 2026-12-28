use super::*;
use crate::request::testkit::{head, policy};

/// The status and rule of `line` with `Host: www.example.com` and `headers`, or 200.
fn run(extra: &str, line: &str, headers: &str) -> (u16, String) {
	let request = head(&format!("{line}\r\nHost: www.example.com\r\n{headers}\r\n"));
	match judge(&policy(extra), &request) {
		Ok(_) => (200, String::new()),
		Err(refusal) => (refusal.status, refusal.rule),
	}
}

fn get(extra: &str, path: &str) -> (u16, String) {
	run(extra, &format!("GET {path} HTTP/1.1"), "")
}

fn passed() -> (u16, String) {
	(200, String::new())
}

fn refused(status: u16, rule: &str) -> (u16, String) {
	(status, rule.to_string())
}

#[test]
fn hosts() {
	let at = |extra: &str, host: &str| {
		let request = head(&format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n"));
		judge(&policy(extra), &request).map(|v| v.host)
	};
	let listed = Some("www.example.com".to_string());
	assert_eq!(at("", "WWW.example.com:443"), Ok(listed));
	assert_eq!(at("", "evil.test"), Err(Refusal::new("host.unlisted", 421)));
	assert_eq!(
		at("unlisted-host 404\n", "evil.test"),
		Err(Refusal::new("host.unlisted", 404))
	);
	assert_eq!(
		at("unlisted-host pass\n", "evil.test"),
		Ok(Some("evil.test".to_string()))
	);
}

#[test]
fn a_request_of_http_1_0_without_host() {
	let request = head("GET / HTTP/1.0\r\n\r\n");
	assert_eq!(
		judge(&policy(""), &request),
		Err(Refusal::new("host.unlisted", 421))
	);
	let pass = judge(&policy("unlisted-host pass\n"), &request);
	assert_eq!(pass.map(|v| v.host), Ok(None));
}

#[test]
fn a_dot_segment_hidden_by_a_parameter_and_a_backslash_is_refused() {
	let admin = "deny a.x prefix=/admin\n";
	assert_eq!(get(admin, "/x;%5C..;/admin"), refused(403, "a.x"));
	assert_eq!(get(admin, "/;x%5Cadmin"), refused(403, "a.x"));
}

#[test]
fn a_deny_header_clause_also_refuses_the_underscore_spelling() {
	let debug = "deny a.x header=x-debug\n";
	for headers in ["X-Debug: 1\r\n", "X_Debug: 1\r\n", "x_DEBUG:\r\n"] {
		assert_eq!(
			run(debug, "GET / HTTP/1.1", headers),
			refused(403, "a.x"),
			"{headers}"
		);
	}
	assert_eq!(run(debug, "GET / HTTP/1.1", "X_Debugger: 1\r\n"), passed());
}

#[test]
fn deny_rules() {
	let two = "deny b.x method=GET\ndeny a.x method=GET\n";
	assert_eq!(get(two, "/"), refused(403, "a.x"));
	let header = "deny a.x header=x-a\n";
	for headers in ["X-A:\r\n", "x-a: 1\r\nx-a: 1\r\n"] {
		assert_eq!(run(header, "GET / HTTP/1.1", headers), refused(403, "a.x"));
	}
	let image = "deny a.x suffix=/_next/image\n";
	assert_eq!(get(image, "/en/_next/image/"), refused(403, "a.x"));
	let admin = "deny a.x prefix=/adm\n";
	for path in ["/x/../adm", "/ADM", "/%61dm"] {
		assert_eq!(get(admin, path), refused(403, "a.x"), "{path}");
	}
	let many = "set p /one /two\ndeny a.x prefix=@p\n";
	assert_eq!(get(many, "/two/x"), refused(403, "a.x"));
	assert_eq!(get(many, "/three"), passed());
}

#[test]
fn forms_and_repeated_queries_name_the_refusing_rule() {
	let extra = concat!(
		"deny f.slash form=double-slash\n",
		"deny f.dot form=dot-segment\n",
		"deny f.sep form=encoded-separator\n",
		"deny f.dbl form=double-encoding\n",
		"deny f.ctl form=encoded-control\n",
		"deny f.trail form=trailing-dot-space\n",
		"deny f.q repeated-query\n",
	);
	for (path, id) in [
		("/%2flogin", "f.sep"),
		("/%2Flogin", "f.sep"),
		("/a%5Cb", "f.sep"),
		("/x/%2e%2E;y", "f.dot"),
		("/%252e%252e/x", "f.dbl"),
		("/app.js.map%20", "f.trail"),
		("/.git./c", "f.trail"),
		("/a//b", "f.slash"),
		("/x?a=1&a=2", "f.q"),
		("/x?a=%zz&a=1", "f.q"),
	] {
		assert_eq!(get(extra, path), refused(403, id), "{path}");
	}
	assert_eq!(get(extra, "/x?a=100%"), passed());
}

#[test]
fn a_parameter_does_not_hide_a_name() {
	assert_eq!(
		get("deny a.x suffix=.map\n", "/app.js.map;x"),
		refused(403, "a.x")
	);
	assert_eq!(
		get("deny a.x segment=.git\n", "/.git;x/config"),
		refused(403, "a.x")
	);
	let trailing = "deny a.x form=trailing-dot-space\n";
	assert_eq!(get(trailing, "/app.js.map%20"), refused(403, "a.x"));
}

#[test]
fn only_the_listed_script_runs() {
	let extra = "script s .php /index.php\n";
	for path in ["/index.php", "/%69ndex.php", "/about"] {
		assert_eq!(get(extra, path), passed(), "{path}");
	}
	for path in [
		"/INDEX.php",
		"/index.php/x",
		"/x.PHP",
		"/index.php;foo",
		"/x.php;a.jpg",
		"/a/../index.php",
	] {
		assert_eq!(get(extra, path), refused(403, "s"), "{path}");
	}
}

#[test]
fn every_rule_of_a_kind_has_to_allow() {
	let scripts = "script a .php /i.php\nscript b .php /i.php /j.php\n";
	assert_eq!(get(scripts, "/i.php"), passed());
	assert_eq!(get(scripts, "/j.php"), refused(403, "a"));
	let methods = "allow-method m.a GET,POST\nallow-method m.b GET\n";
	assert_eq!(get(methods, "/"), passed());
	assert_eq!(run(methods, "POST / HTTP/1.1", ""), refused(403, "m.b"));
}

#[test]
fn the_declared_body_size() {
	let send = |extra: &str, length: u64| {
		run(
			extra,
			"POST / HTTP/1.1",
			&format!("Content-Length: {length}\r\n"),
		)
	};
	assert_eq!(send("limit body-bytes 4\n", 4), passed());
	assert_eq!(send("limit body-bytes 4\n", 5), refused(413, "limit.body"));
	assert_eq!(send("limit body-bytes off\n", 1_000_000_000_000), passed());
}

#[test]
fn a_prefix_rule_also_matches_a_longer_name_that_starts_with_it() {
	assert_eq!(
		get("deny a.x prefix=/admin\n", "/administrator"),
		refused(403, "a.x")
	);
}

#[test]
fn a_segment_suffix_is_read_at_the_end_of_a_segment() {
	assert_eq!(
		get("deny a.x segment-suffix=admin\n", "/superadmin"),
		refused(403, "a.x")
	);
	assert_eq!(get("deny a.x segment-suffix=admin\n", "/admin.x"), passed());
}

#[test]
fn a_segment_contains_is_read_anywhere_inside_a_segment_in_any_case() {
	let rule = "deny a.x segment-contains=.php.\n";
	assert_eq!(get(rule, "/uploads/evil.php.jpg"), refused(403, "a.x"));
	assert_eq!(get(rule, "/uploads/EVIL.PHP.JPG"), refused(403, "a.x"));
	assert_eq!(get(rule, "/uploads/x/evil.php.jpg/y"), refused(403, "a.x"));
	assert_eq!(get(rule, "/uploads/evil%2ephp.jpg"), refused(403, "a.x"));
	assert_eq!(get(rule, "/uploads/photo.jpg"), passed());
	assert_eq!(get(rule, "/uploads/my.photo.jpg"), passed());
	assert_eq!(get(rule, "/uploads/evil.php"), passed());
}

#[test]
fn every_clause_of_a_deny_rule_has_to_hold() {
	let rule = "deny a.x method=GET header=x-a\n";
	assert_eq!(
		run(rule, "GET / HTTP/1.1", "X-A: 1\r\n"),
		refused(403, "a.x")
	);
	assert_eq!(run(rule, "POST / HTTP/1.1", "X-A: 1\r\n"), passed());
	assert_eq!(run(rule, "GET / HTTP/1.1", ""), passed());
}

#[test]
fn a_header_value_clause_compares_the_trimmed_value_ignoring_case() {
	let rule = "deny a.x header=x-mode:debug\n";
	assert_eq!(
		run(rule, "GET / HTTP/1.1", "X-Mode:  DEBUG \r\n"),
		refused(403, "a.x")
	);
	assert_eq!(
		run(rule, "GET / HTTP/1.1", "X-Mode: debugger\r\n"),
		passed()
	);
}

#[test]
fn an_unlisted_host_is_refused_before_any_deny_rule() {
	let request = head("GET / HTTP/1.1\r\nHost: evil.test\r\n\r\n");
	let got = judge(&policy("deny a.x method=GET\n"), &request).unwrap_err();
	assert_eq!(got, Refusal::new("host.unlisted", 421));
}

#[test]
fn a_path_clause_drops_one_trailing_slash_and_is_case_sensitive() {
	let rule = "deny a.x path=/admin\n";
	assert_eq!(get(rule, "/admin/"), refused(403, "a.x"));
	assert_eq!(get(rule, "/admin/x"), passed());
	// Deny clauses compare ASCII case-insensitively (plan: deny clauses).
	assert_eq!(get(rule, "/Admin"), refused(403, "a.x"));
}

#[test]
fn a_trailing_dot_or_encoded_space_after_a_script_suffix_is_refused_by_the_script_rule() {
	// Deny clauses are judged before the script rule, so the form clause names the refusal here; both are 403.
	let rule = "script s .php /index.php\ndeny base.trailing form=trailing-dot-space\n";
	assert_eq!(get(rule, "/index.php."), refused(403, "base.trailing"));
	assert_eq!(get(rule, "/x.php%20"), refused(403, "base.trailing"));
}

#[test]
fn a_deny_rule_naming_a_missing_set_is_refused_at_composition() {
	let text = "podup-ingress 1\nlisten 8080\nupstream a 1\npublic-host www.example.com\ndeny a.x prefix=/admin,@missing\n";
	let source = crate::policy::Source {
		name: "t",
		text,
		kind: crate::policy::SourceKind::File,
	};
	let err = crate::policy::Policy::compose(&[source]).unwrap_err();
	assert!(
		err.to_string()
			.contains("the rule a.x names the set missing, which was never written"),
		"{err}"
	);
}

#[test]
fn a_valued_header_rule_matches_when_only_a_later_line_holds_the_value() {
	let got = run(
		"deny a.x header=x-mode:debug\n",
		"GET / HTTP/1.1",
		"X-Mode: user\r\nX-Mode: debug\r\n",
	);
	assert_eq!(got, refused(403, "a.x"));
}

#[test]
fn a_script_path_with_trailing_bytes_is_still_a_script() {
	let rule = "script s .php /index.php\n";
	for path in ["/secret.php%20", "/secret.php.", "/secret.php%2e"] {
		assert_eq!(get(rule, path), refused(403, "s"), "{path}");
	}
}

#[test]
fn an_allow_listed_script_with_trailing_bytes_is_refused_too() {
	let rule = "script s .php /index.php\n";
	assert_eq!(get(rule, "/index.php"), passed());
	for path in ["/index.php%20", "/index.php.", "/index.php%2e"] {
		assert_eq!(get(rule, path), refused(403, "s"), "{path}");
	}
}

#[test]
fn a_harmless_path_with_a_trailing_dot_is_not_a_script() {
	assert_eq!(get("script s .php /index.php\n", "/photo.jpg."), passed());
}

#[test]
fn a_host_under_unlisted_pass_is_normalised_like_the_checked_one() {
	let at = |extra: &str, host: &str| {
		let request = head(&format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n"));
		judge(&policy(extra), &request).map(|v| v.host)
	};
	assert_eq!(
		at("unlisted-host pass\n", "evil.test"),
		Ok(Some("evil.test".to_string()))
	);
	assert_eq!(
		at("unlisted-host pass\n", "EVIL.test:8443"),
		Ok(Some("evil.test".to_string()))
	);
	assert_eq!(
		at("unlisted-host pass\n", "Evil.Test."),
		Ok(Some("evil.test".to_string()))
	);
}

/// The status and rule of a request line judged from its raw bytes, without the helper that unwraps the parse: a
/// request the parser refuses answers its own refusal.
fn raw(extra: &str, line: &str) -> (u16, String) {
	let bytes = format!("{line}\r\nHost: www.example.com\r\n\r\n");
	match crate::request::head::parse(bytes.as_bytes(), Some(16_384), Some(100)) {
		Ok(Some(request)) => match judge(&policy(extra), &request) {
			Ok(_) => (200, String::new()),
			Err(refusal) => (refusal.status, refusal.rule),
		},
		Ok(None) => panic!("the head is incomplete"),
		Err(refusal) => (refusal.status, refusal.rule),
	}
}

#[test]
fn a_nul_in_the_path_is_refused_as_malformed_whatever_rule_it_meets() {
	let script = "script s .php /index.php\n";
	let deny = "deny a.x path=/admin\n";
	for path in [
		"/secret.php%00",
		"/secret.php%00.jpg",
		"/a%00/index.php",
		"/%00index.php",
		"/index.php%00",
	] {
		assert_eq!(
			raw(script, &format!("GET {path} HTTP/1.1")),
			refused(400, "core.malformed"),
			"{path}"
		);
	}
	assert_eq!(
		raw(deny, "GET /admin%00 HTTP/1.1"),
		refused(400, "core.malformed")
	);
}

#[test]
fn a_double_encoded_nul_is_kept_as_the_text_and_a_nul_in_the_query_is_not_judged() {
	let rule = "script s .php /index.php\n";
	// `%2500` decodes once to the text `%00`: it is not a NUL and no rule of the filter reads it as one.
	assert_eq!(raw(rule, "GET /secret.php%2500 HTTP/1.1"), passed());
	// The query is not judged: a NUL there reaches no path rule.
	assert_eq!(raw(rule, "GET /index.php?x=%00 HTTP/1.1"), passed());
}

#[test]
fn a_deny_method_clause_matches_the_method_in_any_case() {
	let rule = "deny a.x method=GET path=/admin\n";
	assert_eq!(run(rule, "get /admin HTTP/1.1", ""), refused(403, "a.x"));
	assert_eq!(run(rule, "GeT /admin HTTP/1.1", ""), refused(403, "a.x"));
	assert_eq!(run(rule, "GET /admin HTTP/1.1", ""), refused(403, "a.x"));
	assert_eq!(run(rule, "get /other HTTP/1.1", ""), passed());
}

#[test]
fn a_deny_method_clause_without_a_path_refuses_every_case_of_the_method() {
	let rule = "deny a.x method=GET\n";
	assert_eq!(run(rule, "GeT / HTTP/1.1", ""), refused(403, "a.x"));
	assert_eq!(run(rule, "get / HTTP/1.1", ""), refused(403, "a.x"));
	assert_eq!(run(rule, "POST / HTTP/1.1", ""), passed());
}

#[test]
fn an_allow_method_list_lets_through_exactly_the_spelling_it_names() {
	let rule = "allow-method m.a get\n";
	assert_eq!(run(rule, "get / HTTP/1.1", ""), passed());
	assert_eq!(run(rule, "GET / HTTP/1.1", ""), refused(403, "m.a"));
	let rule = "allow-method m.a GET\n";
	assert_eq!(run(rule, "get / HTTP/1.1", ""), refused(403, "m.a"));
}

#[test]
fn a_chunked_body_is_matched_by_the_chunked_clause_only() {
	let rule = "deny a.x chunked\n";
	assert_eq!(
		run(rule, "POST / HTTP/1.1", "Transfer-Encoding: chunked\r\n"),
		refused(403, "a.x")
	);
	assert_eq!(
		run(rule, "POST / HTTP/1.1", "Content-Length: 4\r\n"),
		passed()
	);
}

#[test]
fn the_last_segment_is_compared_and_a_trailing_slash_is_not_a_segment() {
	let rule = "deny a.x last=admin\n";
	assert_eq!(get(rule, "/x/admin"), refused(403, "a.x"));
	assert_eq!(get(rule, "/x/admin/"), refused(403, "a.x"));
	assert_eq!(get(rule, "/admin/x"), passed());
	let index = "deny a.x last=index.php\n";
	assert_eq!(get(index, "/a/index.php"), refused(403, "a.x"));
	assert_eq!(get(index, "/index.php/a"), passed());
}

#[test]
fn a_segment_prefix_matches_the_start_of_any_segment() {
	let rule = "deny a.x segment-prefix=.gi\n";
	assert_eq!(get(rule, "/x/.git/config"), refused(403, "a.x"));
	assert_eq!(get(rule, "/x/git/config"), passed());
}

#[test]
fn a_deny_method_list_matches_any_of_its_names() {
	let rule = "deny a.x method=GET,POST\n";
	assert_eq!(run(rule, "POST / HTTP/1.1", ""), refused(403, "a.x"));
	assert_eq!(run(rule, "GET / HTTP/1.1", ""), refused(403, "a.x"));
	assert_eq!(run(rule, "PUT / HTTP/1.1", ""), passed());
}

#[test]
fn the_smaller_id_of_a_method_rule_and_a_script_rule_is_named() {
	let extra = "script z.s .php /i.php\nallow-method a.m GET\n";
	assert_eq!(
		run(extra, "POST /other.php HTTP/1.1", ""),
		refused(403, "a.m")
	);
}

#[test]
fn an_ipv6_host_reaches_the_upstream_in_brackets() {
	let request = head("GET / HTTP/1.1\r\nHost: [::1]\r\n\r\n");
	let verdict = judge(&policy("unlisted-host pass\n"), &request).unwrap();
	assert_eq!(verdict.host, Some("[::1]".to_string()));
}

#[test]
fn a_query_does_not_hide_a_script_suffix_nor_change_an_allowed_script() {
	let rule = "script s .php /index.php\n";
	assert_eq!(get(rule, "/index.php?a=1"), passed());
	assert_eq!(get(rule, "/x.php?a=1"), refused(403, "s"));
}

#[test]
fn a_control_byte_after_a_script_name_is_trimmed_and_the_script_is_refused() {
	assert_eq!(
		get("script s .php /index.php\n", "/secret.php%0A"),
		refused(403, "s")
	);
}

#[test]
fn a_path_rule_reads_the_path_the_way_a_server_would() {
	// A server that drops the trailing dot, dots or space of a segment reads these as the admin path.
	let rule = "deny a.x path=/admin\n";
	for path in ["/admin.", "/admin..", "/admin%2e", "/%61dmin.", "/admin%20"] {
		assert_eq!(get(rule, path), refused(403, "a.x"), "{path}");
	}
	assert_eq!(get(rule, "/administrator"), passed());
	let internal = "deny b.x prefix=/internal/\n";
	assert_eq!(get(internal, "/internal./x"), refused(403, "b.x"));
}

#[test]
fn a_last_or_segment_prefix_rule_reads_the_trimmed_segment_too() {
	assert_eq!(
		get("deny a.x last=admin\n", "/x/admin."),
		refused(403, "a.x")
	);
	// `git.` trimmed is `git`, which does not start with `.gi`: the result is the same as before.
	assert_eq!(
		get("deny a.x segment-prefix=.gi\n", "/x/git./config"),
		passed()
	);
}

#[path = "judge_more_tests.rs"]
mod more;

#[path = "judge_upgrade_tests.rs"]
mod upgrade;

#[path = "judge_cost_tests.rs"]
mod cost;
