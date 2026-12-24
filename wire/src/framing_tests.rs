use super::*;

fn header<'a>(name: &'a str, value: &'a str) -> httparse::Header<'a> {
	httparse::Header {
		name,
		value: value.as_bytes(),
	}
}

#[test]
fn one_length_or_one_chunked_coding_is_read() {
	assert_eq!(
		check_body_length(&[header("Content-Length", "10")], false),
		Ok(())
	);
	assert_eq!(
		check_body_length(&[header("transfer-encoding", "chunked")], false),
		Ok(())
	);
}

#[test]
fn a_length_that_reads_two_ways_is_refused() {
	let both = [
		header("Content-Length", "10"),
		header("Transfer-Encoding", "chunked"),
	];
	assert_eq!(check_body_length(&both, false), Err(Bad));
	assert_eq!(
		check_body_length(&[header("Transfer-Encoding", "chunked")], true),
		Err(Bad)
	);
	assert_eq!(
		check_body_length(&[header("Content-Length", "+1")], false),
		Err(Bad)
	);
}

#[test]
fn a_bare_line_feed_is_refused() {
	assert_eq!(check_line_ends(b"GET / HTTP/1.1\n\r\n"), Err(Bad));
	assert_eq!(check_line_ends(b"GET / HTTP/1.1\r\n\r\n"), Ok(()));
}

#[test]
fn a_connection_token_cannot_name_the_length() {
	assert_eq!(
		connection_tokens(&[header("Connection", "content-length")]),
		Err(Bad)
	);
	assert_eq!(
		connection_tokens(&[header("Connection", "close, x-a")]),
		Ok(vec!["close", "x-a"])
	);
}

#[test]
fn a_connection_token_in_a_later_header_cannot_name_the_length() {
	let fields = [
		header("Content-Length", "10"),
		header("Connection", "keep-alive"),
		header("Connection", "content-length"),
	];
	assert_eq!(connection_tokens(&fields), Err(Bad));
}

#[test]
fn a_lone_carriage_return_before_a_host_line_is_refused() {
	assert_eq!(
		check_line_ends(b"GET / HTTP/1.1\rHost: a\r\n\r\n"),
		Err(Bad)
	);
}

#[test]
fn a_lone_carriage_return_before_a_letter_is_refused() {
	assert_eq!(check_line_ends(b"GET / HTTP/1.1\rX\r\n"), Err(Bad));
}

#[test]
fn a_nul_byte_in_a_header_line_is_refused() {
	assert_eq!(
		check_line_ends(b"GET / HTTP/1.1\r\nHost: a\0b\r\n\r\n"),
		Err(Bad)
	);
}

#[test]
fn a_nul_byte_in_the_request_line_is_refused() {
	assert_eq!(check_line_ends(b"GET /\0 HTTP/1.1\r\n\r\n"), Err(Bad));
}

#[test]
fn an_empty_first_line_is_refused() {
	assert_eq!(check_line_ends(b"\r\nGET / HTTP/1.1\r\n\r\n"), Err(Bad));
}

#[test]
fn a_repeated_content_length_is_refused_even_when_the_values_are_equal() {
	let fields = [
		header("Content-Length", "10"),
		header("Content-Length", "10"),
	];
	assert_eq!(check_body_length(&fields, false), Err(Bad));
}

#[test]
fn a_content_length_with_an_empty_value_is_refused() {
	assert_eq!(
		check_body_length(&[header("Content-Length", "")], false),
		Err(Bad)
	);
}

#[test]
fn a_connection_token_naming_transfer_encoding_is_refused() {
	assert_eq!(
		connection_tokens(&[header("Connection", "transfer-encoding")]),
		Err(Bad)
	);
}

#[test]
fn a_connection_token_naming_content_length_is_refused_in_any_case() {
	assert_eq!(
		connection_tokens(&[header("Connection", "Content-Length")]),
		Err(Bad)
	);
}

#[test]
fn a_lone_carriage_return_at_the_end_of_the_head_is_refused() {
	assert_eq!(check_line_ends(b"GET / HTTP/1.1\r\n\r"), Err(Bad));
	assert_eq!(
		check_line_ends(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n\r"),
		Err(Bad)
	);
	assert_eq!(check_line_ends(b"GET / HTTP/1.1\r"), Err(Bad));
	assert_eq!(
		check_line_ends(b"GET / HTTP/1.1\r\nHost: a\r\n\r\n"),
		Ok(())
	);
}

#[test]
fn a_coding_other_than_chunked_is_refused_even_next_to_chunked() {
	for value in ["gzip, chunked", "chunked, gzip", "gzip"] {
		assert_eq!(
			check_body_length(&[header("Transfer-Encoding", value)], false),
			Err(Bad),
			"{value:?}"
		);
	}
}

#[test]
fn the_word_chunked_is_read_in_any_case() {
	assert_eq!(
		check_body_length(&[header("Transfer-Encoding", "CHUNKED")], false),
		Ok(())
	);
}

#[test]
fn a_content_length_that_does_not_fit_in_u64_is_refused() {
	assert_eq!(
		check_body_length(&[header("Content-Length", "18446744073709551616")], false),
		Err(Bad)
	);
	assert_eq!(
		check_body_length(&[header("Content-Length", "18446744073709551615")], false),
		Ok(())
	);
}

#[test]
fn two_transfer_encoding_headers_are_refused_even_when_equal() {
	let fields = [
		header("Transfer-Encoding", "chunked"),
		header("Transfer-Encoding", "chunked"),
	];
	assert_eq!(check_body_length(&fields, false), Err(Bad));
}

#[test]
fn a_zero_content_length_is_read() {
	assert_eq!(
		check_body_length(&[header("Content-Length", "0")], false),
		Ok(())
	);
}

#[test]
fn a_head_without_a_length_header_has_no_length_to_check() {
	assert_eq!(
		check_body_length(&[header("Host", "example.com")], false),
		Ok(())
	);
}

#[test]
fn empty_connection_tokens_are_skipped() {
	assert_eq!(
		connection_tokens(&[header("Connection", "close,, x-a")]),
		Ok(vec!["close", "x-a"])
	);
}

#[test]
fn a_connection_token_naming_the_length_after_another_is_refused() {
	assert_eq!(
		connection_tokens(&[header("Connection", "close, content-length")]),
		Err(Bad)
	);
}
