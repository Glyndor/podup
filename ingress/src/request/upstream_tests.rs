use super::*;
use crate::request::judge::judge;
use crate::request::testkit::{head as parsed, policy};

/// The head sent upstream for `GET /` with `headers`, from `peer`.
fn sent(extra: &str, peer: &str, headers: &str) -> String {
	let policy = policy(extra);
	let request = parsed(&format!(
		"GET / HTTP/1.1\r\nHost: WWW.example.com:443\r\n{headers}\r\n"
	));
	let verdict = judge(&policy, &request).unwrap();
	String::from_utf8(head(&policy, &verdict, &request, peer.parse().unwrap()).unwrap()).unwrap()
}

#[test]
fn an_untrusted_peer_cannot_forge_who_it_is() {
	let got = sent(
		"",
		"10.9.9.9",
		"X-Forwarded-For: 1.1.1.1\r\nForwarded: x\r\nX-Real-IP: y\r\nProxy-Authorization: z\r\nConnection: X-Secret\r\nX-Secret: s\r\nTE: trailers\r\nAccept: */*\r\n",
	);
	assert_eq!(
		got,
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nAccept: */*\r\nX-Forwarded-For: 10.9.9.9\r\nX-Real-IP: 10.9.9.9\r\nX-Forwarded-Host: www.example.com\r\nX-Forwarded-Proto: https\r\nConnection: close\r\n\r\n"
	);
}

#[test]
fn a_trusted_proxy_keeps_its_headers() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-For: 9.9.9.9\r\nX-Forwarded-Proto: http\r\n",
	);
	assert!(got.contains("X-Forwarded-For: 9.9.9.9, 10.0.0.1\r\n"));
	assert!(got.contains("X-Forwarded-Proto: http\r\n"));
	assert!(got.contains("X-Real-IP: 9.9.9.9\r\n"));
	assert_eq!(got.matches("X-Forwarded-Proto").count(), 1);
}

#[test]
fn a_trusted_peers_forwarded_header_does_not_reach_the_upstream() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-For: 6.6.6.6, 5.5.5.5\r\nForwarded: for=9.9.9.9\r\n",
	);
	assert!(!got.contains("\nForwarded:"), "{got}");
	assert!(got.contains("X-Real-IP: 5.5.5.5\r\n"), "{got}");
}

#[test]
fn keep_passes_what_the_client_sent_and_adds_nothing() {
	let got = sent(
		"forwarded keep\n",
		"10.9.9.9",
		"X-Forwarded-For: 1.2.3.4\r\nX-Real-IP: 5.6.7.8\r\n",
	);
	assert_eq!(
		got,
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-For: 1.2.3.4\r\nX-Real-IP: 5.6.7.8\r\nConnection: close\r\n\r\n"
	);
}

#[test]
fn strip_removes_every_case_until_excepted() {
	let headers = "content-security-policy: a\r\nContent-Security-Policy: b\r\nTE: x\r\n";
	let strip = "strip t content-security-policy te\n";
	let got = sent(strip, "1.1.1.1", headers).to_ascii_lowercase();
	assert!(!got.contains("content-security-policy"));
	assert!(!got.contains("te: x"));
	let kept = sent(&format!("{strip}except t wanted\n"), "1.1.1.1", headers);
	assert!(kept.contains("content-security-policy: a\r\n"));
	assert!(!kept.contains("TE: x"));
}

#[test]
fn pass_sends_the_normalised_host_the_client_sent() {
	let policy = policy("unlisted-host pass\n");
	let request = parsed("GET / HTTP/1.1\r\nHost: Evil.test:99\r\n\r\n");
	let verdict = judge(&policy, &request).unwrap();
	let out = head(&policy, &verdict, &request, "1.1.1.1".parse().unwrap());
	let out = String::from_utf8(out.unwrap()).unwrap();
	assert!(out.contains("\r\nHost: evil.test\r\n"));
}

#[test]
fn an_allowed_upgrade_asks_for_it_upstream() {
	let got = sent(
		"upgrade allow websocket\n",
		"1.1.1.1",
		"Upgrade: websocket, h2c\r\nConnection: upgrade\r\n",
	);
	assert!(got.ends_with("Connection: upgrade\r\nUpgrade: websocket\r\n\r\n"));
	assert!(!got.contains("h2c"));
}

#[test]
fn an_untrusted_peer_cannot_forge_identity_with_underscore_names() {
	let got = sent(
		"",
		"10.9.9.9",
		"X_Forwarded_For: 1.1.1.1\r\nX_Real_IP: 2.2.2.2\r\nX_Forwarded_Proto: http\r\nx_forwarded_host: evil.test\r\nForwarded: for=3.3.3.3\r\nX-Forwarded_For: 4.4.4.4\r\n",
	);
	assert_eq!(
		got,
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Forwarded-For: 10.9.9.9\r\nX-Real-IP: 10.9.9.9\r\nX-Forwarded-Host: www.example.com\r\nX-Forwarded-Proto: https\r\nConnection: close\r\n\r\n"
	);
}

#[test]
fn behind_a_trusted_proxy_only_the_hyphen_spelling_is_believed() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-For: 9.9.9.9\r\nX_Forwarded_For: 8.8.8.8\r\nX_Forwarded_Host: evil.test\r\nX_Forwarded_Proto: http\r\nX_Real_IP: 7.7.7.7\r\nX-Forwarded-Proto: http\r\nX_Custom: 1\r\n",
	);
	assert_eq!(
		got,
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nX_Custom: 1\r\nX-Forwarded-For: 9.9.9.9, 10.0.0.1\r\nX-Real-IP: 9.9.9.9\r\nX-Forwarded-Host: www.example.com\r\nX-Forwarded-Proto: http\r\nConnection: close\r\n\r\n"
	);
}

#[test]
fn in_keep_mode_the_underscore_spelling_passes_like_the_hyphen_one() {
	let got = sent(
		"forwarded keep\n",
		"10.9.9.9",
		"X_Forwarded_For: 1.2.3.4\r\n",
	);
	assert_eq!(
		got,
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nX_Forwarded_For: 1.2.3.4\r\nConnection: close\r\n\r\n"
	);
}

#[test]
fn underscore_spellings_of_hop_by_hop_and_stripped_names_are_removed() {
	let got = sent(
		"strip k x-api-key\n",
		"1.1.1.1",
		"Proxy_Authorization: z\r\nKeep_Alive: timeout=5\r\nX_Api_Key: secret\r\nConnection: X_Secret\r\nX_Secret: s\r\nAccept: */*\r\n",
	);
	assert_eq!(
		got,
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nAccept: */*\r\nX-Forwarded-For: 1.1.1.1\r\nX-Real-IP: 1.1.1.1\r\nX-Forwarded-Host: www.example.com\r\nX-Forwarded-Proto: https\r\nConnection: close\r\n\r\n"
	);
}

#[test]
fn an_ordinary_underscore_header_passes_byte_for_byte() {
	let got = sent("", "1.1.1.1", "X_Custom: a_b=c; d\r\n");
	assert!(got.contains("\r\nX_Custom: a_b=c; d\r\nX-Forwarded-For: 1.1.1.1\r\n"));
}

#[test]
fn an_http_10_request_without_a_host_goes_up_as_http_10_without_one() {
	let policy = policy("unlisted-host pass\n");
	let request = parsed("GET / HTTP/1.0\r\n\r\n");
	let verdict = judge(&policy, &request).unwrap();
	let got =
		String::from_utf8(head(&policy, &verdict, &request, "10.9.9.9".parse().unwrap()).unwrap())
			.unwrap();
	assert!(got.starts_with("GET / HTTP/1.0\r\n"), "{got}");
	assert!(!got.to_ascii_lowercase().contains("\r\nhost:"), "{got}");
}

#[test]
fn a_trusted_peer_cannot_send_a_header_its_connection_list_names() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"Connection: X-Secret\r\nX-Secret: s\r\n",
	);
	assert!(!got.contains("X-Secret"), "{got}");
}

#[test]
fn an_empty_forwarded_for_from_a_trusted_peer_gives_one_clean_chain() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-For:\r\n",
	);
	assert!(got.contains("X-Forwarded-For: 10.0.0.1\r\n"), "{got}");
}

#[test]
fn two_forwarded_for_lines_from_a_trusted_peer_are_joined_in_order() {
	let headers = "X-Forwarded-For: 1.1.1.1\r\nX-Forwarded-For: 2.2.2.2\r\n";
	let got = sent("trusted-proxy 10.0.0.0/8\n", "10.0.0.1", headers);
	assert!(
		got.contains("X-Forwarded-For: 1.1.1.1, 2.2.2.2, 10.0.0.1\r\n"),
		"{got}"
	);
}

#[test]
fn a_trusted_forwarded_host_is_replaced_by_the_filters_own() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-Host: a.test\r\n",
	);
	assert_eq!(got.matches("X-Forwarded-Host").count(), 1, "{got}");
	assert!(
		got.contains("X-Forwarded-Host: www.example.com\r\n"),
		"{got}"
	);
	assert!(!got.contains("a.test"), "{got}");
}

#[test]
fn a_trailing_comma_in_a_forwarded_for_value_leaves_no_empty_part() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-For: 1.1.1.1,\r\n",
	);
	assert!(
		got.contains("X-Forwarded-For: 1.1.1.1, 10.0.0.1\r\n"),
		"{got}"
	);
}

#[test]
fn a_forwarded_for_value_of_only_spaces_adds_no_part() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-For:    \r\n",
	);
	assert!(got.contains("X-Forwarded-For: 10.0.0.1\r\n"), "{got}");
}

#[test]
fn a_forwarded_for_value_with_an_empty_middle_part_keeps_the_others_in_order() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-For: 1.1.1.1, ,2.2.2.2\r\n",
	);
	assert!(
		got.contains("X-Forwarded-For: 1.1.1.1, 2.2.2.2, 10.0.0.1\r\n"),
		"{got}"
	);
}

#[test]
fn a_forwarded_for_value_with_two_addresses_is_two_parts_not_one() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-For: 1.1.1.1, 2.2.2.2\r\n",
	);
	assert!(
		got.contains("X-Forwarded-For: 1.1.1.1, 2.2.2.2, 10.0.0.1\r\n"),
		"{got}"
	);
}

#[test]
fn an_untrusted_hyphenated_forwarded_proto_is_replaced_by_the_policy_value() {
	let got = sent("", "10.9.9.9", "X-Forwarded-Proto: http\r\n");
	assert_eq!(got.matches("X-Forwarded-Proto").count(), 1, "{got}");
	assert!(got.contains("X-Forwarded-Proto: https\r\n"), "{got}");
}

#[test]
fn an_ipv4_mapped_trusted_peer_is_written_as_plain_ipv4() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"::ffff:10.0.0.1",
		"X-Forwarded-For: 9.9.9.9\r\n",
	);
	assert!(
		got.contains("X-Forwarded-For: 9.9.9.9, 10.0.0.1\r\n"),
		"{got}"
	);
	assert!(got.contains("X-Real-IP: 9.9.9.9\r\n"), "{got}");
	assert!(!got.contains("::ffff:"), "{got}");
}

#[test]
fn a_connection_that_names_a_custom_header_strips_it_as_before() {
	let got = sent("", "10.9.9.9", "Connection: X-Custom\r\nX-Custom: 1\r\n");
	assert!(!got.contains("X-Custom"), "{got}");
}

#[test]
fn connection_close_and_keep_alive_are_hop_headers_and_do_not_reach_the_upstream() {
	let got = sent(
		"",
		"10.9.9.9",
		"Connection: keep-alive\r\nKeep-Alive: 5\r\n",
	);
	assert!(!got.contains("Keep-Alive"), "{got}");
	assert!(got.contains("Connection: close\r\n"), "{got}");
}

#[test]
fn the_method_reaches_the_upstream_as_the_client_sent_it() {
	let policy = policy("");
	let request = parsed("get / HTTP/1.1\r\nHost: www.example.com\r\n\r\n");
	let verdict = judge(&policy, &request).unwrap();
	let out = head(&policy, &verdict, &request, "1.1.1.1".parse().unwrap());
	let out = String::from_utf8(out.unwrap()).unwrap();
	assert!(out.starts_with("get / HTTP/1.1\r\n"), "{out}");
}

#[test]
fn a_trusted_peer_with_a_scheme_list_gives_the_first_element() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-Proto: https, http\r\n",
	);
	assert_eq!(got.matches("X-Forwarded-Proto").count(), 1, "{got}");
	assert!(got.contains("X-Forwarded-Proto: https\r\n"), "{got}");
}

#[test]
fn a_trusted_peer_scheme_is_lower_cased_before_it_is_sent() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\n",
		"10.0.0.1",
		"X-Forwarded-Proto: HTTPS\r\n",
	);
	assert!(got.contains("X-Forwarded-Proto: https\r\n"), "{got}");
}

#[test]
fn a_trusted_peer_with_no_scheme_gets_the_policys_value_once() {
	let got = sent(
		"trusted-proxy 10.0.0.0/8\nforwarded-proto http\n",
		"10.0.0.1",
		"",
	);
	assert_eq!(got.matches("X-Forwarded-Proto").count(), 1, "{got}");
	assert!(got.contains("X-Forwarded-Proto: http\r\n"), "{got}");
}

/// The refusal the head for `GET /` with `headers` gives from a trusted peer, or none when it is written.
fn refused(extra: &str, headers: &str) -> Option<Refusal> {
	let policy = policy(extra);
	let request = parsed(&format!(
		"GET / HTTP/1.1\r\nHost: WWW.example.com:443\r\n{headers}\r\n"
	));
	let verdict = judge(&policy, &request).unwrap();
	head(&policy, &verdict, &request, "10.0.0.1".parse().unwrap()).err()
}

#[test]
fn a_trusted_peer_with_two_forwarded_proto_lines_is_refused() {
	let got = refused(
		"trusted-proxy 10.0.0.0/8\n",
		"X-Forwarded-Proto: http\r\nX-Forwarded-Proto: https\r\n",
	);
	assert_eq!(got, Some(Refusal::new("core.malformed", 400)));
}

#[test]
fn a_trusted_peer_scheme_that_is_not_http_or_https_is_refused() {
	let got = refused("trusted-proxy 10.0.0.0/8\n", "X-Forwarded-Proto: ftp\r\n");
	assert_eq!(got, Some(Refusal::new("core.malformed", 400)));
}

/// The identity a client sends under a name the filter does not write is relayed to the upstream under the default
/// policy, and gone once a `strip` rule names it. That is the scope: the operator strips the vendor headers its upstream
/// reads (see the module documentation of `upstream.rs`).
#[test]
fn a_client_ip_from_an_untrusted_client_is_relayed_unless_a_strip_rule_removes_it() {
	let headers = "Client-IP: 9.9.9.9\r\n";
	let relayed = sent("", "1.1.1.1", headers);
	assert!(relayed.contains("Client-IP: 9.9.9.9\r\n"), "{relayed}");
	let stripped = sent("strip vendor client-ip\n", "1.1.1.1", headers);
	assert!(!stripped.contains("Client-IP"), "{stripped}");
}

/// The `strip` line the default rule pack carries for the vendor identity headers. It is written in the grammar of the
/// policy, and the policy accepts it: the headers are not the ones the program needs to frame the request.
#[test]
fn the_default_pack_strip_line_for_vendor_identity_headers_is_accepted() {
	let line = crate::packs::find("baseline", "1.0.0")
		.expect("the baseline is shipped")
		.rules
		.lines()
		.find(|line| line.starts_with("strip "))
		.map(|line| format!("{line}\n"))
		.expect("the baseline carries a strip line");
	let headers = "Client-IP: 9.9.9.9\r\nX-Original-Forwarded-For: 8.8.8.8\r\n";
	let got = sent(&line, "1.1.1.1", headers).to_ascii_lowercase();
	assert!(
		!got.contains("client-ip") && !got.contains("x-original-forwarded-for"),
		"{got}"
	);
}

#[test]
fn a_listed_token_is_dropped_whatever_its_case() {
	let got = sent(
		"",
		"1.1.1.1",
		"Connection: Keep-Alive, X-Drop\r\nx-drop: 1\r\nX-KEEP: 1\r\n",
	);
	assert!(!got.to_ascii_lowercase().contains("x-drop"), "{got}");
	assert!(got.contains("\r\nX-KEEP: 1\r\n"), "{got}");
}

/// Building the head costs time linear in the fields plus the tokens: each field is checked once against the listed
/// names. A quadratic check would make 1,000 fields against 4,000 tokens cost about four million comparisons per build,
/// and 20 builds about eighty million. The 3 s bound for the 20 builds sits two orders of magnitude above the linear
/// cost and below the quadratic one. The head is larger than the 16 KiB the policy allows, so the test raises the limits
/// of the parser it uses, not of the policy.
#[test]
fn building_the_head_is_linear_in_the_listed_tokens() {
	let mut tokens: Vec<String> = (0..4000).map(|i| format!("a{i}")).collect();
	tokens.push("x-drop".to_string());
	let mut raw = format!(
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nConnection: {}\r\n",
		tokens.join(", ")
	);
	for i in 0..1000 {
		raw.push_str(&format!("x-n-{i}: 1\r\n"));
	}
	raw.push_str("X-Drop: 1\r\nA0: 1\r\n\r\n");
	let request = crate::request::head::parse(raw.as_bytes(), Some(1 << 20), Some(4096))
		.unwrap()
		.unwrap();
	let policy = policy("");
	let verdict = judge(&policy, &request).unwrap();
	let peer: IpAddr = "10.9.9.9".parse().unwrap();
	let started = std::time::Instant::now();
	let mut last = Vec::new();
	for _ in 0..20 {
		last = head(&policy, &verdict, &request, peer).unwrap();
	}
	let elapsed = started.elapsed();
	let got = String::from_utf8(last).unwrap();
	for i in 0..1000 {
		assert!(got.contains(&format!("\r\nx-n-{i}: 1\r\n")), "x-n-{i}");
	}
	let lower = got.to_ascii_lowercase();
	assert!(
		!lower.contains("\r\nx-drop:") && !lower.contains("\r\na0:"),
		"{got}"
	);
	assert!(
		elapsed < std::time::Duration::from_secs(3),
		"20 builds took {elapsed:?}"
	);
}
