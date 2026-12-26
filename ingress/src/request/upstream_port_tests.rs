use super::*;
use crate::request::judge::judge;
use crate::request::testkit::{head as parsed, policy};

/// The head sent upstream for `GET /` whose `Host` is `host`, from `peer`.
fn sent_to_host(extra: &str, peer: &str, host: &str, headers: &str) -> String {
	let policy = policy(extra);
	let request = parsed(&format!("GET / HTTP/1.1\r\nHost: {host}\r\n{headers}\r\n"));
	let verdict = judge(&policy, &request).unwrap();
	String::from_utf8(head(&policy, &verdict, &request, peer.parse().unwrap()).unwrap()).unwrap()
}

#[test]
fn a_declared_public_port_is_kept_in_host_and_forwarded_host() {
	let got = sent_to_host(
		"public-port 18092\n",
		"10.9.9.9",
		"www.example.com:18092",
		"",
	);
	assert!(got.starts_with("GET / HTTP/1.1\r\nHost: www.example.com:18092\r\n"));
	assert!(got.contains("X-Forwarded-Host: www.example.com:18092\r\n"));
}

#[test]
fn an_undeclared_port_is_dropped_and_the_name_still_decides() {
	let got = sent_to_host(
		"public-port 8080\n",
		"10.9.9.9",
		"www.example.com:18092",
		"",
	);
	assert!(got.starts_with("GET / HTTP/1.1\r\nHost: www.example.com\r\n"));
	assert!(got.contains("X-Forwarded-Host: www.example.com\r\n"));
}

#[test]
fn the_default_port_of_the_announced_scheme_is_always_dropped() {
	let https = sent_to_host("public-port 443\n", "10.9.9.9", "www.example.com:443", "");
	assert!(https.starts_with("GET / HTTP/1.1\r\nHost: www.example.com\r\n"));
	let http = sent_to_host(
		"public-port 80\nforwarded-proto http\n",
		"10.9.9.9",
		"www.example.com:80",
		"",
	);
	assert!(http.starts_with("GET / HTTP/1.1\r\nHost: www.example.com\r\n"));
}

#[test]
fn a_trusted_proxy_that_says_https_makes_443_the_default_and_drops_it() {
	let got = sent_to_host(
		"public-port 443\ntrusted-proxy 10.0.0.0/8\nforwarded-proto http\n",
		"10.0.0.1",
		"www.example.com:443",
		"X-Forwarded-Proto: https\r\n",
	);
	assert!(got.starts_with("GET / HTTP/1.1\r\nHost: www.example.com\r\n"));
	assert!(got.contains("X-Forwarded-Proto: https\r\n"));
}

#[test]
fn an_ipv6_host_keeps_a_declared_port_in_brackets() {
	let got = sent_to_host(
		"public-host ::1\npublic-port 18092\n",
		"10.9.9.9",
		"[::1]:18092",
		"",
	);
	assert!(got.starts_with("GET / HTTP/1.1\r\nHost: [::1]:18092\r\n"));
	assert!(got.contains("X-Forwarded-Host: [::1]:18092\r\n"));
}

#[test]
fn a_declared_port_is_kept_in_pass_mode_for_a_host_that_is_not_listed() {
	let policy = policy("unlisted-host pass\npublic-port 18092\n");
	let request = parsed("GET / HTTP/1.1\r\nHost: other.example:18092\r\n\r\n");
	let verdict = judge(&policy, &request).unwrap();
	let out = head(&policy, &verdict, &request, "10.9.9.9".parse().unwrap()).unwrap();
	let out = String::from_utf8(out).unwrap();
	assert!(
		out.starts_with("GET / HTTP/1.1\r\nHost: other.example:18092\r\n"),
		"{out}"
	);
}

#[test]
fn in_keep_mode_the_scheme_the_service_reads_decides_the_default_port() {
	let policy = policy("forwarded keep\nforwarded-proto https\npublic-port 443\n");
	let request =
		parsed("GET / HTTP/1.1\r\nHost: www.example.com:443\r\nX-Forwarded-Proto: http\r\n\r\n");
	let verdict = judge(&policy, &request).unwrap();
	let out = head(&policy, &verdict, &request, "10.9.9.9".parse().unwrap()).unwrap();
	let out = String::from_utf8(out).unwrap();
	// The client's `http` is passed on, so the service reads http: 443 is not its default and stays in `Host`.
	assert!(
		out.starts_with("GET / HTTP/1.1\r\nHost: www.example.com:443\r\n"),
		"{out}"
	);
	assert!(out.contains("X-Forwarded-Proto: http\r\n"), "{out}");
}

/// The head sent upstream for `GET /` whose `Host` is `www.example.com:443`, under `forwarded keep` with the policy text
/// `policy_text` and the client's header lines `headers`, from a peer that is not a declared proxy.
fn keep_head(policy_text: &str, headers: &str) -> String {
	let policy = policy(policy_text);
	let request = parsed(&format!(
		"GET / HTTP/1.1\r\nHost: www.example.com:443\r\n{headers}\r\n"
	));
	let verdict = judge(&policy, &request).unwrap();
	let out = head(&policy, &verdict, &request, "10.9.9.9".parse().unwrap()).unwrap();
	String::from_utf8(out).unwrap()
}

#[test]
fn in_keep_mode_an_uncertain_scheme_keeps_the_declared_port() {
	let policy = policy("forwarded keep\nforwarded-proto https\npublic-port 443\n");
	let request = parsed(
		"GET / HTTP/1.1\r\nHost: www.example.com:443\r\nX-Forwarded-Proto: http\r\nX-Forwarded-Proto: https\r\n\r\n",
	);
	let verdict = judge(&policy, &request).unwrap();
	let out = head(&policy, &verdict, &request, "10.9.9.9".parse().unwrap()).unwrap();
	let out = String::from_utf8(out).unwrap();
	assert!(
		out.starts_with("GET / HTTP/1.1\r\nHost: www.example.com:443\r\n"),
		"{out}"
	);
	assert!(
		out.contains("X-Forwarded-Proto: http\r\nX-Forwarded-Proto: https\r\n"),
		"{out}"
	);
}

#[test]
fn in_keep_mode_no_forwarded_proto_line_leaves_the_scheme_to_the_policy() {
	let got = keep_head(
		"forwarded keep\nforwarded-proto https\npublic-port 443\n",
		"",
	);
	assert!(
		got.starts_with("GET / HTTP/1.1\r\nHost: www.example.com\r\n"),
		"{got}"
	);
}

#[test]
fn in_keep_mode_a_value_that_is_not_one_http_or_https_keeps_the_declared_port() {
	for headers in [
		"X-Forwarded-Proto: http, https\r\n",
		"X-Forwarded-Proto: http\r\nX-Forwarded-Proto: https\r\n",
		"X-Forwarded-Proto: ftp\r\n",
	] {
		let got = keep_head(
			"forwarded keep\nforwarded-proto https\npublic-port 443\n",
			headers,
		);
		assert!(
			got.starts_with("GET / HTTP/1.1\r\nHost: www.example.com:443\r\n"),
			"{headers:?}: {got}"
		);
		assert!(got.contains(headers), "{headers:?}: {got}");
	}
}

#[test]
fn in_keep_mode_one_https_line_sets_the_scheme_against_a_policy_of_http() {
	for value in ["https", "HTTPS"] {
		let got = keep_head(
			"forwarded keep\nforwarded-proto http\npublic-port 443\n",
			&format!("X-Forwarded-Proto: {value}\r\n"),
		);
		assert!(
			got.starts_with("GET / HTTP/1.1\r\nHost: www.example.com\r\n"),
			"{value}: {got}"
		);
		assert!(
			got.contains(&format!("X-Forwarded-Proto: {value}\r\n")),
			"{value}: {got}"
		);
	}
}

#[test]
fn in_keep_mode_an_underscore_twin_of_forwarded_proto_decides_nothing() {
	let got = keep_head(
		"forwarded keep\nforwarded-proto https\npublic-port 443\n",
		"X_Forwarded_Proto: http\r\n",
	);
	assert!(
		got.starts_with("GET / HTTP/1.1\r\nHost: www.example.com\r\n"),
		"{got}"
	);
	assert!(got.contains("X_Forwarded_Proto: http\r\n"), "{got}");
}

#[test]
fn an_untrusted_peer_cannot_keep_a_port_by_announcing_a_scheme() {
	let policy = policy("public-port 443\n");
	let request =
		parsed("GET / HTTP/1.1\r\nHost: www.example.com:443\r\nX-Forwarded-Proto: http\r\n\r\n");
	let verdict = judge(&policy, &request).unwrap();
	let out = head(&policy, &verdict, &request, "10.9.9.9".parse().unwrap()).unwrap();
	let out = String::from_utf8(out).unwrap();
	assert!(
		out.starts_with("GET / HTTP/1.1\r\nHost: www.example.com\r\n"),
		"{out}"
	);
	assert!(out.contains("X-Forwarded-Proto: https\r\n"), "{out}");
}

#[test]
fn a_trusted_peer_that_raises_the_scheme_keeps_a_port_that_is_not_the_https_default() {
	let got = sent_to_host(
		"trusted-proxy 10.0.0.0/8\npublic-port 80\nforwarded-proto http\n",
		"10.0.0.1",
		"www.example.com:80",
		"X-Forwarded-Proto: https\r\n",
	);
	assert!(
		got.starts_with("GET / HTTP/1.1\r\nHost: www.example.com:80\r\n"),
		"{got}"
	);
	assert_eq!(got.matches("X-Forwarded-Proto:").count(), 1, "{got}");
	assert!(got.contains("X-Forwarded-Proto: https\r\n"), "{got}");
}

#[test]
fn a_trusted_peer_that_lowers_the_scheme_keeps_443() {
	let got = sent_to_host(
		"trusted-proxy 10.0.0.0/8\npublic-port 443\nforwarded-proto https\n",
		"10.0.0.1",
		"www.example.com:443",
		"X-Forwarded-Proto: http\r\n",
	);
	assert!(
		got.starts_with("GET / HTTP/1.1\r\nHost: www.example.com:443\r\n"),
		"{got}"
	);
	assert_eq!(got.matches("X-Forwarded-Proto:").count(), 1, "{got}");
	assert!(got.contains("X-Forwarded-Proto: http\r\n"), "{got}");
}
