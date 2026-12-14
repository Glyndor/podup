use super::*;

/// The request that a whole valid head parses to; panics when it is refused or not whole.
fn whole(text: &str) -> Request {
	parse(text.as_bytes()).expect("accepted").expect("whole")
}

/// The reason a head is refused; panics when it is accepted or not whole.
fn refused(text: &str) -> HeadError {
	parse(text.as_bytes()).expect_err("refused")
}

/// True when the part occurs somewhere in the upstream head.
fn holds(upstream: &[u8], part: &[u8]) -> bool {
	upstream.windows(part.len()).any(|window| window == part)
}

/// A length that is not one or more plain digits is refused, whatever the value.
#[test]
fn length_that_is_not_a_plain_number_is_refused() {
	let values = [
		"abc",
		"+3",
		"-3",
		"3, 3",
		"3, 4",
		"3 3",
		"18446744073709551616",
		"99999999999999999999",
		"",
	];
	for value in values {
		let text = format!("POST http://example.org/ HTTP/1.1\r\nContent-Length: {value}\r\n\r\n");
		assert_eq!(refused(&text), HeadError::Malformed, "{value:?}");
	}
}

/// A plain length passes, and its header line reaches the destination unchanged.
#[test]
fn plain_length_passes_unchanged() {
	for value in ["0", "003", "18446744073709551615"] {
		let text = format!("POST http://example.org/ HTTP/1.1\r\nContent-Length: {value}\r\n\r\n");
		let req = whole(&text);
		let line = format!("Content-Length: {value}\r\n");
		assert!(holds(&req.upstream, line.as_bytes()), "{value}");
	}
}

/// A transfer coding other than chunked, and a repeated Transfer-Encoding header, are refused.
#[test]
fn transfer_encoding_other_than_chunked_is_refused() {
	for value in ["gzip", "identity", "gzip, chunked", "chunked, chunked"] {
		let text =
			format!("POST http://example.org/ HTTP/1.1\r\nTransfer-Encoding: {value}\r\n\r\n");
		assert_eq!(refused(&text), HeadError::Malformed, "{value}");
	}
	let repeated = "POST http://example.org/ HTTP/1.1\r\nTransfer-Encoding: chunked\r\nTransfer-Encoding: chunked\r\n\r\n";
	assert_eq!(refused(repeated), HeadError::Malformed);
}

/// Chunked passes in any case, and its header line reaches the destination unchanged.
#[test]
fn chunked_passes_in_any_case() {
	let req = whole("POST http://example.org/ HTTP/1.1\r\nTransfer-Encoding: Chunked\r\n\r\n");
	assert!(holds(&req.upstream, b"Transfer-Encoding: Chunked\r\n"));
}

/// An HTTP/1.0 request has no chunked body, but it may state a plain length.
#[test]
fn http_1_0_has_no_chunked_body() {
	assert_eq!(
		refused("POST http://example.org/ HTTP/1.0\r\nTransfer-Encoding: chunked\r\n\r\n"),
		HeadError::Malformed
	);
	let req = whole("POST http://example.org/ HTTP/1.0\r\nContent-Length: 3\r\n\r\n");
	assert!(holds(&req.upstream, b"Content-Length: 3\r\n"));
}

/// A Connection token that names a body length header is refused, present or not.
#[test]
fn connection_cannot_name_a_body_length_header() {
	let named = "POST http://example.org/ HTTP/1.1\r\nContent-Length: 3\r\nConnection: content-length\r\n\r\n";
	assert_eq!(refused(named), HeadError::Malformed);
	let chunked = "POST http://example.org/ HTTP/1.1\r\nTransfer-Encoding: chunked\r\nConnection: Transfer-Encoding\r\n\r\n";
	assert_eq!(refused(chunked), HeadError::Malformed);
	let absent = "POST http://example.org/ HTTP/1.1\r\nConnection: close, Content-Length\r\n\r\n";
	assert_eq!(refused(absent), HeadError::Malformed);
}

/// A CONNECT is not judged by the body length rules, so a bad length and a Connection token naming it pass.
#[test]
fn connect_is_not_judged_by_body_length_rules() {
	let req = whole("CONNECT api.example.org:443 HTTP/1.1\r\nContent-Length: abc\r\nConnection: content-length\r\n\r\n");
	assert_eq!(req.kind, Kind::Connect);
}

/// TE and Trailer never reach the destination, whatever their case, and the other headers are kept.
#[test]
fn te_and_trailer_do_not_reach_the_destination() {
	let req = whole(
		"GET http://example.org/ HTTP/1.1\r\nTE: trailers\r\nTrailer: X-Sum\r\nte: gzip\r\nX-Kept: 1\r\n\r\n",
	);
	assert_eq!(
		req.upstream,
		b"GET / HTTP/1.1\r\nHost: example.org\r\nX-Kept: 1\r\nConnection: close\r\n\r\n".to_vec()
	);
}

/// The search for the end of the head stops at the limit: a head with no end inside it is too large, and a shorter one asks for more bytes.
#[test]
fn end_of_head_search_stops_at_the_limit() {
	let mut at_limit = vec![b'a'; MAX_HEAD];
	at_limit.extend_from_slice(b"\r\n\r\n");
	assert_eq!(parse(&at_limit), Err(HeadError::TooLarge));

	let long = vec![b'a'; 1_048_576];
	assert_eq!(parse(&long), Err(HeadError::TooLarge));

	let short = vec![b'a'; MAX_HEAD - 1];
	assert_eq!(parse(&short), Ok(None));
}

/// A port that is no port is refused as a target, in CONNECT and in absolute form.
#[test]
fn ports_that_are_no_port_are_refused() {
	for target in [
		"example.org:0",
		"api.example.org:123456",
		"api.example.org:443/x",
	] {
		let text = format!("CONNECT {target} HTTP/1.1\r\n\r\n");
		assert_eq!(refused(&text), HeadError::Target, "{target}");
	}
	for target in ["http://example.org:0/", "http://example.org:/"] {
		let text = format!("GET {target} HTTP/1.1\r\n\r\n");
		assert_eq!(refused(&text), HeadError::Target, "{target}");
	}
}

/// A backslash in the authority is refused.
#[test]
fn backslash_in_the_authority_is_refused() {
	assert!(parse(b"GET http://example.org\\.evil.example/ HTTP/1.1\r\n\r\n").is_err());
}

/// An encoded line end in the path stays encoded, so it cannot start a new line in the upstream head.
#[test]
fn encoded_line_end_in_the_path_stays_encoded() {
	let req = whole("GET http://example.org/a%0d%0aX-Evil:%201 HTTP/1.1\r\n\r\n");
	assert!(req
		.upstream
		.starts_with(b"GET /a%0d%0aX-Evil:%201 HTTP/1.1\r\nHost: example.org\r\n"));
	let text = String::from_utf8_lossy(&req.upstream);
	assert_eq!(text.matches("\r\n").count(), 4);
}

/// OBSERVE: a CONNECT over HTTP/1.0 is accepted and tunnels to the port it names.
#[test]
fn connect_over_http_1_0_is_accepted() {
	let req = whole("CONNECT api.example.org:443 HTTP/1.0\r\n\r\n");
	assert_eq!(req.kind, Kind::Connect);
	assert_eq!(req.port, 443);
}

/// OBSERVE: an explicit default port 80 is left out of the Host line.
#[test]
fn default_port_is_left_out_of_host() {
	let req = whole("GET http://example.org:80/ HTTP/1.1\r\n\r\n");
	assert_eq!(req.port, 80);
	assert!(req
		.upstream
		.starts_with(b"GET / HTTP/1.1\r\nHost: example.org\r\n"));
}

/// OBSERVE: a query with no path reads the port and keeps the query after a slash.
#[test]
fn query_without_path_keeps_the_query() {
	let req = whole("GET http://example.org:8080?x=1 HTTP/1.1\r\n\r\n");
	assert_eq!(req.port, 8080);
	assert!(req
		.upstream
		.starts_with(b"GET /?x=1 HTTP/1.1\r\nHost: example.org:8080\r\n"));
}

/// OBSERVE: a mapped IPv6 address in brackets is sent as its IPv4 address in the Host line.
#[test]
fn mapped_address_in_brackets() {
	let req = whole("GET http://[::ffff:203.0.113.7]:8080/x HTTP/1.1\r\n\r\n");
	assert!(req
		.upstream
		.starts_with(b"GET /x HTTP/1.1\r\nHost: 203.0.113.7:8080\r\n"));
}

/// A CONNECT target with no host before its port is refused as a target.
#[test]
fn target_without_host_is_refused() {
	assert_eq!(refused("CONNECT :443 HTTP/1.1\r\n\r\n"), HeadError::Target);
	assert_eq!(
		refused("CONNECT example.org]:443 HTTP/1.1\r\n\r\n"),
		HeadError::Target
	);
}

/// A CONNECT name with a non-ASCII letter is refused.
#[test]
fn non_ascii_name_in_connect_is_refused() {
	assert!(parse("CONNECT éxample.org:443 HTTP/1.1\r\n\r\n".as_bytes()).is_err());
}

/// Only headers whose whole name is a dropped name are removed, and similar names are kept.
#[test]
fn only_whole_header_names_are_dropped() {
	let req = whole(
		"GET http://example.org/ HTTP/1.1\r\nProxying: 1\r\nHostel: x\r\nTeapot: y\r\nTrailers-Info: z\r\n\r\n",
	);
	assert_eq!(
		req.upstream,
		b"GET / HTTP/1.1\r\nHost: example.org\r\nProxying: 1\r\nHostel: x\r\nTeapot: y\r\nTrailers-Info: z\r\nConnection: close\r\n\r\n".to_vec()
	);
}

/// A Transfer-Encoding header with an empty value is refused.
#[test]
fn empty_transfer_encoding_is_refused() {
	assert_eq!(
		refused("POST http://example.org/ HTTP/1.1\r\nTransfer-Encoding:\r\n\r\n"),
		HeadError::Malformed
	);
}

/// A Connection token that names another header leaves the body length header in place.
#[test]
fn connection_token_naming_another_header_keeps_body_length() {
	let expected =
		b"POST / HTTP/1.1\r\nHost: example.org\r\nContent-Length: 3\r\nConnection: close\r\n\r\n"
			.to_vec();
	let req = whole(
		"POST http://example.org/ HTTP/1.1\r\nContent-Length: 3\r\nConnection: keep-alive\r\n\r\n",
	);
	assert_eq!(req.upstream, expected);
	let req =
		whole("POST http://example.org/ HTTP/1.1\r\nContent-Length: 3\r\nConnection: Host\r\n\r\n");
	assert_eq!(req.upstream, expected);
}

/// OBSERVE: whitespace after a body length value is not part of the value and is not sent with it.
#[test]
fn space_after_body_length_value_is_not_part_of_it() {
	let req = whole("POST http://example.org/ HTTP/1.1\r\nContent-Length: 3 \r\n\r\n");
	assert!(holds(&req.upstream, b"Content-Length: 3\r\n"));
	let req = whole("POST http://example.org/ HTTP/1.1\r\nTransfer-Encoding: chunked \r\n\r\n");
	assert!(holds(&req.upstream, b"Transfer-Encoding: chunked\r\n"));
}

/// OBSERVE: an empty query after the host is sent as a path that starts with a slash.
#[test]
fn empty_query_keeps_the_slash() {
	let req = whole("GET http://example.org? HTTP/1.1\r\n\r\n");
	assert!(req.upstream.starts_with(b"GET /? HTTP/1.1\r\n"));
}

/// OBSERVE: a DEL byte inside a header value is refused as malformed.
#[test]
fn del_byte_in_header_value_is_refused() {
	assert_eq!(
		parse(b"GET http://example.org/ HTTP/1.1\r\nX: a\x7fb\r\n\r\n"),
		Err(HeadError::Malformed)
	);
}

/// A body length value that is not UTF-8 is refused, for Content-Length and Transfer-Encoding alike.
#[test]
fn body_length_value_that_is_not_utf8_is_refused() {
	assert_eq!(
		parse(b"POST http://example.org/ HTTP/1.1\r\nContent-Length: \xff\r\n\r\n"),
		Err(HeadError::Malformed)
	);
	assert_eq!(
		parse(b"POST http://example.org/ HTTP/1.1\r\nTransfer-Encoding: \xff\r\n\r\n"),
		Err(HeadError::Malformed)
	);
}

/// A Host header with a space before its colon is refused.
#[test]
fn host_header_with_space_before_colon_is_refused() {
	assert_eq!(
		parse(b"GET http://example.org/ HTTP/1.1\r\nHost : evil.example\r\n\r\n"),
		Err(HeadError::Malformed)
	);
}

/// Only an address may sit in brackets, and a zone identifier is refused.
#[test]
fn brackets_hold_only_an_address_without_zone() {
	assert_eq!(
		refused("GET http://[example.org]:8080/x HTTP/1.1\r\n\r\n"),
		HeadError::Target
	);
	assert_eq!(
		refused("CONNECT [fe80::1%25eth0]:443 HTTP/1.1\r\n\r\n"),
		HeadError::Target
	);
}

/// A header named by a Connection header that comes after it is still dropped.
#[test]
fn header_named_by_a_later_connection_header_is_dropped() {
	let expected = b"GET / HTTP/1.1\r\nHost: example.org\r\nConnection: close\r\n\r\n".to_vec();
	let req =
		whole("GET http://example.org/ HTTP/1.1\r\nX-Secret: 1\r\nConnection: x-secret\r\n\r\n");
	assert_eq!(req.upstream, expected);
	let req = whole("GET http://example.org/ HTTP/1.1\r\nConnection:\r\n\r\n");
	assert_eq!(req.upstream, expected);
}

/// The body of a chunked request is left to the caller, so consumed stops before it.
#[test]
fn chunked_body_is_left_after_the_head() {
	let text = "POST http://example.org/ HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n";
	let req = whole(text);
	assert_eq!(req.consumed, text.len() - 5);
}

/// OBSERVE: a target shorter than the scheme is refused as a scheme error, and a trailing dot in a name is kept.
#[test]
fn short_target_is_a_scheme_error_and_trailing_dot_is_kept() {
	assert_eq!(parse(b"GET a HTTP/1.1\r\n\r\n"), Err(HeadError::Scheme));
	let req = whole("GET http://example.org.:8080/x HTTP/1.1\r\n\r\n");
	assert_eq!(req.port, 8080);
	assert!(req
		.upstream
		.starts_with(b"GET /x HTTP/1.1\r\nHost: example.org:8080\r\n"));
}
