//! The judge's rules for upgrades: which protocols a request may switch to, by the `upgrade allow` lines and their prefixes.
//! Uses the helpers of the file above.

use super::*;

#[test]
fn upgrades_are_refused_until_allowed() {
	let ask = |extra: &str, path: &str, protocol: &str| {
		let headers = format!("Upgrade: {protocol}\r\nConnection: upgrade\r\n");
		run(extra, &format!("GET {path} HTTP/1.1"), &headers)
	};
	let no = refused(403, "upgrade.refused");
	assert_eq!(ask("", "/ws", "websocket"), no);
	let ws = "upgrade allow websocket /ws\n";
	assert_eq!(ask(ws, "/ws/1", "websocket"), passed());
	for path in ["/chat", "/ws/../chat", "/WS"] {
		assert_eq!(ask(ws, path, "websocket"), no, "{path}");
	}
	assert_eq!(ask(ws, "/ws", "h2c"), no);
	assert_eq!(ask("upgrade allow any\n", "/x", "h2c"), no);
	assert_eq!(ask("upgrade allow h2c\n", "/x", "h2c"), passed());
	let both = "upgrade allow any\ndeny a.x upgrade\n";
	assert_eq!(ask(both, "/x", "websocket"), refused(403, "a.x"));
}

#[test]
fn an_upgrade_prefix_is_a_plain_prefix_of_the_path() {
	// A listed prefix matches a whole segment: `/wsx` is not under `/ws`, so it is refused.
	let got = run(
		"upgrade allow websocket /ws\n",
		"GET /wsx HTTP/1.1",
		"Upgrade: websocket\r\nConnection: upgrade\r\n",
	);
	assert_eq!(got, refused(403, "upgrade.refused"));
	let other = run(
		"upgrade allow websocket /ws\n",
		"GET /chat HTTP/1.1",
		"Upgrade: websocket\r\nConnection: upgrade\r\n",
	);
	assert_eq!(other, refused(403, "upgrade.refused"));
}

#[test]
fn an_upgrade_allowed_for_any_protocol_passes_websocket() {
	let headers = "Upgrade: websocket\r\nConnection: upgrade\r\n";
	assert_eq!(
		run("upgrade allow any\n", "GET /x HTTP/1.1", headers),
		passed()
	);
}

#[test]
fn a_partial_upgrade_allow_keeps_only_the_named_protocol() {
	let request = head("GET /ws HTTP/1.1\r\nHost: www.example.com\r\nUpgrade: WebSocket, h2c\r\nConnection: upgrade\r\n\r\n");
	let verdict = judge(&policy("upgrade allow websocket /ws\n"), &request).unwrap();
	assert_eq!(verdict.upgrade, vec!["websocket".to_string()]);
}

#[test]
fn two_upgrade_lines_that_neither_cover_the_request_refuse_it() {
	let headers = "Upgrade: websocket\r\nConnection: upgrade\r\n";
	let got = run(
		"upgrade allow h2c\nupgrade allow websocket /ws\n",
		"GET /chat HTTP/1.1",
		headers,
	);
	assert_eq!(got, refused(403, "upgrade.refused"));
}

#[test]
fn an_upgrade_prefix_matches_a_whole_segment_only() {
	let headers = "Upgrade: websocket\r\nConnection: upgrade\r\n";
	let ask = |extra: &str, path: &str| run(extra, &format!("GET {path} HTTP/1.1"), headers);
	let ws = "upgrade allow websocket /ws\n";
	assert_eq!(ask(ws, "/ws"), passed());
	assert_eq!(ask(ws, "/ws/x"), passed());
	assert_eq!(ask(ws, "/wsfoo"), refused(403, "upgrade.refused"));
	assert_eq!(ask(ws, "/ws."), refused(403, "upgrade.refused"));
	// `%2F` decodes to `/`: the allow reads the agreed path, `/ws/x`, as it did before.
	assert_eq!(ask(ws, "/ws%2Fx"), passed());
	// A prefix that ends in `/` matches everything under it, and nothing that only starts with it.
	let slash = "upgrade allow websocket /ws/\n";
	assert_eq!(ask(slash, "/ws/x"), passed());
	assert_eq!(ask(slash, "/ws"), refused(403, "upgrade.refused"));
}

/// A grant of an upgrade compares its prefix with case: `upgrade allow websocket /Chat` grants `/Chat` and refuses
/// `/chat`, and a prefix written in lower case refuses the path written in upper case.
#[test]
fn a_grant_compares_the_prefix_with_case() {
	let headers = "Upgrade: websocket\r\nConnection: upgrade\r\n";
	assert_eq!(
		run(
			"upgrade allow websocket /Chat\n",
			"GET /Chat HTTP/1.1",
			headers
		),
		passed()
	);
	assert_eq!(
		run(
			"upgrade allow websocket /Chat\n",
			"GET /chat HTTP/1.1",
			headers
		),
		refused(403, "upgrade.refused")
	);
	assert_eq!(
		run(
			"upgrade allow websocket /chat\n",
			"GET /Chat HTTP/1.1",
			headers
		),
		refused(403, "upgrade.refused")
	);
}

/// A refusal compares the path without case: a deny on `/Chat` refuses `/chat`, a prefix or a path in either case.
#[test]
fn a_refusal_compares_the_path_without_case() {
	assert_eq!(get("deny a.x path=/Chat\n", "/chat"), refused(403, "a.x"));
	assert_eq!(
		get("deny a.x prefix=/Chat\n", "/chat/x"),
		refused(403, "a.x")
	);
	assert_eq!(get("deny a.x path=/chat\n", "/CHAT"), refused(403, "a.x"));
}
