use super::*;

/// The request that a whole valid head parses to; panics when it is refused or not whole.
fn whole(text: &str) -> Request {
	parse(text.as_bytes()).expect("accepted").expect("whole")
}

/// The reason a head is refused; panics when it is accepted or not whole.
fn refused(text: &str) -> HeadError {
	parse(text.as_bytes()).expect_err("refused")
}

/// A host name, as the normaliser returns one.
fn name(text: &str) -> Host {
	Host::Name(text.to_string())
}

/// The request line of an upstream head: its first line.
fn first_line(upstream: &[u8]) -> String {
	let end = upstream
		.windows(2)
		.position(|window| window == b"\r\n")
		.expect("a line end");
	String::from_utf8(upstream[..end].to_vec()).expect("text")
}

/// The lines of an upstream head, without their line ends.
fn lines(upstream: &[u8]) -> Vec<String> {
	String::from_utf8(upstream.to_vec())
		.expect("text")
		.split("\r\n")
		.map(str::to_string)
		.collect()
}

/// A CONNECT to a name with a port reads the host, the port and the whole head.
#[test]
fn connect_reads_host_and_port() {
	let text = "CONNECT api.example.org:443 HTTP/1.1\r\nHost: api.example.org:443\r\n\r\n";
	let req = whole(text);
	assert_eq!(req.kind, Kind::Connect);
	assert_eq!(req.host, name("api.example.org"));
	assert_eq!(req.port, 443);
	assert_eq!(req.consumed, text.len());
	assert!(req.upstream.is_empty());
}

/// Bytes after the head are left for the tunnel and not counted in the head.
#[test]
fn bytes_after_the_head_are_not_consumed() {
	let head = "CONNECT api.example.org:443 HTTP/1.1\r\nHost: api.example.org:443\r\n\r\n";
	let text = format!("{head}\x16\x03\x01");
	let req = whole(&text);
	assert_eq!(req.consumed, head.len());
}

/// A head that is not whole yet asks for more bytes, and so does an empty buffer.
#[test]
fn a_partial_head_asks_for_more() {
	assert_eq!(
		parse(b"CONNECT api.example.org:443 HTTP/1.1\r\nHost: a"),
		Ok(None)
	);
	assert_eq!(parse(b""), Ok(None));
}

/// The head may take up to 8192 bytes, the blank line included, and no more.
#[test]
fn the_head_size_is_bounded() {
	let no_end = vec![b'a'; MAX_HEAD];
	assert_eq!(parse(&no_end), Err(HeadError::TooLarge));
	let short = vec![b'a'; MAX_HEAD - 1];
	assert_eq!(parse(&short), Ok(None));

	let head_start = "GET http://example.org/ HTTP/1.1\r\nX-Pad: ";
	let tail = "\r\n\r\n";
	let pad = "a".repeat(MAX_HEAD - head_start.len() - tail.len());
	let exact = format!("{head_start}{pad}{tail}");
	assert_eq!(exact.len(), MAX_HEAD);
	assert_eq!(whole(&exact).consumed, MAX_HEAD);

	let longer = format!("{head_start}{pad}a{tail}");
	assert_eq!(longer.len(), MAX_HEAD + 1);
	assert_eq!(refused(&longer), HeadError::TooLarge);
}

/// The host of a CONNECT is normalised: case, and a trailing dot.
#[test]
fn connect_host_is_normalised() {
	let req = whole("CONNECT API.Example.ORG.:443 HTTP/1.1\r\n\r\n");
	assert_eq!(req.host, name("api.example.org"));
}

/// A CONNECT to an IPv4 address or a bracketed IPv6 address reads an address.
#[test]
fn connect_to_addresses() {
	let v4 = whole("CONNECT 203.0.113.7:443 HTTP/1.1\r\n\r\n");
	assert_eq!(
		v4.host,
		Host::Address("203.0.113.7".parse().expect("address"))
	);
	assert_eq!(v4.port, 443);

	let v6 = whole("CONNECT [2001:db8::1]:443 HTTP/1.1\r\n\r\n");
	assert_eq!(
		v6.host,
		Host::Address("2001:db8::1".parse().expect("address"))
	);
	assert_eq!(v6.port, 443);
}

/// Each CONNECT target that names no usable host and port is refused as a target.
#[test]
fn connect_targets_that_do_not_name_a_host_and_port_are_refused() {
	for target in [
		"api.example.org",
		"api.example.org:",
		"api.example.org:0",
		"api.example.org:65536",
		"api.example.org:+443",
		"api.example.org:443:443",
		"user@api.example.org:443",
		"[2001:db8::1]",
		"[2001:db8::1]443",
		"2001:db8::1:443",
		"2130706433:80",
		"127.1:80",
		"http://api.example.org:443/",
	] {
		let text = format!("CONNECT {target} HTTP/1.1\r\n\r\n");
		assert_eq!(refused(&text), HeadError::Target, "{target}");
	}
}

/// The Host header of a CONNECT is never read for the destination.
#[test]
fn connect_ignores_the_host_header() {
	let req = whole("CONNECT api.example.org:443 HTTP/1.1\r\nHost: evil.example.net\r\n\r\n");
	assert_eq!(req.host, name("api.example.org"));
}

/// An absolute-form request reads its host, port 80, and the upstream head with the path and Connection: close.
#[test]
fn absolute_form_builds_the_upstream_head() {
	let text =
		"GET http://example.org/a/b?c=d HTTP/1.1\r\nHost: example.org\r\nAccept: */*\r\n\r\n";
	let req = whole(text);
	assert_eq!(req.kind, Kind::Http);
	assert_eq!(req.host, name("example.org"));
	assert_eq!(req.port, 80);
	assert_eq!(
		req.upstream,
		b"GET /a/b?c=d HTTP/1.1\r\nHost: example.org\r\nAccept: */*\r\nConnection: close\r\n\r\n"
			.to_vec()
	);
}

/// The port of the target goes into the Host line when it is not 80, and IPv6 keeps its brackets.
#[test]
fn port_and_ipv6_go_into_the_host_line() {
	let with_port = whole("GET http://example.org:8080/ HTTP/1.1\r\n\r\n");
	assert_eq!(with_port.port, 8080);
	assert!(with_port
		.upstream
		.starts_with(b"GET / HTTP/1.1\r\nHost: example.org:8080\r\n"));

	let v6_port = whole("GET http://[2001:db8::1]:8080/x HTTP/1.1\r\n\r\n");
	assert_eq!(lines(&v6_port.upstream)[1], "Host: [2001:db8::1]:8080");

	let v6 = whole("GET http://[2001:db8::1]/x HTTP/1.1\r\n\r\n");
	assert_eq!(lines(&v6.upstream)[1], "Host: [2001:db8::1]");
	assert_eq!(v6.port, 80);
}

/// An empty path becomes `/`, and a query with no path becomes `/?query`.
#[test]
fn empty_paths_become_slash() {
	assert_eq!(
		first_line(&whole("GET http://example.org HTTP/1.1\r\n\r\n").upstream),
		"GET / HTTP/1.1"
	);
	assert_eq!(
		first_line(&whole("GET http://example.org?x=1 HTTP/1.1\r\n\r\n").upstream),
		"GET /?x=1 HTTP/1.1"
	);
}

/// The scheme is read without regard to case, and the host is normalised.
#[test]
fn scheme_case_and_host_normalisation() {
	let req = whole("GET HTTP://EXAMPLE.org./ HTTP/1.1\r\n\r\n");
	assert_eq!(req.host, name("example.org"));
	assert_eq!(lines(&req.upstream)[1], "Host: example.org");
}

/// The client's Host header in any case is replaced by one Host line from the target.
#[test]
fn the_client_host_header_is_replaced() {
	let req = whole(
		"GET http://example.org/ HTTP/1.1\r\nHost: evil.example.net\r\nhost: other.example.net\r\n\r\n",
	);
	let host_lines: Vec<String> = lines(&req.upstream)
		.into_iter()
		.filter(|line| line.to_ascii_lowercase().starts_with("host:"))
		.collect();
	assert_eq!(host_lines, vec!["Host: example.org".to_string()]);
}

/// Hop-by-hop and proxy headers, and every header a Connection header names, are dropped; others are kept.
#[test]
fn hop_by_hop_headers_are_dropped() {
	let req = whole(
		"GET http://example.org/ HTTP/1.1\r\n\
		Proxy-Authorization: Basic eDp5\r\n\
		Proxy-Connection: keep-alive\r\n\
		Connection: keep-alive, X-Secret\r\n\
		Keep-Alive: timeout=5\r\n\
		Upgrade: websocket\r\n\
		X-Secret: 1\r\n\
		X-Kept: 2\r\n\
		Content-Length: 3\r\n\r\n",
	);
	let text = String::from_utf8(req.upstream.clone()).expect("text");
	let lower = text.to_ascii_lowercase();
	assert!(lines(&req.upstream).contains(&"X-Kept: 2".to_string()));
	assert!(lines(&req.upstream).contains(&"Content-Length: 3".to_string()));
	for dropped in ["proxy-", "keep-alive", "upgrade", "x-secret"] {
		assert!(!lower.contains(dropped), "{dropped} in {text}");
	}
	assert!(req.upstream.ends_with(b"Connection: close\r\n\r\n"));
}

/// An HTTP/1.0 request keeps its version on the request line.
#[test]
fn http_1_0_is_kept() {
	let req = whole("GET http://example.org/ HTTP/1.0\r\n\r\n");
	assert_eq!(first_line(&req.upstream), "GET / HTTP/1.0");
}

/// Another method in absolute form keeps its method and its body is not part of the head.
#[test]
fn other_methods_keep_the_method_and_leave_the_body() {
	let text = "POST http://example.org/submit HTTP/1.1\r\nContent-Length: 2\r\n\r\nok";
	let req = whole(text);
	assert_eq!(first_line(&req.upstream), "POST /submit HTTP/1.1");
	assert_eq!(req.consumed, text.len() - 2);
}

/// A target that is a path or a star is not a proxy request.
#[test]
fn origin_form_is_not_a_proxy_request() {
	assert_eq!(
		refused("GET / HTTP/1.1\r\nHost: example.org\r\n\r\n"),
		HeadError::NotProxy
	);
	assert_eq!(refused("OPTIONS * HTTP/1.1\r\n\r\n"), HeadError::NotProxy);
}

/// A target with another scheme, or with no scheme, is refused as a scheme.
#[test]
fn other_schemes_are_refused() {
	assert_eq!(
		refused("GET https://example.org/ HTTP/1.1\r\n\r\n"),
		HeadError::Scheme
	);
	assert_eq!(
		refused("GET ftp://example.org/ HTTP/1.1\r\n\r\n"),
		HeadError::Scheme
	);
	assert_eq!(
		refused("GET example.org/ HTTP/1.1\r\n\r\n"),
		HeadError::Scheme
	);
}

/// Absolute targets with userinfo, an empty or bad port, a fragment, or an address in an old notation are refused as a target.
#[test]
fn bad_absolute_targets_are_refused() {
	for target in [
		"http://user:pw@example.org/",
		"http:///path",
		"http://example.org:0/",
		"http://example.org:99999/",
		"http://example.org:80:80/",
		"http://example.org/a#frag",
		"http://2130706433/",
		"http://0x7f.1/",
	] {
		let text = format!("GET {target} HTTP/1.1\r\n\r\n");
		assert_eq!(refused(&text), HeadError::Target, "{target}");
	}
}

/// A target with a space in it is refused by the parser before the target is read; this is refused as malformed.
#[test]
fn a_space_inside_the_target_is_malformed() {
	assert_eq!(
		refused("GET http://exa mple.org/ HTTP/1.1\r\n\r\n"),
		HeadError::Malformed
	);
}

/// A bare LF after the request line, a bare CR in a value, a NUL byte, and an empty first line are malformed.
#[test]
fn bad_line_ends_are_malformed() {
	assert_eq!(
		refused("GET http://example.org/ HTTP/1.1\nHost: x\r\n\r\n"),
		HeadError::Malformed
	);
	assert_eq!(
		refused("GET http://example.org/ HTTP/1.1\r\nX: a\rb\r\n\r\n"),
		HeadError::Malformed
	);
	assert_eq!(
		refused("GET http://example.org/ HTTP/1.1\r\nX: a\0b\r\n\r\n"),
		HeadError::Malformed
	);
	assert_eq!(
		refused("\r\nGET http://example.org/ HTTP/1.1\r\n\r\n"),
		HeadError::Malformed
	);
}

/// An obsolete folded header line is refused; the parser reports it as malformed.
#[test]
fn obsolete_folding_is_refused() {
	let text = "GET http://example.org/ HTTP/1.1\r\nX-A: 1\r\n folded\r\n\r\n";
	assert!(parse(text.as_bytes()).is_err());
	assert_eq!(refused(text), HeadError::Malformed);
}

/// Heads with no version, a double space, an unknown version, a header without a colon, or too many headers are malformed.
#[test]
fn malformed_heads_are_refused() {
	assert_eq!(
		refused("GET http://example.org/\r\n\r\n"),
		HeadError::Malformed
	);
	assert_eq!(
		refused("GET  http://example.org/ HTTP/1.1\r\n\r\n"),
		HeadError::Malformed
	);
	assert_eq!(
		refused("GET http://example.org/ HTTP/2.0\r\n\r\n"),
		HeadError::Malformed
	);
	assert_eq!(
		refused("GET http://example.org/ HTTP/1.1\r\nNoColon\r\n\r\n"),
		HeadError::Malformed
	);
	let many: String = (0..65).map(|n| format!("X-N: {n}\r\n")).collect();
	let text = format!("GET http://example.org/ HTTP/1.1\r\n{many}\r\n");
	assert_eq!(refused(&text), HeadError::Malformed);
}

/// A lower-case `connect` is not CONNECT, and its target is not in absolute form, so it is refused as a scheme.
#[test]
fn lower_case_connect_is_not_connect() {
	assert_eq!(
		refused("connect api.example.org:443 HTTP/1.1\r\n\r\n"),
		HeadError::Scheme
	);
}

/// Each refusal reason has its own word for the log.
#[test]
fn every_reason_has_its_word() {
	assert_eq!(HeadError::TooLarge.as_str(), "too_large");
	assert_eq!(HeadError::Malformed.as_str(), "malformed");
	assert_eq!(HeadError::NotProxy.as_str(), "not_proxy");
	assert_eq!(HeadError::Scheme.as_str(), "scheme");
	assert_eq!(HeadError::Target.as_str(), "target");
}

/// No prefix of a valid head panics, and every prefix shorter than the whole head asks for more.
#[test]
fn every_prefix_is_safe() {
	for text in [
		"GET http://example.org/a/b?c=d HTTP/1.1\r\nHost: example.org\r\nAccept: */*\r\n\r\n",
		"CONNECT api.example.org:443 HTTP/1.1\r\nHost: api.example.org:443\r\n\r\n",
	] {
		let bytes = text.as_bytes();
		for n in 0..bytes.len() {
			assert_eq!(parse(&bytes[..n]), Ok(None), "prefix {n} of {text}");
		}
		assert!(parse(bytes).is_ok());
	}
}
