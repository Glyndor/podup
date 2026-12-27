use super::*;
use std::cell::Cell;

#[test]
fn a_deny_rule_is_judged_before_the_method_and_script_rules() {
	let extra = "deny b.x chunked\nallow-method a.m GET\n";
	assert_eq!(
		run(extra, "POST / HTTP/1.1", "Transfer-Encoding: chunked\r\n"),
		refused(403, "b.x")
	);
}

#[test]
fn a_path_rule_for_the_root_refuses_the_root_only() {
	let rule = "deny a.x path=/\n";
	assert_eq!(get(rule, "/"), refused(403, "a.x"));
	assert_eq!(get(rule, "/x"), passed());
}

#[test]
fn an_upgrade_needs_the_protocol_and_the_path_in_one_line() {
	let extra = "upgrade allow websocket /a\nupgrade allow h2c /ws\n";
	let headers = "Upgrade: websocket\r\nConnection: upgrade\r\n";
	assert_eq!(
		run(extra, "GET /ws HTTP/1.1", headers),
		refused(403, "upgrade.refused")
	);
}

#[test]
fn an_upgrade_prefix_is_not_given_to_a_path_that_another_reading_leaves() {
	let ask = |path: &str| {
		let headers = "Upgrade: websocket\r\nConnection: upgrade\r\n";
		run(
			"upgrade allow websocket /ws\n",
			&format!("GET {path} HTTP/1.1"),
			headers,
		)
	};
	for path in [
		"/ws/..;/admin",
		"/ws/..%3b/admin",
		"/ws/%2e%2e/admin",
		"/ws;x=1/chat",
	] {
		assert_eq!(ask(path), refused(403, "upgrade.refused"), "{path}");
	}
	// The paths whose readings all stay under the prefix keep their upgrade.
	for path in [
		"/ws",
		"/ws/x",
		"/ws/chat",
		"/ws/x;v=1",
		"/ws/.;/admin",
		"/ws/x/..;/admin",
	] {
		assert_eq!(ask(path), passed(), "{path}");
	}
}

#[test]
fn an_upgrade_is_not_granted_to_a_path_a_trimming_server_reads_outside_the_prefix() {
	let ask = |path: &str| {
		let headers = "Upgrade: websocket\r\nConnection: upgrade\r\n";
		run(
			"upgrade allow websocket /ws\n",
			&format!("GET {path} HTTP/1.1"),
			headers,
		)
	};
	// A server that drops the trailing space and then resolves `..` reads these as `/` and `/admin`.
	for path in ["/ws/..%20", "/ws/..%20/admin", "/ws/%2e%2e%20"] {
		assert_eq!(ask(path), refused(403, "upgrade.refused"), "{path}");
	}
	// Every reading stays under `/ws` here, also once the trailing dots and spaces are dropped: granted.
	for path in [
		"/ws/chat.",
		"/ws/chat",
		"/ws",
		"/ws/.%2e./x",
		"/ws/...%20/x",
	] {
		assert_eq!(ask(path), passed(), "{path}");
	}
	// The raw path is not under `/ws` at all.
	assert_eq!(ask("/ws./chat"), refused(403, "upgrade.refused"));
}

#[test]
fn a_path_rule_reads_the_path_a_trimming_server_resolves() {
	let rule = "deny a.x path=/admin\n";
	for path in ["/x/..%20/admin", "/x/..%20%20/admin", "/..%20/admin"] {
		assert_eq!(get(rule, path), refused(403, "a.x"), "{path}");
	}
	let prefix = "deny b.x prefix=/admin\n";
	for path in ["/x/..%20/admin", "/x/..%20%20/admin", "/..%20/admin"] {
		assert_eq!(get(prefix, path), refused(403, "b.x"), "{path}");
	}
	// Paths the trimming server leaves elsewhere still pass.
	assert_eq!(get(rule, "/x/admin"), passed());
	assert_eq!(get(rule, "/x/..%20/other"), passed());
}

#[test]
fn the_other_path_clauses_refuse_the_resolved_path_too() {
	let paths = ["/x/..%20/admin", "/x/..%20%20/admin", "/..%20/admin"];
	for rule in [
		"deny c.x last=admin\n",
		"deny c.x segment=admin\n",
		"deny c.x suffix=admin\n",
		"deny c.x segment-suffix=admin\n",
		"deny c.x segment-prefix=adm\n",
	] {
		for path in paths {
			assert_eq!(get(rule, path), refused(403, "c.x"), "{rule} {path}");
		}
	}
}

#[test]
fn a_script_rule_judges_a_trimmed_path_only_through_the_agreed_path() {
	let rule = "script s .php /index.php\n";
	// Refused: the request names a script that a trimming server reads as `/index.php`.
	assert_eq!(get(rule, "/x/..%20/index.php"), refused(403, "s"));
	// Not a script name, so the script rule does not look at it.
	assert_eq!(get(rule, "/x/..%20/admin"), passed());
}

#[test]
fn a_script_rule_reads_a_segment_with_and_without_its_parameters() {
	let rule = "script s .php /index.php\n";
	let rows = [
		("/secret;.php", refused(403, "s")),
		("/secret;x.php", refused(403, "s")),
		("/secret%3B.php", refused(403, "s")),
		("/dir;.php/x", refused(403, "s")),
		("/SECRET;.PHP", refused(403, "s")),
		("/secret.php;x", refused(403, "s")),
		("/index.php", passed()),
		("/a;b/c", passed()),
		("/a;.phpx", passed()),
	];
	for (path, expected) in rows {
		assert_eq!(get(rule, path), expected, "{path}");
	}
}

/// The trailing control bytes a lenient server may drop from the end of a segment: a tab, the line breaks, the other
/// C0 controls and DEL.
const CONTROLS: [&str; 7] = ["%09", "%0a", "%0d", "%0b", "%0c", "%1f", "%7f"];

#[test]
fn a_trailing_control_byte_after_a_dot_segment_does_not_hide_an_admin_path() {
	// A space and a tab, or a tab and a dot: a server drops them and then resolves `..` to `/admin`.
	for b in CONTROLS.iter().copied().chain(["%20%09", "%09."]) {
		let path = format!("/x/..{b}/admin");
		assert_eq!(
			get("deny a.x path=/admin\n", &path),
			refused(403, "a.x"),
			"{path}"
		);
		assert_eq!(
			get("deny a.x prefix=/admin\n", &path),
			refused(403, "a.x"),
			"{path}"
		);
	}
	// `...` followed by a tab: no reading makes it a dot segment (three dots are not one), so the rule passes it.
	assert_eq!(get("deny a.x path=/admin\n", "/x/...%09/admin"), passed());
}

#[test]
fn a_trailing_control_byte_after_an_admin_path_is_refused() {
	for b in CONTROLS.iter().copied().chain(["%20%09", "%09.", ".%09"]) {
		let path = format!("/admin{b}");
		assert_eq!(
			get("deny a.x path=/admin\n", &path),
			refused(403, "a.x"),
			"{path}"
		);
	}
}

#[test]
fn an_upgrade_is_not_granted_to_a_dot_segment_with_a_trailing_control_byte() {
	let ask = |path: &str| {
		let headers = "Upgrade: websocket\r\nConnection: upgrade\r\n";
		run(
			"upgrade allow websocket /ws\n",
			&format!("GET {path} HTTP/1.1"),
			headers,
		)
	};
	for b in CONTROLS.iter().copied().chain(["%20%09", "%09."]) {
		for path in [format!("/ws/..{b}/admin"), format!("/ws/..{b}")] {
			assert_eq!(ask(&path), refused(403, "upgrade.refused"), "{path}");
		}
	}
	// Every reading of these stays under `/ws`: granted.
	for path in ["/ws", "/ws/chat", "/ws/chat.", "/ws/chat%09"] {
		assert_eq!(ask(path), passed(), "{path}");
	}
}

#[test]
fn a_nul_in_the_path_is_refused_as_malformed_in_every_shape() {
	// The path parser refuses a decoded NUL before any rule sees the path, so no reading of it is judged.
	for path in ["/admin%00", "/admin%00.png", "/x/..%00/admin"] {
		assert_eq!(
			raw("deny a.x path=/admin\n", &format!("GET {path} HTTP/1.1")),
			refused(400, "core.malformed"),
			"{path}"
		);
	}
}

/// A request judged at its raw bytes, with a head limit of `limit` bytes.
pub(super) fn judged_raw(
	extra: &str,
	path: &str,
	headers: &str,
	limit: usize,
) -> Result<(), Refusal> {
	let bytes = format!("GET {path} HTTP/1.1\r\nHost: www.example.com\r\n{headers}\r\n");
	let request = crate::request::head::parse(bytes.as_bytes(), Some(limit), Some(100))
		.expect("a head")
		.expect("a whole head");
	judge(&policy(extra), &request).map(|_| ())
}

#[test]
fn an_upgrade_without_a_prefix_still_refuses_a_climbing_path() {
	let headers = "Upgrade: websocket\r\nConnection: upgrade\r\n";
	for path in ["/ws/../../x", "/../ws"] {
		assert_eq!(
			judged_raw("upgrade allow websocket\n", path, headers, 16_384)
				.expect_err("the climb refuses the grant")
				.rule,
			"upgrade.refused",
			"{path}"
		);
	}
	// A path that does not climb is still granted without a prefix; `/a/../b` resolves inside the root.
	assert!(judged_raw("upgrade allow websocket\n", "/ws/x", headers, 16_384).is_ok());
	assert!(judged_raw("upgrade allow websocket\n", "/a/../b", headers, 16_384).is_ok());
}

/// A path whose closure would cost more than the budget is refused as malformed, and an ordinary path of any length is
/// still judged.
#[test]
fn a_long_path_is_judged_or_refused_within_the_budget() {
	let rule = "deny a.x path=/admin\n";
	let ordinary = format!("/{}", vec!["segment"; 2_000].join("/"));
	assert!(judged_raw(rule, &ordinary, "", 16_384).is_ok());
	let hostile = format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(14_000));
	assert_eq!(
		judged_raw(rule, &hostile, "", 16_384)
			.expect_err("the budget refuses it")
			.rule,
		"core.malformed"
	);
}

/// The host is judged before any reading of the path is built: a path that would be refused for its cost is not
/// reached for a host that is not listed.
#[test]
fn an_unlisted_host_is_refused_before_the_cost_of_the_path() {
	let hostile = format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(14_000));
	let bytes = format!("GET {hostile} HTTP/1.1\r\nHost: evil.test\r\n\r\n");
	let request = crate::request::head::parse(bytes.as_bytes(), Some(16_384), Some(100))
		.expect("a head")
		.expect("a whole head");
	assert_eq!(
		judge(&policy("deny a.x path=/admin\n"), &request)
			.expect_err("the host is refused")
			.rule,
		"host.unlisted"
	);
}

/// The honest long paths the default head limit allows are judged, with their closure inside the budget.
#[test]
fn honest_long_paths_are_judged_under_the_default_head_limit() {
	let spaced = "/my%20file.txt".repeat(1_050);
	assert!(judged_raw("deny a.x path=/admin\n", &spaced, "", 16_384).is_ok());
	let names = "/%e4%b8%ad%e6%96%87/".repeat(700);
	assert!(judged_raw("deny a.x path=/admin\n", &names, "", 16_384).is_ok());
}

/// A form rule reads every reading of the path, not only the target as received: the dot segment the trailing-ignorables
/// step makes of `..%20`, the trailing dot the controls step leaves on `app.js.map.%09`, and the double slash the names
/// step makes of the empty `;` segment.
#[test]
fn a_form_rule_reads_every_reading_of_the_path() {
	assert_eq!(
		get("deny a.x form=dot-segment\n", "/x/..%20/admin"),
		refused(403, "a.x")
	);
	assert_eq!(
		get("deny a.x form=trailing-dot-space\n", "/app.js.map.%09"),
		refused(403, "a.x")
	);
	assert_eq!(
		get("deny a.x form=double-slash\n", "/a/;/b"),
		refused(403, "a.x")
	);
}

/// Under `limit head-bytes 65536` a legal 65,000-byte path is judged. The old fixed budget refused it as malformed.
#[test]
fn a_path_the_head_limit_allows_is_judged_and_not_refused_as_malformed() {
	let path = "/a%20b;".repeat(9_285);
	assert_eq!(
		judged_raw("limit head-bytes 65536\n", &path, "", 65_536).map_err(|r| r.rule),
		Ok(())
	);
}

/// Under the default head limit the same shape is judged, as it was before the budget followed the head limit. A path
/// too long for that limit never reaches the judge: its head is refused `limit.head`.
#[test]
fn the_same_shape_under_the_default_head_limit_is_judged_as_before() {
	let path = "/a%20b;".repeat(2_000);
	assert_eq!(
		judged_raw("", &path, "", 16_384).map_err(|r| r.rule),
		Ok(())
	);
	let long = "/a%20b;".repeat(9_285);
	let bytes = format!("GET {long} HTTP/1.1\r\nHost: www.example.com\r\n\r\n");
	let refusal = crate::request::head::parse(bytes.as_bytes(), Some(16_384), Some(100))
		.expect_err("the head limit refuses it");
	assert_eq!(refusal.rule, "limit.head");
}

/// The hostile shape of the review, under the default head limit, is still refused as malformed.
#[test]
fn the_hostile_shape_is_refused_as_malformed_under_the_default_head_limit() {
	let hostile = format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(14_000));
	assert_eq!(
		judged_raw("deny a.x path=/admin\n", &hostile, "", 16_384).map_err(|r| r.rule),
		Err("core.malformed".to_string())
	);
}

/// With the head limit off the budget is `WORK_WITHOUT_HEAD_LIMIT` (64 MiB): the review shape at a mebibyte costs about
/// 900 bytes of work per byte, far over it, so it is refused as malformed (its measured work is printed by
/// `path_closure_budget_tests.rs`).
#[test]
fn with_the_head_limit_off_a_path_past_the_ceiling_is_refused_as_malformed() {
	let raw = format!("/a./b%20/c%3b/d%5c/e%c0%ae/f%2f/{}", "z".repeat(1_000_000));
	assert_eq!(
		judged_raw("limit head-bytes off\n", &raw, "", 1 << 20).map_err(|r| r.rule),
		Err("core.malformed".to_string())
	);
}

/// The grant the judge makes before it was reordered, written the slow way: for every protocol and every line, the
/// path facts are asked again. Its answer is the contract of `upgrades_with`.
fn upgrades_slow(policy: &Policy, head: &Head, readings: &[Reading]) -> Vec<String> {
	let no_climb = readings.iter().all(|reading| !reading.climbed);
	head.upgrade
		.iter()
		.filter(|protocol| {
			policy.upgrades.iter().any(|line| {
				let named = match &line.protocols {
					Some(list) => list.contains(protocol),
					None => protocol.as_str() != "h2c",
				};
				let covered = |view: &[u8]| line.prefixes.iter().any(|p| under(view, p.as_bytes()));
				let every = readings.iter().all(|reading| covered(&reading.bytes));
				let agreed = head.target.agreed();
				let here = no_climb
					&& (line.prefixes.is_empty() || (every && agreed.is_some_and(covered)));
				named && here
			})
		})
		.cloned()
		.collect()
}

/// Every policy shape, protocol list and path the tests use, under, at and outside each prefix, with and without a
/// climbing reading: the grant is the one the slow reading gives.
#[test]
fn the_upgrade_grant_is_the_same_as_the_slow_reading_for_every_case() {
	let texts = [
		"upgrade allow websocket\n",
		"upgrade allow any\n",
		"upgrade allow websocket /ws\n",
		"upgrade allow websocket /ws/\n",
		"upgrade allow h2c /ws\n",
		"upgrade allow any /ws /a\n",
		"upgrade allow websocket /a\nupgrade allow foo /ws\n",
		"upgrade allow any /ws\nupgrade allow h2c\nupgrade allow websocket /ws/x\n",
	];
	let paths = [
		"/ws",
		"/ws/x",
		"/wsfoo",
		"/ws/../x",
		"/a/../ws/y",
		"/x",
		"/a/b",
		"/ws/./x",
		"/ws/a%2e%2e/b",
		"/a/%2e%2e/ws",
		"/ws/x%3b/y",
		"/",
		"/ws/",
	];
	let protocols = [
		"websocket",
		"h2c",
		"foo",
		"websocket,h2c",
		"foo, websocket, Foo",
		"h2c,foo,websocket",
	];
	for text in texts {
		let rules = policy(text);
		for path in paths {
			for list in protocols {
				let bytes = format!(
					"GET {path} HTTP/1.1\r\nHost: www.example.com\r\nUpgrade: {list}\r\nConnection: upgrade\r\n\r\n"
				);
				let request =
					crate::request::head::parse(bytes.as_bytes(), Some(16_384), Some(100))
						.expect("a head")
						.expect("a whole head");
				let readings = request.target.readings().expect("readings");
				let fast = upgrades_with(&rules, &request, &readings, || request.target.agreed());
				let slow = upgrades_slow(&rules, &request, &readings);
				assert_eq!(fast, slow, "{text:?} {path} {list}");
				assert_eq!(
					upgrades(&rules, &request, &readings),
					slow,
					"{text:?} {path} {list}"
				);
			}
		}
	}
}

/// A request that names 4,000 protocols, none of which the one line names, under `/ws` with an 8 KiB path: the path's
/// agreement is asked for at most once.
#[test]
fn an_upgrade_the_policy_does_not_name_asks_for_the_path_at_most_once() {
	let tokens: Vec<String> = (0..4_000).map(|i| format!("p{i}")).collect();
	let path = format!("/ws/{}", "a".repeat(8_000 - 4));
	let bytes = format!(
		"GET {path} HTTP/1.1\r\nHost: www.example.com\r\nUpgrade: {}\r\nConnection: upgrade\r\n\r\n",
		tokens.join(",")
	);
	let request = crate::request::head::parse(bytes.as_bytes(), Some(1 << 20), Some(100))
		.expect("a head")
		.expect("a whole head");
	let readings = request.target.readings().expect("readings");
	let rules = policy("upgrade allow websocket /ws\n");
	let asked = Cell::new(0usize);
	let granted = upgrades_with(&rules, &request, &readings, || {
		asked.set(asked.get() + 1);
		request.target.agreed()
	});
	assert!(granted.is_empty());
	assert!(
		asked.get() <= 1,
		"the path was asked for its agreement {} times",
		asked.get()
	);
}

/// An allowed host written with a trailing dot is the same host in the default mode: the judge allows it, and the upstream
/// head carries `Host: www.example.com` without the dot.
#[test]
fn a_trailing_dot_on_an_allowed_host_is_the_same_host_in_the_default_mode() {
	let rules = policy("");
	let request = head("GET / HTTP/1.1\r\nHost: www.example.com.\r\n\r\n");
	let verdict = judge(&rules, &request).expect("the host is allowed");
	assert_eq!(verdict.host, Some("www.example.com".to_string()));
	let peer: std::net::IpAddr = "127.0.0.1".parse().unwrap();
	let out = crate::request::upstream::head(&rules, &verdict, &request, peer).expect("the head");
	let text = String::from_utf8(out).unwrap();
	assert!(text.contains("\r\nHost: www.example.com\r\n"), "{text}");
	assert!(!text.contains("www.example.com."), "{text}");
}

#[test]
fn a_decoded_question_mark_or_hash_does_not_hide_a_script() {
	let rule = "deny base.double-encoding form=double-encoding\nscript php.entry .php @scripts\nset scripts /index.php\n";
	assert_eq!(get(rule, "/secret.php%3f"), refused(403, "php.entry"));
	assert_eq!(get(rule, "/secret.php%23"), refused(403, "php.entry"));
	assert_eq!(get(rule, "/index.php%3f"), refused(403, "php.entry"));
	assert_eq!(get(rule, "/index.php"), passed());
	assert_eq!(
		get(rule, "/secret.php%253f"),
		refused(403, "base.double-encoding")
	);
}
