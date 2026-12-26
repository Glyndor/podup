use super::*;

fn run(bytes: &str) -> Result<Option<Head>, Refusal> {
	parse(bytes.as_bytes(), Some(16_384), Some(100))
}

fn refused(bytes: &str, rule: &str, status: u16) {
	assert_eq!(run(bytes), Err(Refusal::new(rule, status)), "{bytes:?}");
}

#[test]
fn good_heads() {
	for bytes in [
		"GET / HTTP/1.1\r\nHost: a\r\n\r\n",
		"OPTIONS * HTTP/1.1\r\nHost: a\r\n\r\n",
		"GET / HTTP/1.0\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: [::1]:8080\r\n\r\n",
	] {
		assert!(run(bytes).unwrap().is_some(), "{bytes:?}");
	}
	assert_eq!(run("GET / HTTP/1.1\r\nHost: a\r\n"), Ok(None));
}

#[test]
fn framing_that_reads_two_ways() {
	for bytes in [
		"GET / HTTP/1.1\r\nHost: a\r\n x: folded\r\n\r\n",
		"GET / HTTP/1.1\r\nHost : a\r\n\r\n",
		"GET / HTTP/1.1\nHost: a\n\n",
		"GET / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n",
		"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\n",
		"POST / HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: a\r\nConnection: content-length\r\n\r\n",
		"GET /a b HTTP/1.1\r\nHost: a\r\n\r\n",
		"GET * HTTP/1.1\r\nHost: a\r\n\r\n",
	] {
		refused(bytes, "core.malformed", 400);
	}
}

#[test]
fn hosts_versions_methods_and_expectations() {
	for bytes in [
		"GET / HTTP/1.1\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: a\r\nHost: a\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: a:99999\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: a b\r\n\r\n",
	] {
		refused(bytes, "core.host-malformed", 400);
	}
	refused("PRI * HTTP/2.0\r\n\r\n", "core.version", 505);
	refused(
		"CONNECT a:443 HTTP/1.1\r\nHost: a\r\n\r\n",
		"core.connect",
		400,
	);
	refused(
		"GET http://a/ HTTP/1.1\r\nHost: a\r\n\r\n",
		"core.target",
		400,
	);
	refused(
		"GET / HTTP/1.1\r\nHost: a\r\nExpect: 200-ok\r\n\r\n",
		"core.expect",
		417,
	);
}

#[test]
fn an_upgrade_needs_the_token_and_no_body() {
	let head = run("GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: WebSocket\r\nConnection: keep-alive, Upgrade\r\n\r\n")
		.unwrap()
		.unwrap();
	assert_eq!(head.upgrade, ["websocket"]);
	let head = run("GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\n\r\n")
		.unwrap()
		.unwrap();
	assert!(head.upgrade.is_empty());
	let with = |length: u8| {
		format!("GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\nConnection: upgrade\r\nContent-Length: {length}\r\n\r\n")
	};
	assert!(run(&with(0)).is_ok());
	refused(&with(3), "core.malformed", 400);
}

#[test]
fn upgrade_protocol_syntax_is_validated() {
	for value in [
		"web socket",
		"websocket/1/2",
		"/13",
		"websocket/",
		"a(b)",
		"websocket;x",
	] {
		let bytes = format!(
			"GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: {value}\r\nConnection: upgrade\r\n\r\n"
		);
		refused(&bytes, "core.malformed", 400);
	}
	let raw = b"GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: \xff\r\nConnection: upgrade\r\n\r\n";
	assert_eq!(
		parse(raw, Some(16_384), Some(100)),
		Err(Refusal::new("core.malformed", 400))
	);
	let head = run(
		"GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: WebSocket/13, H2C,\r\nConnection: upgrade\r\n\r\n",
	)
	.unwrap()
	.unwrap();
	assert_eq!(head.upgrade, ["websocket/13", "h2c"]);
	let head = run("GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: web socket\r\n\r\n")
		.unwrap()
		.unwrap();
	assert!(head.upgrade.is_empty());
}

#[test]
fn the_size_limits() {
	let bytes = "GET / HTTP/1.1\r\nHost: a\r\n\r\n";
	let fits = parse(bytes.as_bytes(), Some(bytes.len()), None);
	assert!(fits.unwrap().is_some());
	let over = parse(bytes.as_bytes(), Some(bytes.len() - 1), None);
	assert_eq!(over, Err(Refusal::new("limit.head", 431)));
	assert!(parse(bytes.as_bytes(), None, None).unwrap().is_some());
}

#[test]
fn header_lines_are_counted_and_off_lets_the_array_grow() {
	let lines = |n: usize| {
		format!(
			"GET / HTTP/1.1\r\nHost: a\r\n{}\r\n",
			"x: y\r\n".repeat(n - 1)
		)
	};
	assert!(run(&lines(100)).unwrap().is_some());
	refused(&lines(101), "limit.head", 431);
	let few = parse(lines(3).as_bytes(), None, Some(2));
	assert_eq!(few, Err(Refusal::new("limit.head", 431)));
	let many = parse(lines(700).as_bytes(), None, None);
	assert_eq!(many.unwrap().unwrap().fields.len(), 700);
}

#[test]
fn a_framing_header_spelt_with_an_underscore_is_refused_in_any_case() {
	for bytes in [
		"POST / HTTP/1.1\r\nHost: a\r\nContent_Length: 5\r\n\r\n",
		"POST / HTTP/1.1\r\nHost: a\r\nCONTENT_length: 5\r\n\r\n",
		"POST / HTTP/1.1\r\nHost: a\r\nContent_length: 5\r\n\r\n",
		"POST / HTTP/1.1\r\nHost: a\r\nTransfer_Encoding: chunked\r\n\r\n",
		"POST / HTTP/1.1\r\nHost: a\r\ntransfer_ENCODING: chunked\r\n\r\n",
		"POST / HTTP/1.1\r\nHost: a\r\nTRANSFER_encoding: chunked\r\n\r\n",
	] {
		refused(bytes, "core.malformed", 400);
	}
}

#[test]
fn the_other_framing_names_with_an_underscore_are_refused_when_they_canonicalise_to_one() {
	// `_` reads as `-`, so no spelling with `_` is `host`, `connection`, `upgrade` or `expect`; the names below
	// are not framing and pass, and the hyphen spellings of all six are not refused by this rule.
	for bytes in [
		"GET / HTTP/1.1\r\nHost: a\r\nHo_st: b\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: a\r\nConnection_: close\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: a\r\nUpgrade_: websocket\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: a\r\nExpect_: 100-continue\r\n\r\n",
	] {
		assert!(run(bytes).unwrap().is_some(), "{bytes:?}");
	}
}

#[test]
fn an_ordinary_underscore_header_still_passes() {
	let bytes = "GET / HTTP/1.1\r\nHost: a\r\nX_Request_Id: 7\r\n\r\n";
	assert!(run(bytes).unwrap().is_some(), "{bytes:?}");
}

#[test]
fn sixty_five_headers_pass_when_sixty_five_are_allowed() {
	let mut bytes = String::from("GET / HTTP/1.1\r\nHost: a\r\n");
	for _ in 0..64 {
		bytes.push_str("X: y\r\n");
	}
	bytes.push_str("\r\n");
	let raw = read(bytes.as_bytes(), None, Some(65)).unwrap().unwrap();
	assert_eq!(raw.fields.len(), 65);
}

#[test]
fn expect_continue_is_not_taken_from_an_http_10_request() {
	let got = run("GET / HTTP/1.0\r\nExpect: 100-continue\r\n\r\n")
		.unwrap()
		.unwrap();
	assert!(!got.expect_continue);
}

#[test]
fn two_expect_fields_that_both_ask_for_100_continue_are_accepted() {
	let bytes = "POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 1\r\nExpect: 100-continue\r\nExpect: 100-continue\r\n\r\n";
	let got = run(bytes).unwrap().unwrap();
	assert!(got.expect_continue);
}

#[test]
fn a_host_with_junk_after_a_bracketed_address_is_refused() {
	refused(
		"GET / HTTP/1.1\r\nHost: [::1]junk\r\n\r\n",
		"core.host-malformed",
		400,
	);
}

#[test]
fn a_content_length_that_does_not_parse_is_malformed_not_no_body() {
	refused(
		"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: 18446744073709551616\r\n\r\n",
		"core.malformed",
		400,
	);
	refused(
		"POST / HTTP/1.1\r\nHost: a\r\nContent-Length: +5\r\n\r\n",
		"core.malformed",
		400,
	);
}

#[test]
fn an_upgrade_request_with_a_chunked_body_is_malformed() {
	refused(
		"GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\nConnection: upgrade\r\nTransfer-Encoding: chunked\r\n\r\n",
		"core.malformed",
		400,
	);
}

#[test]
fn a_pipelined_second_head_is_left_unconsumed() {
	let first = "GET / HTTP/1.1\r\nHost: a\r\n\r\n";
	let bytes = format!("{first}GET /2 HTTP/1.1\r\nHost: a\r\n\r\n");
	let got = parse(bytes.as_bytes(), Some(16_384), Some(100))
		.unwrap()
		.unwrap();
	assert_eq!(got.consumed, first.len());
}

#[test]
fn an_expect_that_is_not_100_continue_is_refused_on_http_10_too() {
	refused(
		"GET / HTTP/1.0\r\nHost: a\r\nExpect: foo\r\n\r\n",
		"core.expect",
		417,
	);
}

#[test]
fn a_connection_that_names_a_body_length_header_is_refused() {
	refused(
		"POST / HTTP/1.1\r\nHost: a\r\nConnection: Content-Length\r\nContent-Length: 3\r\n\r\n",
		"core.malformed",
		400,
	);
	refused("POST / HTTP/1.1\r\nHost: a\r\nConnection: Transfer-Encoding\r\nTransfer-Encoding: chunked\r\n\r\n", "core.malformed", 400);
}

#[test]
fn a_connection_that_names_host_is_refused() {
	refused(
		"GET / HTTP/1.1\r\nHost: a\r\nConnection: Host\r\n\r\n",
		"core.malformed",
		400,
	);
}

#[test]
fn a_connection_that_names_a_forwarded_header_is_refused_in_any_spelling() {
	for name in [
		"X-Forwarded-For",
		"x-forwarded-proto",
		"X_Forwarded_Host",
		"X-Real-IP",
		"Forwarded",
	] {
		let bytes = format!("GET / HTTP/1.1\r\nHost: a\r\nConnection: {name}\r\n\r\n");
		refused(&bytes, "core.malformed", 400);
	}
}

#[test]
fn close_keep_alive_and_upgrade_in_connection_are_still_accepted() {
	for bytes in [
		"GET / HTTP/1.1\r\nHost: a\r\nConnection: close\r\n\r\n",
		"GET / HTTP/1.1\r\nHost: a\r\nConnection: keep-alive, X-Custom\r\n\r\n",
		"GET /ws HTTP/1.1\r\nHost: a\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n",
	] {
		assert!(run(bytes).unwrap().is_some(), "{bytes:?}");
	}
}

#[test]
fn a_connect_in_any_case_is_refused_like_connect() {
	for line in [
		"CONNECT example.com:443 HTTP/1.1",
		"connect example.com:443 HTTP/1.1",
		"Connect example.com:443 HTTP/1.1",
	] {
		refused(
			&format!("{line}\r\nHost: www.example.com\r\n\r\n"),
			"core.connect",
			400,
		);
	}
}

#[test]
fn an_options_asterisk_in_lower_case_is_accepted_like_the_upper_case_one() {
	assert!(run("options * HTTP/1.1\r\nHost: www.example.com\r\n\r\n").is_ok());
}

#[test]
fn an_incomplete_head_is_refused_once_it_fills_the_limit() {
	let head = "GET / HTTP/1.1\r\nHost: a\r\n";
	assert_eq!(
		parse(head.as_bytes(), Some(25), None),
		Err(Refusal::new("limit.head", 431))
	);
	assert_eq!(parse(head.as_bytes(), Some(26), None), Ok(None));
}

#[test]
fn a_host_with_an_unclosed_bracket_is_refused() {
	refused(
		"GET / HTTP/1.1\r\nHost: [::1\r\n\r\n",
		"core.host-malformed",
		400,
	);
}

#[test]
fn chunked_then_content_length_is_refused_as_well_as_the_reverse() {
	refused(
		"POST / HTTP/1.1\r\nHost: a\r\nTransfer-Encoding: chunked\r\nContent-Length: 1\r\n\r\n",
		"core.malformed",
		400,
	);
}

#[test]
fn an_http_10_request_never_asks_for_an_upgrade() {
	let head =
		run("GET /ws HTTP/1.0\r\nHost: a\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\r\n")
			.ok()
			.flatten()
			.expect("the head is read and accepted");
	assert!(head.upgrade.is_empty());
}
