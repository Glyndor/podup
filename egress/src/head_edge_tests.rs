use super::*;

/// The request that a whole valid head parses to; panics when it is refused or not whole.
fn whole(text: &str) -> Request {
	parse(text.as_bytes()).expect("accepted").expect("whole")
}

/// The reason a head is refused; panics when it is accepted or not whole.
fn refused(text: &str) -> HeadError {
	parse(text.as_bytes()).expect_err("refused")
}

/// The reason a head given as raw bytes is refused; panics when it is accepted.
fn refused_bytes(bytes: &[u8]) -> HeadError {
	parse(bytes).expect_err("refused")
}

/// True when the part occurs somewhere in the upstream head.
fn holds(upstream: &[u8], part: &[u8]) -> bool {
	upstream.windows(part.len()).any(|window| window == part)
}

/// True when every line end of the upstream head is CRLF, and the blank line is only at its end.
fn only_crlf_line_ends(upstream: &[u8]) -> bool {
	let ends_with_blank_line = upstream.ends_with(b"\r\n\r\n");
	let blank_line_only_at_end = upstream
		.windows(4)
		.enumerate()
		.all(|(at, window)| window != b"\r\n\r\n" || at + 4 == upstream.len());
	let pairs_ok = upstream.iter().enumerate().all(|(at, &byte)| match byte {
		b'\n' => at > 0 && upstream[at - 1] == b'\r',
		b'\r' => upstream.get(at + 1) == Some(&b'\n'),
		_ => true,
	});
	ends_with_blank_line && blank_line_only_at_end && pairs_ok
}

/// Two statements of the body length are refused, whatever the case of the names.
#[test]
fn two_body_length_statements_are_refused() {
	assert_eq!(
		refused("POST http://example.org/ HTTP/1.1\r\nContent-Length: 3\r\nTransfer-Encoding: chunked\r\n\r\n"),
		HeadError::Malformed
	);
	assert_eq!(
		refused("POST http://example.org/ HTTP/1.1\r\ncontent-length: 3\r\nTRANSFER-ENCODING: chunked\r\n\r\n"),
		HeadError::Malformed
	);
	assert_eq!(
		refused(
			"POST http://example.org/ HTTP/1.1\r\nContent-Length: 3\r\nContent-Length: 3\r\n\r\n"
		),
		HeadError::Malformed
	);
	assert_eq!(
		refused(
			"POST http://example.org/ HTTP/1.1\r\nContent-Length: 3\r\nContent-Length: 4\r\n\r\n"
		),
		HeadError::Malformed
	);
}

/// One statement of the body length passes and is kept in the upstream head.
#[test]
fn one_body_length_statement_passes() {
	let length = whole("POST http://example.org/ HTTP/1.1\r\nContent-Length: 3\r\n\r\n");
	assert!(holds(&length.upstream, b"Content-Length: 3\r\n"));
	let chunked = whole("POST http://example.org/ HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n");
	assert!(holds(&chunked.upstream, b"Transfer-Encoding: chunked\r\n"));
}

/// A CONNECT ignores its body length headers, so both together are accepted.
#[test]
fn connect_ignores_body_length_headers() {
	let req = whole("CONNECT api.example.org:443 HTTP/1.1\r\nContent-Length: 0\r\nTransfer-Encoding: chunked\r\n\r\n");
	assert_eq!(req.kind, Kind::Connect);
}

/// The port bounds 1 and 65535 are accepted, and an absolute target keeps its port in the Host line.
#[test]
fn port_bounds_are_accepted() {
	assert_eq!(
		whole("CONNECT api.example.org:65535 HTTP/1.1\r\n\r\n").port,
		65535
	);
	assert_eq!(whole("CONNECT api.example.org:1 HTTP/1.1\r\n\r\n").port, 1);
	let req = whole("GET http://example.org:65535/ HTTP/1.1\r\n\r\n");
	assert!(holds(&req.upstream, b"Host: example.org:65535\r\n"));
}

/// A head with 64 header lines is accepted and both its first and its last line are kept.
#[test]
fn sixty_four_headers_are_accepted() {
	let headers: String = (0..64).map(|n| format!("X-N: {n}\r\n")).collect();
	let req = whole(&format!(
		"GET http://example.org/ HTTP/1.1\r\n{headers}\r\n"
	));
	assert!(holds(&req.upstream, b"X-N: 0\r\n"));
	assert!(holds(&req.upstream, b"X-N: 63\r\n"));
}

/// An IPv4 address in absolute form reads its address, its port and the path.
#[test]
fn ipv4_absolute_form_is_read() {
	let req = whole("GET http://203.0.113.7:8080/x HTTP/1.1\r\n\r\n");
	assert_eq!(
		req.host,
		Host::Address("203.0.113.7".parse().expect("address"))
	);
	assert_eq!(req.port, 8080);
	assert!(req
		.upstream
		.starts_with(b"GET /x HTTP/1.1\r\nHost: 203.0.113.7:8080\r\n"));
}

/// A port with no path reads the port, and the path becomes `/`.
#[test]
fn port_without_path_is_read() {
	let req = whole("GET http://example.org:8080 HTTP/1.1\r\n\r\n");
	assert_eq!(req.port, 8080);
	assert!(req
		.upstream
		.starts_with(b"GET / HTTP/1.1\r\nHost: example.org:8080\r\n"));
}

/// Brackets that do not close, or that are followed by junk, are refused as a target.
#[test]
fn bad_brackets_are_refused_as_target() {
	for target in ["[2001:db8::1", "[2001:db8::1]:", "[2001:db8::1]junk:443"] {
		let text = format!("CONNECT {target} HTTP/1.1\r\n\r\n");
		assert_eq!(refused(&text), HeadError::Target, "{target}");
	}
	for target in ["http://[2001:db8::1]junk/", "http://:80/"] {
		let text = format!("GET {target} HTTP/1.1\r\n\r\n");
		assert_eq!(refused(&text), HeadError::Target, "{target}");
	}
}

/// Header names listed in any Connection header are dropped, whatever the case and separators.
#[test]
fn connection_tokens_drop_named_headers() {
	let plain =
		whole("GET http://example.org/ HTTP/1.1\r\nConnection: x-secret\r\nX-Secret: 1\r\n\r\n");
	assert_eq!(
		plain.upstream,
		b"GET / HTTP/1.1\r\nHost: example.org\r\nConnection: close\r\n\r\n".to_vec()
	);

	let two = whole(
		"GET http://example.org/ HTTP/1.1\r\nConnection: keep-alive\r\nConnection: x-secret\r\nX-Secret: 1\r\n\r\n",
	);
	assert_eq!(
		two.upstream,
		b"GET / HTTP/1.1\r\nHost: example.org\r\nConnection: close\r\n\r\n".to_vec()
	);

	let tab = whole("GET http://example.org/ HTTP/1.1\r\nConnection: keep-alive\t,x-secret\r\nX-Secret: 1\r\n\r\n");
	assert_eq!(
		tab.upstream,
		b"GET / HTTP/1.1\r\nHost: example.org\r\nConnection: close\r\n\r\n".to_vec()
	);

	let empty_token =
		whole("GET http://example.org/ HTTP/1.1\r\nConnection: X-Secret,\r\nX-Secret: 1\r\nX-Kept: 2\r\n\r\n");
	assert!(!holds(&empty_token.upstream, b"X-Secret"));
	assert!(holds(&empty_token.upstream, b"X-Kept: 2\r\n"));
}

/// Bytes that are not UTF-8 are refused where the text is needed, and kept where it is not.
#[test]
fn non_utf8_bytes_follow_the_text_rules() {
	assert_eq!(
		refused_bytes(b"GET http://example.org/ HTTP/1.1\r\nConnection: \xff\r\n\r\n"),
		HeadError::Malformed
	);
	assert_eq!(
		refused_bytes(b"GET http://exa\xffmple.org/ HTTP/1.1\r\n\r\n"),
		HeadError::Malformed
	);
	let req = parse(b"GET http://example.org/ HTTP/1.1\r\nX-Note: caf\xe9\r\n\r\n")
		.expect("accepted")
		.expect("whole");
	assert!(holds(&req.upstream, b"X-Note: caf\xe9\r\n"));
}

/// A target with a non-ASCII character is refused and never panics.
#[test]
fn non_ascii_targets_are_refused() {
	assert!(parse("GET http://éxample.org/ HTTP/1.1\r\n\r\n".as_bytes()).is_err());
	assert!(parse("GET http:/é/x HTTP/1.1\r\n\r\n".as_bytes()).is_err());
}

/// A head with only line feeds is not whole, and a leading line feed is refused as malformed.
#[test]
fn only_line_feeds_are_not_a_head() {
	assert_eq!(parse(b"GET http://example.org/ HTTP/1.1\n\n"), Ok(None));
	assert_eq!(
		refused_bytes(b"\n\nGET http://example.org/ HTTP/1.1\r\n\r\n"),
		HeadError::Malformed
	);
}

/// The size limit counts the head only: a head of exactly MAX_HEAD bytes parses with the body after it left unread.
#[test]
fn the_limit_is_on_the_head_not_the_buffer() {
	let head_start = "GET http://example.org/ HTTP/1.1\r\nX-Pad: ";
	let tail = "\r\n\r\n";
	let pad = "a".repeat(MAX_HEAD - head_start.len() - tail.len());
	let head = format!("{head_start}{pad}{tail}");
	assert_eq!(head.len(), MAX_HEAD);
	let mut bytes = head.into_bytes();
	bytes.extend_from_slice(b"body");
	let req = parse(&bytes).expect("accepted").expect("whole");
	assert_eq!(req.consumed, MAX_HEAD);
}

/// Every accepted upstream head has CRLF line ends only, and its blank line only at its end.
#[test]
fn client_bytes_cannot_add_a_line_to_the_upstream_head() {
	let headers: String = (0..64).map(|n| format!("X-N: {n}\r\n")).collect();
	let upstreams: Vec<Vec<u8>> = vec![
		whole("POST http://example.org/ HTTP/1.1\r\nContent-Length: 3\r\n\r\n").upstream,
		whole("POST http://example.org/ HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n").upstream,
		whole(&format!("GET http://example.org/ HTTP/1.1\r\n{headers}\r\n")).upstream,
		whole("GET http://203.0.113.7:8080/x HTTP/1.1\r\n\r\n").upstream,
		whole("GET http://example.org/ HTTP/1.1\r\nConnection: x-secret\r\nX-Secret: 1\r\n\r\n").upstream,
		whole("GET http://example.org/ HTTP/1.1\r\nConnection: keep-alive\t,x-secret\r\nX-Secret: 1\r\n\r\n")
			.upstream,
		parse(b"GET http://example.org/ HTTP/1.1\r\nX-Note: caf\xe9\r\n\r\n")
			.expect("accepted")
			.expect("whole")
			.upstream,
	];
	for upstream in &upstreams {
		assert!(
			only_crlf_line_ends(upstream),
			"{}",
			String::from_utf8_lossy(upstream)
		);
	}
}
