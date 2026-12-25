use super::*;
use tokio::io::duplex;

/// Decodes `bytes` under `max` and gives the result and what was written.
async fn chunked(bytes: &[u8], max: Option<u64>) -> (Result<(), BodyError>, Vec<u8>) {
	let mut from: &[u8] = &[];
	let mut out = Vec::new();
	let got = copy_chunked(&mut from, &mut out, bytes, max, Some(64), None, None).await;
	(got, out)
}

#[tokio::test]
async fn a_length_takes_no_more_than_it_names() {
	let mut from: &[u8] = &[];
	let mut out = Vec::new();
	let got = copy_length(&mut from, &mut out, b"abcdef", 4, None).await;
	assert_eq!((got, out.as_slice()), (Ok(()), &b"abcd"[..]));
	let mut from: &[u8] = b"cd";
	let mut out = Vec::new();
	let got = copy_length(&mut from, &mut out, b"ab", 5, None).await;
	assert_eq!(got, Err(BodyError::Source));
}

#[tokio::test]
async fn a_body_that_stops_moving() {
	let (mut near, mut far) = duplex(64);
	far.write_all(b"ab").await.unwrap();
	let mut out = Vec::new();
	tokio::time::pause();
	let wait = Some(Duration::from_secs(1));
	let got = copy_length(&mut near, &mut out, b"", 4, wait).await;
	assert_eq!(got, Err(BodyError::Stalled));
}

#[tokio::test]
async fn without_a_limit_silence_is_waited_out() {
	let (mut near, _far) = duplex(64);
	let mut out = Vec::new();
	tokio::time::pause();
	let day = Duration::from_secs(86_400);
	let copying = copy_length(&mut near, &mut out, b"", 1, None);
	assert!(timeout(day, copying).await.is_err());
}

#[tokio::test]
async fn every_trailer_byte_is_counted() {
	let one = &b"0\r\nT: x\r\n\r\n"[..];
	let two = &b"0\r\nA: x\r\nB: y\r\n\r\n"[..];
	for (bytes, fits) in [(one, 8), (two, 14)] {
		for (budget, want) in [(fits, Ok(())), (fits - 1, Err(BodyError::SectionTooLarge))] {
			let mut from: &[u8] = &[];
			let mut out = Vec::new();
			let got =
				copy_chunked(&mut from, &mut out, bytes, None, Some(budget), None, None).await;
			assert_eq!(got, want, "{bytes:?} {budget}");
			assert_eq!(out.is_empty(), want.is_err());
		}
	}
}

#[tokio::test]
async fn chunks_are_written_again() {
	let whole = b"4\r\nabcd\r\n0\r\n\r\n";
	assert_eq!(chunked(whole, Some(4)).await, (Ok(()), whole.to_vec()));
	let (got, out) = chunked(b"4;x=1\r\nabcd\r\n0\r\nT: 1\r\n\r\nGET /", None).await;
	assert_eq!((got, out), (Ok(()), whole.to_vec()));
}

#[tokio::test]
async fn over_the_limit_nothing_closes_the_body() {
	let (got, out) = chunked(b"4\r\nabcd\r\n0\r\n\r\n", Some(3)).await;
	assert_eq!((got, out.len()), (Err(BodyError::TooLarge), 0));
	let (got, out) = chunked(b"3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n", Some(4)).await;
	assert_eq!(got, Err(BodyError::TooLarge));
	assert_eq!(out, b"3\r\nabc\r\n");
}

#[tokio::test]
async fn framing_that_is_not_valid() {
	let long = format!("1;{}\r\na\r\n0\r\n\r\n", "x".repeat(4095));
	for bytes in [
		&b"00000000000000001\r\na\r\n0\r\n\r\n"[..],
		b"g\r\n",
		b"4 \r\nabcd\r\n0\r\n\r\n",
		b"4\nabcd\r\n0\r\n\r\n",
		b"4\r\nabcdXY0\r\n\r\n",
		b"1\r\na",
		b"1\r\na\r",
		long.as_bytes(),
		b"0\r\nnot-a-header\r\n\r\n",
		b"0\r\nX A: b\r\n\r\n",
		b"0\r\nX-A : b\r\n\r\n",
		b"0\r\nX-A: b\x01c\r\n\r\n",
		b"0\r\nX-A: b\n\r\n",
	] {
		let (got, _) = chunked(bytes, None).await;
		assert_eq!(got, Err(BodyError::Malformed), "{bytes:?}");
	}
}

#[tokio::test]
async fn size_line_boundaries() {
	let line = |len: usize| format!("4;{}", "x".repeat(len - 2));
	let fits = format!("{}\r\nabcd\r\n0\r\n\r\n", line(MAX_SIZE_LINE));
	assert_eq!(chunked(fits.as_bytes(), None).await.0, Ok(()));
	let over = format!("{}\r\nabcd\r\n0\r\n\r\n", line(MAX_SIZE_LINE + 1));
	assert_eq!(
		chunked(over.as_bytes(), None).await.0,
		Err(BodyError::Malformed)
	);
}

#[tokio::test]
async fn cumulative_chunk_length_is_checked() {
	let (got, out) = chunked(b"4\r\nabcd\r\nffffffffffffffff\r\n", None).await;
	assert_eq!(
		(got, out),
		(Err(BodyError::TooLarge), b"4\r\nabcd\r\n".to_vec())
	);
	let (got, out) = chunked(b"ffffffffffffffff\r\n", Some(u64::MAX - 1)).await;
	assert_eq!((got, out.len()), (Err(BodyError::TooLarge), 0));
}

#[tokio::test]
async fn a_trailer_field_is_read_and_dropped() {
	let (got, out) = chunked(b"0\r\nX-A: b\tc\r\n\r\n", None).await;
	assert_eq!((got, out), (Ok(()), b"0\r\n\r\n".to_vec()));
}

#[tokio::test]
async fn a_trailer_section_over_the_head_limit_is_refused_by_its_own_name() {
	let trailers = format!("0\r\nT: {}\r\n\r\n", "x".repeat(64));
	let mut from: &[u8] = &[];
	let mut out = Vec::new();
	let got = copy_chunked(
		&mut from,
		&mut out,
		trailers.as_bytes(),
		None,
		Some(64),
		None,
		None,
	)
	.await;
	assert_eq!(got, Err(BodyError::SectionTooLarge));
}

#[tokio::test]
async fn a_trailer_section_with_more_lines_than_the_header_limit_is_refused() {
	let bytes = b"0\r\nA: 1\r\nB: 2\r\nC: 3\r\n\r\n";
	let mut from: &[u8] = &[];
	let mut out = Vec::new();
	let got = copy_chunked(&mut from, &mut out, bytes, None, None, Some(2), None).await;
	assert_eq!(got, Err(BodyError::SectionTooLarge));
	let mut from: &[u8] = &[];
	let mut out = Vec::new();
	let got = copy_chunked(&mut from, &mut out, bytes, None, None, Some(3), None).await;
	assert_eq!(got, Ok(()));
}

#[tokio::test]
async fn a_chunked_body_split_across_reads_is_joined() {
	let mut from: &[u8] = b"cd\r\n0\r\n\r\n";
	let mut out = Vec::new();
	let got = copy_chunked(&mut from, &mut out, b"4\r\nab", None, Some(64), None, None).await;
	assert_eq!((got, out), (Ok(()), b"4\r\nabcd\r\n0\r\n\r\n".to_vec()));
}

#[tokio::test]
async fn a_size_line_split_across_reads_is_joined() {
	let mut from: &[u8] = b"\r\na\r\n0\r\n\r\n";
	let mut out = Vec::new();
	let got = copy_chunked(&mut from, &mut out, b"1", None, Some(64), None, None).await;
	assert_eq!((got, out), (Ok(()), b"1\r\na\r\n0\r\n\r\n".to_vec()));
}

#[tokio::test]
async fn copy_rest_writes_what_is_left_and_ends_at_eof() {
	let mut from: &[u8] = b"cd";
	let mut out = Vec::new();
	let got = copy_rest(&mut from, &mut out, b"ab", None).await;
	assert_eq!((got, out), (Ok(()), b"abcd".to_vec()));
}

#[tokio::test(start_paused = true)]
async fn copy_rest_stalls_when_the_source_goes_silent() {
	let (_kept, mut from) = duplex(64);
	let mut out = Vec::new();
	let got = copy_rest(&mut from, &mut out, b"ab", Some(Duration::from_secs(1))).await;
	assert_eq!(got, Err(BodyError::Stalled));
}

#[tokio::test(start_paused = true)]
async fn copy_chunked_stalls_mid_body_and_keeps_what_it_wrote() {
	let (_kept, mut from) = duplex(64);
	let mut out = Vec::new();
	let got = copy_chunked(
		&mut from,
		&mut out,
		b"4\r\nab",
		None,
		Some(64),
		None,
		Some(Duration::from_secs(1)),
	)
	.await;
	assert_eq!((got, out), (Err(BodyError::Stalled), b"4\r\nab".to_vec()));
}

#[tokio::test]
async fn a_closed_client_side_is_a_sink_failure_not_a_source_failure() {
	let (mut to, peer) = duplex(8);
	drop(peer);
	let mut from: &[u8] = b"abcd";
	let got = copy_length(&mut from, &mut to, b"", 4, None).await;
	assert_eq!(got, Err(BodyError::Sink));
}

#[tokio::test]
async fn an_empty_trailer_name_is_malformed_and_nothing_is_written() {
	let (got, out) = chunked(b"0\r\n: x\r\n\r\n", None).await;
	assert_eq!((got, out.is_empty()), (Err(BodyError::Malformed), true));
}

#[tokio::test]
async fn a_trailer_section_without_a_budget_is_capped_by_the_hard_cap() {
	let line = vec![b'a'; HEAD_CAP + 16];
	let mut from: &[u8] = &line;
	let mut out = Vec::new();
	let got = copy_chunked(&mut from, &mut out, b"0\r\nT: ", None, None, None, None).await;
	assert_eq!(got, Err(BodyError::SectionTooLarge));
}

#[tokio::test]
async fn a_chunk_whose_data_looks_like_the_end_does_not_end_the_body() {
	let input = b"5\r\n0\r\n\r\n\r\n0\r\n\r\n";
	let (got, out) = chunked(input, None).await;
	assert_eq!((got, out), (Ok(()), input.to_vec()));
}

#[tokio::test]
async fn every_trailer_length_around_the_budget_is_judged_without_wrapping() {
	for budget in 8..=60usize {
		for (len, accepted) in [(budget - 4, true), (budget - 3, false)] {
			let bytes = format!("0\r\nT:{}\r\n\r\n", "x".repeat(len - 2));
			let mut from: &[u8] = &[];
			let mut out = Vec::new();
			let got = copy_chunked(
				&mut from,
				&mut out,
				bytes.as_bytes(),
				None,
				Some(budget),
				None,
				None,
			)
			.await;
			assert_eq!(got.is_ok(), accepted, "budget {budget}, line {len}");
			if !accepted {
				assert!(
					matches!(got, Err(BodyError::SectionTooLarge)),
					"budget {budget}, line {len}"
				);
			}
		}
	}
}
