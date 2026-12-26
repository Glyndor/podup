use super::{parse_stamp, Stamp, Timeline};

#[test]
fn a_utc_stamp_reads_as_seconds_and_nanoseconds() {
	assert_eq!(
		parse_stamp(b"2024-01-01T00:00:00Z"),
		Some((1_704_067_200, 0))
	);
	assert_eq!(
		parse_stamp(b"2024-01-01T00:00:00.5Z"),
		Some((1_704_067_200, 500_000_000))
	);
	assert_eq!(
		parse_stamp(b"2024-01-01T00:00:00.123456789Z"),
		Some((1_704_067_200, 123_456_789))
	);
}

#[test]
fn an_offset_is_taken_into_account() {
	assert_eq!(
		parse_stamp(b"2024-01-01T01:00:00+01:00"),
		Some((1_704_067_200, 0))
	);
	assert_eq!(
		parse_stamp(b"2023-12-31T19:00:00-05:00"),
		Some((1_704_067_200, 0))
	);
}

/// A day the month does not have is not a time, and February 29 is one only in
/// a leap year: 2100 is not one, 2000 is.
#[test]
fn a_day_the_month_does_not_have_is_not_read() {
	for text in [
		&b"2024-02-31T10:00:00Z"[..],
		b"2023-02-29T10:00:00Z",
		b"2100-02-29T10:00:00Z",
		b"2024-04-31T10:00:00Z",
	] {
		assert_eq!(parse_stamp(text), None, "{}", String::from_utf8_lossy(text));
	}
	assert!(parse_stamp(b"2024-02-29T10:00:00Z").is_some());
	assert!(parse_stamp(b"2000-02-29T10:00:00Z").is_some());
	assert!(parse_stamp(b"2024-04-30T10:00:00Z").is_some());
}

#[test]
fn the_days_before_the_epoch_count_back_from_it() {
	assert_eq!(parse_stamp(b"1970-01-01T00:00:00Z"), Some((0, 0)));
	assert_eq!(parse_stamp(b"1969-12-31T23:59:59Z"), Some((-1, 0)));
}

#[test]
fn text_that_is_not_a_stamp_is_not_read() {
	let texts: [&[u8]; 7] = [
		b"hello world",
		b"2024-01-01 00:00:00Z",
		b"2024-01-01T00:00:00",
		b"2024-13-01T00:00:00Z",
		b"2024-01-01T24:00:00Z",
		b"2024-01-01T00:00:00.1234567890Z",
		b"2024-01-01T00:00:00+0100",
	];
	for text in texts {
		assert_eq!(parse_stamp(text), None, "{}", String::from_utf8_lossy(text));
	}
}

/// Feed `chunks` on one channel and finish it, returning everything printed.
fn printed(timeline: &mut Timeline, chunks: &[&[u8]]) -> Vec<u8> {
	let mut out = Vec::new();
	for chunk in chunks {
		out.extend(timeline.feed(0, chunk));
	}
	out.extend(timeline.finish(0));
	out
}

#[test]
fn the_time_is_taken_off_each_line_unless_it_is_kept() {
	let input: &[u8] = b"2024-01-01T00:00:01Z one\n2024-01-01T00:00:02Z two\n";
	assert_eq!(
		printed(&mut Timeline::new(false), &[input]),
		b"one\ntwo\n".to_vec()
	);
	assert_eq!(printed(&mut Timeline::new(true), &[input]), input.to_vec());
}

#[test]
fn a_line_split_across_chunks_is_printed_whole() {
	let got = printed(
		&mut Timeline::new(false),
		&[b"2024-01-01T00:00:01Z on", b"e\n2024-01-01T00:00:02Z two"],
	);
	assert_eq!(got, b"one\ntwo".to_vec());
}

#[test]
fn lines_at_or_before_the_last_printed_one_are_dropped() {
	let mut timeline = Timeline::new(false);
	timeline.skip_through = Some((1_704_067_201, 0));
	let got = printed(
		&mut timeline,
		&[b"2024-01-01T00:00:01Z one\n2024-01-01T00:00:02Z two\n"],
	);
	assert_eq!(got, b"two\n".to_vec());
}

#[test]
fn a_dropped_line_split_across_chunks_drops_its_rest() {
	let mut timeline = Timeline::new(false);
	timeline.skip_through = Some((1_704_067_201, 0));
	let got = printed(
		&mut timeline,
		&[b"2024-01-01T00:00:01Z o", b"ne\n2024-01-01T00:00:02Z two\n"],
	);
	assert_eq!(got, b"two\n".to_vec());
}

#[test]
fn the_last_line_printed_is_remembered_with_its_time() {
	let mut timeline = Timeline::new(false);
	let _ = printed(
		&mut timeline,
		&[b"2024-01-01T00:00:01Z one\n2024-01-01T00:00:02Z two\n"],
	);
	assert_eq!(
		timeline.last,
		Some(Stamp {
			instant: (1_704_067_202, 0),
			text: "2024-01-01T00:00:02Z".to_string(),
		})
	);
}

#[test]
fn a_line_without_a_time_is_printed_as_it_is() {
	assert_eq!(
		printed(&mut Timeline::new(false), &[b"plain\n"]),
		b"plain\n".to_vec()
	);
}

#[test]
fn an_over_long_line_loses_only_its_time() {
	let mut first = b"2024-01-01T00:00:01Z ".to_vec();
	first.extend(std::iter::repeat_n(b'a', 70_000));
	let mut expected = vec![b'a'; 70_000];
	expected.extend_from_slice(b"\ntwo\n");
	let got = printed(
		&mut Timeline::new(false),
		&[&first, b"\n2024-01-01T00:00:02Z two\n"],
	);
	assert_eq!(got, expected);
}

/// Two lines sharing the instant a resumed stream starts at: the one printed
/// before is dropped when the stream sends it again, the other is printed.
#[test]
fn a_line_at_the_resume_instant_that_was_not_printed_is_printed() {
	let mut timeline = Timeline::new(false);
	let _ = printed(&mut timeline, &[b"2024-01-01T00:00:02Z b\n"]);
	timeline.resume_from_last();
	let got = printed(
		&mut timeline,
		&[b"2024-01-01T00:00:02Z b\n2024-01-01T00:00:02Z c\n"],
	);
	assert_eq!(got, b"c\n".to_vec());
}

/// A line dropped as already printed, longer than one line's limit and split
/// over several chunks, leaves nothing of itself in the output; the next line
/// comes whole.
#[test]
fn a_dropped_over_long_line_split_across_chunks_leaves_nothing_of_itself() {
	let mut timeline = Timeline::new(false);
	timeline.skip_through = Some((1_704_067_201, 0));
	let mut first = b"2024-01-01T00:00:01Z ".to_vec();
	first.extend(std::iter::repeat_n(b'a', 70_000));
	let mut rest = std::iter::repeat_n(b'a', 70_000).collect::<Vec<u8>>();
	rest.extend_from_slice(b"\n");
	let got = printed(
		&mut timeline,
		&[&first, &rest, b"2024-01-01T00:00:02Z two\n"],
	);
	assert_eq!(got, b"two\n".to_vec());
}

#[test]
fn a_fraction_of_more_than_nine_digits_is_not_read() {
	assert_eq!(parse_stamp(b"2024-01-01T10:00:00.1234567890Z"), None);
}

#[test]
fn a_stamp_with_a_fraction_and_an_offset_keeps_both() {
	assert_eq!(
		parse_stamp(b"2024-01-01T01:00:00.5+01:00"),
		Some((1_704_067_200, 500_000_000))
	);
}

#[test]
fn a_blank_line_is_printed_as_a_blank_line() {
	let mut timeline = Timeline::new(false);
	assert_eq!(timeline.feed(0, b"\n"), b"\n".to_vec());
}

#[test]
fn an_older_line_on_the_other_channel_does_not_move_the_resume_bound() {
	let mut timeline = Timeline::new(false);
	timeline.feed(0, b"2024-01-01T00:00:05Z new\n");
	timeline.feed(1, b"2024-01-01T00:00:01Z old\n");
	assert_eq!(
		timeline.last,
		Some(Stamp {
			instant: (1_704_067_205, 0),
			text: "2024-01-01T00:00:05Z".to_string(),
		})
	);
	assert_eq!(timeline.printed_at_last, 1);
}
