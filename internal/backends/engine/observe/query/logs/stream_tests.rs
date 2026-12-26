use super::{log_query, log_query_with, stream_broke_mid_output};
use crate::engine::query::LogsOptions;

#[test]
fn log_query_defaults_to_stdout_stderr_no_follow() {
	let q = log_query(&LogsOptions::default());
	assert_eq!(q, "stdout=true&stderr=true&follow=false&timestamps=false");
}

#[test]
fn log_query_includes_set_options() {
	let q = log_query(&LogsOptions {
		follow: true,
		tail: Some("20".into()),
		since: Some("10m".into()),
		until: Some("2024-01-01T00:00:00".into()),
		timestamps: true,
		index: None,
	});
	assert!(q.contains("follow=true"));
	assert!(q.contains("timestamps=true"));
	assert!(q.contains("&tail=20"));
	// A relative `since` goes out as the Unix time ten minutes back.
	let since = query_value(&q, "since").expect("since is sent");
	assert!(since.parse::<i64>().is_ok(), "{since}");
	// `:` is percent-encoded in the query value.
	assert!(q.contains("&until=2024-01-01T00%3A00%3A00"));
}

/// The value of `key` in a query string, if it is present.
fn query_value<'a>(q: &'a str, key: &str) -> Option<&'a str> {
	q.split('&')
		.find_map(|pair| pair.strip_prefix(key)?.strip_prefix('='))
}

/// `logs --until 10m` means ten minutes ago. libpod reads a bare duration as
/// that far after now, so the value has to be the Unix time ten minutes back.
#[test]
fn log_query_sends_a_relative_until_as_a_time_in_the_past() {
	let now = || {
		std::time::SystemTime::now()
			.duration_since(std::time::UNIX_EPOCH)
			.expect("after the epoch")
			.as_secs() as i64
	};
	let before = now();
	let q = log_query(&LogsOptions {
		until: Some("10m".into()),
		..LogsOptions::default()
	});
	let after = now();
	let until: i64 = query_value(&q, "until")
		.and_then(|v| v.parse().ok())
		.unwrap_or_else(|| panic!("until must be a Unix time, got {q:?}"));
	assert!((before - 600..=after - 600).contains(&until), "{q:?}");
}

// ---------------------------------------------------------------------------
// #1104: telling a finished log stream from a broken one
// ---------------------------------------------------------------------------

#[test]
fn a_stream_ending_while_the_container_runs_is_a_break() {
	// The container outlived its own log stream, so output was truncated.
	assert!(stream_broke_mid_output(Some(true)));
}

#[test]
fn a_stream_ending_after_the_container_stopped_is_clean() {
	// The stream is supposed to end here; libpod just did not get to say so.
	assert!(!stream_broke_mid_output(Some(false)));
}

#[test]
fn an_unreadable_state_counts_as_a_break() {
	// The rule that is easy to get backwards, and the one that matters most: the
	// severed connection that ends the stream is usually the same one the
	// re-check needs, so reading "could not tell" as a clean end turns every
	// transport failure back into exit 0. Measured: the permissive version
	// reported a still-running container as stopped when the socket restarted
	// under an attached `logs -f`.
	assert!(stream_broke_mid_output(None));
}

#[test]
fn the_timestamps_argument_wins_over_the_options_in_either_direction() {
	let off = LogsOptions {
		timestamps: false,
		..LogsOptions::default()
	};
	assert!(log_query_with(&off, true).contains("timestamps=true"));
	let on = LogsOptions {
		timestamps: true,
		..LogsOptions::default()
	};
	assert!(log_query_with(&on, false).contains("timestamps=false"));
}

#[test]
fn a_relative_since_is_sent_as_the_unix_time_ten_minutes_back() {
	let now = || {
		i64::try_from(
			std::time::SystemTime::now()
				.duration_since(std::time::UNIX_EPOCH)
				.expect("after the epoch")
				.as_secs(),
		)
		.expect("a Unix time fits")
	};
	let before = now();
	let q = log_query(&LogsOptions {
		since: Some("10m".into()),
		..LogsOptions::default()
	});
	let after = now();
	let since: i64 = query_value(&q, "since")
		.expect("since is sent")
		.parse()
		.expect("a Unix time");
	assert!(
		(before - 601..=after - 599).contains(&since),
		"{since} is not ten minutes before now: {q}"
	);
}
