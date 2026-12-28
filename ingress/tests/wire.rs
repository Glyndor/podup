//! Exact request bytes against the running program: the status, whether a byte reached the upstream, and the log.

mod support;

use std::time::{Duration, Instant};

use support::{status, Filter, Upstream, OK};

/// Extra policy lines, then each request with its status and the rule that refuses it; no rule means it reaches
/// the upstream.
type Group = (&'static str, &'static [(&'static str, u16, &'static str)]);

const CASES: &[Group] = &[
	(
		"deny f.sep form=encoded-separator\ndeny f.dot form=dot-segment\ndeny f.dbl form=double-encoding\ndeny f.ctl form=encoded-control\ndeny f.trail form=trailing-dot-space\ndeny f.slash form=double-slash\ndeny f.q repeated-query\n",
		&[
			// M1
			("GET /%2flogin HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.sep"),
			// M1
			("GET /%2Flogin HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.sep"),
			// M1
			("GET /a%5Cb HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.sep"),
			// M2
			("GET /x/%2e%2E;y HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.dot"),
			("GET /%252e%252e/x HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.dbl"),
			("GET /%25%32%65 HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.dbl"),
			("GET /%25%32e HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.dbl"),
			("GET /%252%65 HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.dbl"),
			("GET /a%00b HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 400, "core.malformed"),
			// M11
			("GET /app.js.map%20 HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.trail"),
			// M11
			("GET /.git./c HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.trail"),
			("GET /a//b HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.slash"),
			("GET /x?a=1&a=2 HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.q"),
			// M12
			("GET /x?a=%zz&a=1 HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "f.q"),
			// M12
			("GET /x?a=100% HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 200, ""),
		],
	),
	(
		"",
		&[
			("GET /% HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 400, "core.malformed"),
			("GET /%4 HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 400, "core.malformed"),
			("GET /a b HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 400, "core.malformed"),
			("GET /a\\b HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 400, "core.malformed"),
			("GET /a#b HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 400, "core.malformed"),
			("GET http://x/ HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 400, "core.target"),
			("GET / HTTP/1.1\r\nHost: www.example.com\r\n x: folded\r\n\r\n", 400, "core.malformed"),
			("GET / HTTP/1.1\r\nHost : a\r\n\r\n", 400, "core.malformed"),
			("GET / HTTP/1.1\nHost: www.example.com\n\n", 400, "core.malformed"),
			("GET / HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 1\r\nTransfer-Encoding: chunked\r\n\r\n", 400, "core.malformed"),
			("POST / HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 1\r\nContent-Length: 1\r\n\r\n", 400, "core.malformed"),
			("GET / HTTP/1.1\r\nHost: www.example.com\r\nConnection: content-length\r\n\r\n", 400, "core.malformed"),
			// L2
			("GET / HTTP/1.1\r\nHost: www.example.com\r\nUpgrade: websocket\r\nConnection: upgrade\r\nContent-Length: 3\r\n\r\n", 400, "core.malformed"),
			("GET / HTTP/1.1\r\n\r\n", 400, "core.host-malformed"),
			("GET / HTTP/1.1\r\nHost: www.example.com\r\nHost: www.example.com\r\n\r\n", 400, "core.host-malformed"),
			("CONNECT a:443 HTTP/1.1\r\nHost: a\r\n\r\n", 400, "core.connect"),
			("PRI * HTTP/2.0\r\n\r\n", 505, "core.version"),
			("GET / HTTP/1.1\r\nHost: www.example.com\r\nExpect: 200-ok\r\n\r\n", 417, "core.expect"),
			("OPTIONS * HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 200, ""),
			("GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 200, ""),
			("GET / HTTP/1.1\r\nHost: evil.test\r\n\r\n", 421, "host.unlisted"),
			("GET / HTTP/1.1\r\nHost: evil.test:8080\r\n\r\n", 421, "host.unlisted"),
			// L1
			("GET / HTTP/1.0\r\n\r\n", 421, "host.unlisted"),
			("GET / HTTP/1.1\r\nHost: www.example.com\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\r\n", 403, "upgrade.refused"),
		],
	),
	(
		"",
		&[
			("GET / HTTP/1.1\r\nHost: www.example.com:99999\r\n\r\n", 400, "core.host-malformed"),
			("GET / HTTP/1.1\r\nHost: www.example.com:\r\n\r\n", 400, "core.host-malformed"),
			("GET / HTTP/1.1\r\nHost: www.example.com:abc\r\n\r\n", 400, "core.host-malformed"),
			("GET / HTTP/1.1\r\nHost: example.com:99999\r\n\r\n", 400, "core.host-malformed"),
			("GET / HTTP/1.1\r\nHost: example.com:\r\n\r\n", 400, "core.host-malformed"),
			("GET / HTTP/1.1\r\nHost: example.com:abc\r\n\r\n", 400, "core.host-malformed"),
			("GET / HTTP/1.1\r\nHost: www.example.com:8080\r\n\r\n", 200, ""),
		],
	),
	(
		"unlisted-host pass\n",
		&[
			// M10
			("GET / HTTP/1.1\r\nHost: Evil.test:99\r\n\r\n", 200, ""),
		],
	),
	(
		"deny a.x suffix=.map\n",
		&[
			// M2
			("GET /app.js.map;x HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "a.x"),
		],
	),
	(
		"deny b.x method=GET\ndeny a.x method=GET\n",
		&[
			("GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "a.x"),
		],
	),
	(
		"set p /one /two\ndeny a.x prefix=@p\n",
		&[
			// L5
			("GET /two/x HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "a.x"),
		],
	),
	(
		"script s .php /index.php\n",
		&[
			("GET /index.php HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 200, ""),
			("GET /x.PHP HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "s"),
			// M2
			("GET /index.php;foo HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "s"),
			("GET /a/../index.php HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "s"),
		],
	),
	(
		"script a .php /i.php\nscript b .php /i.php /j.php\n",
		&[
			// H5
			("GET /j.php HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "a"),
		],
	),
	(
		"allow-method m.a GET,POST\nallow-method m.b GET\n",
		&[
			// H5
			("POST / HTTP/1.1\r\nHost: www.example.com\r\n\r\n", 403, "m.b"),
		],
	),
	(
		"upgrade allow any\n",
		&[
			// M9
			("GET / HTTP/1.1\r\nHost: www.example.com\r\nUpgrade: h2c\r\nConnection: upgrade\r\n\r\n", 403, "upgrade.refused"),
		],
	),
	(
		"upgrade allow h2c\n",
		&[
			// M9
			("GET / HTTP/1.1\r\nHost: www.example.com\r\nUpgrade: h2c\r\nConnection: upgrade\r\n\r\n", 200, ""),
		],
	),
	(
		"limit body-bytes 4\n",
		&[
			("POST / HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 5\r\n\r\n", 413, "limit.body"),
		],
	),
];

#[test]
fn every_case() {
	for (extra, cases) in CASES {
		let upstream = Upstream::start(OK);
		let filter = Filter::start(upstream.port, extra);
		for (request, want, rule) in cases.iter() {
			let bytes = upstream.received().len();
			let connections = upstream.connections();
			let got = filter.send(request.as_bytes());
			assert_eq!(status(&got), *want, "{request:?}");
			if rule.is_empty() {
				assert!(upstream.received().len() > bytes, "{request:?}");
			} else {
				assert_eq!(upstream.connections(), connections, "{request:?}");
				let line = filter.line("\"event\":\"refused\"");
				let named = format!("\"rule\":\"{rule}\",\"status\":{want},");
				assert!(line.contains(&named), "{request:?}: {line}");
			}
		}
	}
}

#[test]
fn a_head_that_is_too_large() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let long = format!(
		"GET / HTTP/1.1\r\nHost: www.example.com\r\nX: {}\r\n\r\n",
		"a".repeat(16_384)
	);
	let many = format!(
		"GET / HTTP/1.1\r\nHost: www.example.com\r\n{}\r\n",
		"X: y\r\n".repeat(100)
	);
	for request in [long, many] {
		assert_eq!(status(&filter.send(request.as_bytes())), 431);
		let line = filter.line("\"event\":\"refused\"");
		assert!(line.contains("\"rule\":\"limit.head\",\"status\":431,"));
	}
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn switched_off_header_limit_lets_many_through() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit headers off\n");
	let many = format!(
		"GET / HTTP/1.1\r\nHost: www.example.com\r\n{}\r\n",
		"X: y\r\n".repeat(200)
	);
	assert_eq!(status(&filter.send(many.as_bytes())), 200);
}

#[test]
fn forged_forwarded_headers_do_not_arrive_and_pass_keeps_the_host() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "unlisted-host pass\n");
	let request = "GET / HTTP/1.1\r\nHost: Evil.test:99\r\nX-Forwarded-Host: forged.test\r\n\r\n";
	assert_eq!(status(&filter.send(request.as_bytes())), 200);
	let seen = String::from_utf8(upstream.received()).expect("text");
	assert!(seen.contains("\r\nHost: evil.test\r\n"), "{seen}");
	assert!(!seen.contains("forged.test"), "{seen}");
}

#[test]
fn a_bad_request_followed_by_a_good_one_reaches_nothing() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let both = "GET / HTTP/1.1\r\n\r\nGET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n";
	assert_eq!(status(&filter.send(both.as_bytes())), 400);
	assert_eq!(upstream.connections(), 0);
}

const GET: &[u8] = b"GET / HTTP/1.1\r\nHost: www.example.com\r\n\r\n";

#[test]
fn a_head_request_gets_the_head_and_no_body() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let got = filter.send(b"HEAD / HTTP/1.1\r\nHost: www.example.com\r\n\r\n");
	assert_eq!(
		got,
		b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n".to_vec()
	);
	upstream.wait_for(1);
}

#[test]
fn a_not_modified_answer_gets_no_body_even_with_a_length() {
	let upstream = Upstream::start(b"HTTP/1.1 304 Not Modified\r\nContent-Length: 2\r\n\r\nok");
	let filter = Filter::start(upstream.port, "");
	let got = filter.send(GET);
	assert_eq!(
		got,
		b"HTTP/1.1 304 Not Modified\r\nContent-Length: 2\r\nConnection: close\r\n\r\n".to_vec()
	);
}

#[test]
fn an_upstream_head_over_the_response_limit_is_refused_and_none_of_it_is_relayed() {
	let big = format!(
		"HTTP/1.1 200 OK\r\nX: {}\r\nContent-Length: 2\r\n\r\nok",
		"a".repeat(70 * 1024)
	);
	let reply: &'static [u8] = Box::leak(big.into_bytes().into_boxed_slice());
	let upstream = Upstream::start(reply);
	let filter = Filter::start(upstream.port, "limit response-head-bytes 65536\n");
	let got = filter.send(GET);
	assert_eq!(status(&got), 502);
	assert!(!got.windows(8).any(|w| w == b"aaaaaaaa"));
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"upstream.invalid\",\"status\":502,"),
		"{line}"
	);
}

#[test]
fn a_head_and_its_body_in_one_write_reach_the_upstream_intact() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let request = b"POST / HTTP/1.1\r\nHost: www.example.com\r\nContent-Length: 5\r\n\r\nhello";
	assert_eq!(status(&filter.send(request)), 200);
	upstream.wait_for(1);
	assert!(
		upstream.received().ends_with(b"\r\n\r\nhello"),
		"{:?}",
		upstream.received()
	);
}

#[test]
fn a_chunked_body_with_a_malformed_trailer_is_refused_before_the_last_chunk_goes_up() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let request = b"POST / HTTP/1.1\r\nHost: www.example.com\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\nnot-a-header\r\n\r\n";
	assert_eq!(status(&filter.send(request)), 400);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"core.malformed\",\"status\":400,"),
		"{line}"
	);
	upstream.wait_for(1);
	assert!(
		!upstream.received().ends_with(b"0\r\n\r\n"),
		"{:?}",
		upstream.received()
	);
}

#[test]
fn a_trailer_section_over_the_head_limit_is_refused_with_the_head_rule() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let trailer = format!("0\r\nT: {}\r\n\r\n", "x".repeat(16_400));
	let request = format!(
		"POST / HTTP/1.1\r\nHost: www.example.com\r\nTransfer-Encoding: chunked\r\n\r\n{trailer}"
	);
	assert_eq!(status(&filter.send(request.as_bytes())), 431);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.head\",\"status\":431,"),
		"{line}"
	);
}

#[test]
fn a_body_longer_than_its_declared_length_is_cut_at_the_length() {
	let upstream = Upstream::start(b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\nabcXYZ");
	let filter = Filter::start(upstream.port, "");
	let got = filter.send(GET);
	assert_eq!(
		got,
		b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc".to_vec()
	);
}

#[test]
fn an_interim_103_is_dropped_and_the_200_is_the_answer_and_the_logged_status() {
	let upstream = Upstream::start(
		b"HTTP/1.1 103 Early Hints\r\nLink: </a.css>\r\n\r\nHTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok",
	);
	let filter = Filter::start(upstream.port, "log all\n");
	let got = filter.send(GET);
	assert_eq!(
		got,
		b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_vec()
	);
	let line = filter.line("\"event\":\"request\"");
	assert!(line.contains("\"status\":200,"), "{line}");
}

#[test]
fn a_head_answer_with_a_length_and_no_body_is_not_waited_for() {
	let upstream = Upstream::start(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\n");
	let filter = Filter::start(upstream.port, "");
	let started = Instant::now();
	let got = filter.send(b"HEAD / HTTP/1.1\r\nHost: www.example.com\r\n\r\n");
	assert_eq!(
		got,
		b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\nConnection: close\r\n\r\n".to_vec()
	);
	assert!(
		started.elapsed() < Duration::from_secs(5),
		"{:?}",
		started.elapsed()
	);
}

#[test]
fn a_connection_token_that_is_not_a_token_is_refused_and_nothing_goes_up() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let request = b"GET / HTTP/1.1\r\nHost: www.example.com\r\nX-Secret: s\r\nConnection: X-Secret, bad\x01token\r\n\r\n";
	assert_eq!(status(&filter.send(request)), 400);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"core.malformed\",\"status\":400,"),
		"{line}"
	);
	assert_eq!(upstream.connections(), 0);
}

#[test]
fn a_response_head_over_the_cap_is_refused_even_with_its_limit_off() {
	let reply: &'static [u8] = Box::leak(
		format!("HTTP/1.1 200 OK\r\nX: {}", "a".repeat(2 * 1024 * 1024))
			.into_bytes()
			.into_boxed_slice(),
	);
	let upstream = Upstream::start(reply);
	let filter = Filter::start(
		upstream.port,
		"limit response-head-bytes off\nlimit upstream-secs 2\n",
	);
	assert_eq!(status(&filter.send(GET)), 502);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"upstream.invalid\",\"status\":502,"),
		"{line}"
	);
}

#[test]
fn a_response_head_just_over_the_default_limit_is_refused() {
	let big = format!(
		"HTTP/1.1 200 OK\r\nX: {}\r\nContent-Length: 2\r\n\r\nok",
		"a".repeat(70 * 1024)
	);
	let reply: &'static [u8] = Box::leak(big.into_bytes().into_boxed_slice());
	let upstream = Upstream::start(reply);
	let filter = Filter::start(upstream.port, "");
	let got = filter.send(GET);
	assert_eq!(status(&got), 502);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"upstream.invalid\",\"status\":502,"),
		"{line}"
	);
}

#[test]
fn a_response_head_of_64_mib_is_refused_at_the_cap_and_relays_nothing() {
	let big = format!("HTTP/1.1 200 OK\r\nX: {}", "a".repeat(64 * 1024 * 1024));
	let reply: &'static [u8] = Box::leak(big.into_bytes().into_boxed_slice());
	let upstream = Upstream::start(reply);
	let filter = Filter::start(
		upstream.port,
		"limit response-head-bytes off\nlimit upstream-secs 30\n",
	);
	let started = Instant::now();
	let got = filter.send(GET);
	assert_eq!(status(&got), 502);
	assert!(!got.windows(8).any(|w| w == b"aaaaaaaa"));
	assert!(
		started.elapsed() < Duration::from_secs(20),
		"{:?}",
		started.elapsed()
	);
}

#[test]
fn a_trailer_line_over_the_hard_cap_is_refused_with_the_head_rule_even_with_head_bytes_off() {
	// The client sends a little more than the cap and never a line end; the filter refuses at the cap and closes.
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "limit head-bytes off\n");
	let mut request =
		b"POST / HTTP/1.1\r\nHost: www.example.com\r\nTransfer-Encoding: chunked\r\n\r\n0\r\nT: "
			.to_vec();
	request.extend(vec![b'a'; 1_200_000]);
	assert_eq!(status(&filter.send(&request)), 431);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"limit.head\",\"status\":431,"),
		"{line}"
	);
}

#[test]
fn an_upstream_whose_connection_names_transfer_encoding_is_refused_as_invalid() {
	let upstream = Upstream::start(b"HTTP/1.1 200 OK\r\nConnection: Transfer-Encoding\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n");
	let filter = Filter::start(upstream.port, "");
	let got = filter.send(GET);
	assert_eq!(status(&got), 502);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"upstream.invalid\",\"status\":502,"),
		"{line}"
	);
}

#[test]
fn an_upstream_whose_connection_names_content_length_is_refused_as_invalid() {
	let upstream = Upstream::start(
		b"HTTP/1.1 200 OK\r\nConnection: Content-Length\r\nContent-Length: 2\r\n\r\nok",
	);
	let filter = Filter::start(upstream.port, "");
	assert_eq!(status(&filter.send(GET)), 502);
	let line = filter.line("\"event\":\"refused\"");
	assert!(
		line.contains("\"rule\":\"upstream.invalid\",\"status\":502,"),
		"{line}"
	);
}

#[test]
fn a_tls_hello_on_the_plain_port_reaches_nothing_and_the_next_client_is_served() {
	let upstream = Upstream::start(OK);
	let filter = Filter::start(upstream.port, "");
	let hello = [0x16, 0x03, 0x01, 0x02, 0x00, 0x01, 0x00, 0xfc, 0x03, 0x03];
	// No blank line ends this head, so the head timeout answers it; the status is not in the docs for a TLS hello.
	let got = filter.send(&hello);
	assert_eq!(status(&got), 408);
	assert_eq!(upstream.connections(), 0);
	assert!(upstream.received().is_empty());
	let line = filter.line("\"event\":\"refused\"");
	assert!(line.contains("\"status\":408,"), "{line}");
	assert_eq!(status(&filter.send(GET)), 200);
}
