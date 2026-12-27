use super::{absolute_bound, absolute_since, now_unix};

/// `now` read before and after the call, so a value computed in between falls
/// inside the window whatever the second it was taken in.
fn around(call: impl FnOnce() -> String) -> (i64, String, i64) {
	let before = now_unix();
	let out = call();
	(before, out, now_unix())
}

#[test]
fn a_relative_duration_becomes_the_unix_time_that_far_before_now() {
	for (value, secs) in [("10m", 600), ("1h30m", 5400), ("90s", 90), ("1.5h", 5400)] {
		let (before, out, after) = around(|| absolute_bound(value));
		let at: i64 = out
			.parse()
			.unwrap_or_else(|_| panic!("{value:?} must become a Unix time, got {out:?}"));
		assert!(
			(before - secs..=after - secs).contains(&at),
			"{value:?} -> {out:?} is not {secs}s before now"
		);
	}
}

#[test]
fn a_value_that_is_not_a_relative_duration_goes_out_as_typed() {
	for value in [
		"-1h",
		"-30m",
		"1700000000",
		"1700000000.5",
		"2026-01-01T00:00:00Z",
		"2026-01-01T00:00:00-05:00",
		"1h2",
		"abc",
		"",
	] {
		assert_eq!(absolute_bound(value), value, "{value:?}");
	}
}

/// A duration too long to count in seconds reaches back past every line, so it
/// goes out as the epoch; text that only looks like one goes out as typed.
#[test]
fn a_duration_too_long_to_count_in_seconds_reaches_back_to_the_epoch() {
	assert_eq!(absolute_bound("99999999999999999999h"), "0");
	assert_eq!(absolute_bound("1x5m"), "1x5m");
}

/// A fraction of a second rounds the `since` up to the next whole second, so a
/// line inside the asked window is not lost; the `until` rounds down, so it
/// leaves out nothing that was asked for.
#[test]
fn a_fraction_of_a_second_rounds_since_up_and_until_down() {
	for (value, since_secs, until_secs) in [
		("500ms", 1, 0),
		("1500ms", 2, 1),
		("1.5s", 2, 1),
		("0s", 0, 0),
	] {
		let (before, out, after) = around(|| absolute_since(value));
		let at: i64 = out
			.parse()
			.unwrap_or_else(|_| panic!("{value:?} must become a Unix time, got {out:?}"));
		assert!(
			(before - since_secs..=after - since_secs).contains(&at),
			"since {value:?} -> {out:?} is not {since_secs}s before now"
		);
		let (before, out, after) = around(|| absolute_bound(value));
		let at: i64 = out
			.parse()
			.unwrap_or_else(|_| panic!("{value:?} must become a Unix time, got {out:?}"));
		assert!(
			(before - until_secs..=after - until_secs).contains(&at),
			"until {value:?} -> {out:?} is not {until_secs}s before now"
		);
	}
}

/// A duration that counts in seconds but reaches back before the epoch goes out
/// as the epoch too, never as a negative time.
#[test]
fn a_duration_reaching_before_the_epoch_goes_out_as_the_epoch() {
	assert_eq!(absolute_bound("1000000000000s"), "0");
	assert_eq!(absolute_since("1000000000000s"), "0");
}

/// A microsecond duration is a fraction of a second: `until` rounds it down to now,
/// and `since` rounds it up to a second back.
#[test]
fn a_microsecond_duration_is_a_fraction_of_a_second() {
	let (before, out, after) = around(|| absolute_bound("500\u{b5}s"));
	let at: i64 = out
		.parse()
		.unwrap_or_else(|_| panic!("until 500us must become a Unix time, got {out:?}"));
	assert!(
		(before..=after).contains(&at),
		"until 500us -> {out:?} is not now"
	);
	let (before, out, after) = around(|| absolute_since("500\u{b5}s"));
	let at: i64 = out
		.parse()
		.unwrap_or_else(|_| panic!("since 500us must become a Unix time, got {out:?}"));
	assert!(
		(before - 1..=after - 1).contains(&at),
		"since 500us -> {out:?} is not a second before now"
	);
}
