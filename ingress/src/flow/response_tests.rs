use super::*;
use crate::flow::body::copy_chunked;

fn run(bytes: &str, upgrading: &[&str]) -> Result<Option<ResponseHead>, Bad> {
	let upgrading: Vec<String> = upgrading.iter().map(|p| p.to_string()).collect();
	parse(bytes.as_bytes(), Some(65_536), &upgrading)
}

#[test]
fn the_connection_headers_are_replaced() {
	let head = "HTTP/1.1 200 OK\r\nConnection: keep-alive, X-Hop\r\nKeep-Alive: 5\r\nX-Hop: 1\r\nContent-Length: 2\r\n\r\n";
	let got = run(&format!("{head}hi"), &[]).unwrap().unwrap();
	assert_eq!(
		got.bytes,
		b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n"
	);
	assert_eq!((got.length, got.consumed), (Some(2), head.len()));
}

#[test]
fn interim_responses_are_dropped() {
	let bytes = "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 204 No Content\r\n\r\n";
	let got = run(bytes, &[]).unwrap().unwrap();
	assert_eq!((got.status, got.no_body), (204, true));
	assert_eq!(got.consumed, bytes.len());
	assert_eq!(run("HTTP/1.1 100 Continue\r\n\r\n", &[]), Ok(None));
}

#[test]
fn a_switch_has_to_be_one_that_was_asked_for() {
	let bytes =
		"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n";
	let got = run(bytes, &["websocket"]).unwrap().unwrap();
	assert!(got.switching);
	assert!(got.bytes.ends_with(b"Connection: upgrade\r\n\r\n"));
	assert_eq!(run(bytes, &[]), Err(Bad));
	assert_eq!(run(bytes, &["h2c"]), Err(Bad));
	assert_eq!(run("HTTP/1.1 101 X\r\n\r\n", &["websocket"]), Err(Bad));
}

#[test]
fn framing_that_reads_two_ways() {
	for headers in [
		"Content-Length: 1\r\nTransfer-Encoding: chunked",
		"Content-Length: 1\r\nContent-Length: 1",
		"Content-Length: 5, 9",
		"Transfer-Encoding: gzip",
		"X: a\r\n folded",
	] {
		let bytes = format!("HTTP/1.1 200 OK\r\n{headers}\r\n\r\n");
		assert_eq!(run(&bytes, &[]), Err(Bad), "{headers}");
		let early = format!("HTTP/1.1 100 Continue\r\n{headers}\r\n\r\nHTTP/1.1 200 OK\r\n\r\n");
		assert_eq!(run(&early, &[]), Err(Bad), "interim {headers}");
	}
	assert_eq!(run("HTTP/1.1 200 OK\nX: a\n\n", &[]), Err(Bad));
}

#[test]
fn the_size_limit_covers_interim_responses_too() {
	let bytes = "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\n\r\n";
	assert_eq!(
		parse(bytes.as_bytes(), Some(bytes.len() - 1), &[]),
		Err(Bad)
	);
	assert!(parse(bytes.as_bytes(), None, &[]).unwrap().is_some());
}

#[test]
fn informational_framing_is_rejected() {
	for head in [
		"HTTP/1.1 100 Continue\r\nContent-Length: 0\r\n\r\n",
		"HTTP/1.1 103 Early Hints\r\nTransfer-Encoding: chunked\r\n\r\n",
		"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: upgrade\r\nContent-Length: 0\r\n\r\n",
	] {
		assert_eq!(run(head, &["websocket"]), Err(Bad), "{head}");
	}
}

#[test]
fn no_content_framing_is_rejected() {
	for head in [
		"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n",
		"HTTP/1.1 204 No Content\r\nTransfer-Encoding: chunked\r\n\r\n",
	] {
		assert_eq!(run(head, &[]), Err(Bad), "{head}");
	}
}

#[test]
fn switch_requires_connection_upgrade() {
	let bytes = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n\r\n";
	assert_eq!(run(bytes, &["websocket"]), Err(Bad));
	let bytes =
		"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: keep-alive\r\n\r\n";
	assert_eq!(run(bytes, &["websocket"]), Err(Bad));
}

#[test]
fn not_modified_metadata_is_preserved() {
	let bytes = "HTTP/1.1 304 Not Modified\r\nContent-Length: 10\r\n\r\n";
	let got = run(bytes, &[]).unwrap().unwrap();
	assert_eq!((got.status, got.no_body, got.length), (304, true, Some(10)));
	assert!(got
		.bytes
		.starts_with(b"HTTP/1.1 304 Not Modified\r\nContent-Length: 10\r\n"));
}

#[test]
fn a_framing_header_spelt_with_an_underscore_makes_the_response_bad() {
	for head in [
		"HTTP/1.1 200 OK\r\nContent_Length: 2\r\n\r\nok",
		"HTTP/1.1 200 OK\r\nCONTENT_length: 2\r\n\r\nok",
		"HTTP/1.1 200 OK\r\nTransfer_Encoding: chunked\r\n\r\n0\r\n\r\n",
		"HTTP/1.1 200 OK\r\ntransfer_ENCODING: chunked\r\n\r\n0\r\n\r\n",
		"HTTP/1.1 100 Continue\r\nContent_Length: 0\r\n\r\nHTTP/1.1 200 OK\r\n\r\n",
	] {
		assert_eq!(run(head, &[]), Err(Bad), "{head:?}");
	}
}

#[test]
fn an_ordinary_underscore_header_in_a_response_still_passes() {
	let head = "HTTP/1.1 200 OK\r\nX_Trace_Id: 9\r\nContent-Length: 2\r\n\r\nok";
	let got = run(head, &[]).unwrap().unwrap();
	assert_eq!(got.length, Some(2));
}

#[test]
fn a_head_still_incomplete_at_the_maximum_is_bad() {
	let bytes = b"HTTP/1.1 200 OK\r\nX: y\r\n";
	assert_eq!(parse(bytes, Some(bytes.len()), &[]), Err(Bad));
}

#[test]
fn a_switch_names_only_protocols_that_were_asked_for() {
	let bytes = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket, h2c\r\nConnection: upgrade\r\n\r\n";
	assert_eq!(run(bytes, &["websocket"]), Err(Bad));
}

#[test]
fn a_200_that_lists_upgrade_in_connection_forwards_no_upgrade_line() {
	let head =
		"HTTP/1.1 200 OK\r\nConnection: Upgrade\r\nUpgrade: h2c\r\nContent-Length: 0\r\n\r\n";
	let got = run(head, &[]).unwrap().unwrap();
	assert_eq!(
		got.bytes,
		b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
	);
}

#[test]
fn a_chunked_response_whose_connection_names_transfer_encoding_is_refused() {
	let head =
		"HTTP/1.1 200 OK\r\nConnection: Transfer-Encoding\r\nTransfer-Encoding: chunked\r\n\r\n";
	assert_eq!(run(head, &[]), Err(Bad));
}

#[test]
fn a_response_whose_connection_names_content_length_is_refused() {
	let head = "HTTP/1.1 200 OK\r\nConnection: Content-Length\r\nContent-Length: 5\r\n\r\n";
	assert_eq!(run(head, &[]), Err(Bad));
}

#[test]
fn an_interim_100_then_a_101_switches_and_the_whole_input_is_consumed() {
	let bytes = "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n";
	let got = run(bytes, &["websocket"]).unwrap().unwrap();
	assert!(got.switching);
	assert_eq!(got.consumed, bytes.len());
	assert!(
		got.bytes.ends_with(b"Connection: upgrade\r\n\r\n"),
		"{:?}",
		String::from_utf8_lossy(&got.bytes)
	);
}

#[test]
fn a_head_of_exactly_the_maximum_length_is_accepted_and_one_byte_less_is_refused() {
	let head = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
	assert!(parse(head, Some(head.len()), &[]).unwrap().is_some());
	assert_eq!(parse(head, Some(head.len() - 1), &[]), Err(Bad));
}

#[test]
fn the_software_names_are_dropped_from_the_final_answer() {
	let head = "HTTP/1.1 200 OK\r\nServer: nginx/1.30.6\r\nX-Powered-By: Next.js\r\nx-powered-by: again\r\nX-Server-Timing: cpu;dur=1\r\nX-Runtime:  0.02 \r\nSERVER: twice\r\nX-LiteSpeed-Cache: hit\r\nContent-Length: 2\r\nX_Generator: Drupal 9\r\n\r\n";
	let got = run(&format!("{head}ok"), &[]).unwrap().unwrap();
	assert_eq!(
		got.bytes,
		b"HTTP/1.1 200 OK\r\nX-Server-Timing: cpu;dur=1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n".to_vec()
	);
	assert_eq!((got.length, got.consumed), (Some(2), head.len()));
}

#[test]
fn a_software_name_is_dropped_when_it_is_first_last_or_alone() {
	let kept = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
	let first = run(
		"HTTP/1.1 200 OK\r\nServer: a\r\nContent-Length: 0\r\n\r\n",
		&[],
	);
	assert_eq!(first.unwrap().unwrap().bytes, kept);
	let last = run(
		"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nX-Runtime: 1\r\n\r\n",
		&[],
	);
	assert_eq!(last.unwrap().unwrap().bytes, kept);
	let only = run("HTTP/1.1 200 OK\r\nX-Generator: x\r\n\r\n", &[]);
	assert_eq!(
		only.unwrap().unwrap().bytes,
		b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec()
	);
}

#[test]
fn the_software_names_are_dropped_from_an_interim_and_the_final_answer() {
	let bytes = "HTTP/1.1 100 Continue\r\nServer: x\r\n\r\nHTTP/1.1 200 OK\r\nServer: y\r\nContent-Length: 0\r\n\r\n";
	let got = run(bytes, &[]).unwrap().unwrap();
	assert_eq!(
		got.bytes,
		b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
	);
	assert_eq!(got.consumed, bytes.len());
}

#[test]
fn a_switch_drops_the_software_names_and_keeps_the_upgrade() {
	let bytes = "HTTP/1.1 101 Switching Protocols\r\nServer: nginx\r\nUpgrade: websocket\r\nX-Powered-By: x\r\nConnection: Upgrade\r\n\r\n";
	let got = run(bytes, &["websocket"]).unwrap().unwrap();
	assert!(got.switching);
	assert_eq!(
		got.bytes,
		b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: upgrade\r\n\r\n"
			.to_vec()
	);
}

#[test]
fn a_software_name_counts_toward_the_head_limit() {
	let head = b"HTTP/1.1 200 OK\r\nServer: nginx/1.30.6\r\nContent-Length: 0\r\n\r\n";
	assert!(parse(head, Some(head.len()), &[]).unwrap().is_some());
	assert_eq!(parse(head, Some(head.len() - 1), &[]), Err(Bad));
}

#[tokio::test]
async fn a_streamed_chunked_answer_keeps_its_body_byte_for_byte() {
	let head = "HTTP/1.1 200 OK\r\nServer: nginx\r\nTransfer-Encoding: chunked\r\n\r\n";
	let body = "4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n";
	let bytes = format!("{head}{body}");
	let got = run(&bytes, &[]).unwrap().unwrap();
	assert_eq!(
		got.bytes,
		b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n".to_vec()
	);
	assert_eq!((got.length, got.consumed), (None, head.len()));
	let mut from: &[u8] = &[];
	let mut out = Vec::new();
	let rest = bytes.as_bytes().get(got.consumed..).unwrap_or_default();
	copy_chunked(&mut from, &mut out, rest, None, None, None, None)
		.await
		.unwrap();
	assert_eq!(out, body.as_bytes());
}
