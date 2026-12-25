//! Reader tests for `--tail`: which refusals it keeps, the notice that says how
//! many it left out, and the values it refuses before any request.

use super::tests::{denied, entry, fake, project, read, requests, LISTENING, UNTIMED};
use super::*;

/// Bounded read options that keep the last `tail` records.
fn tailed(tail: &str) -> LogsOptions {
	LogsOptions::new(false, Some(tail.to_string()), None, None, false)
}

#[tokio::test]
async fn tail_keeps_the_last_records_after_they_are_ordered() {
	// Time order is api at 100, then web at 200.
	let proxies = || {
		fake(
			&[
				entry("web-egress", "running"),
				entry("api-egress", "running"),
			],
			vec![
				("web-egress", format!("{LISTENING}{}", denied(200))),
				("api-egress", format!("{LISTENING}{}", denied(100))),
			],
		)
	};
	// `cut:N` is the notice that says N older refusals were left out.
	for (tail, kept) in [
		("0", vec!["cut:2"]),
		("1", vec!["cut:1", "web-200"]),
		("2", vec!["api-100", "web-200"]),
		("5", vec!["api-100", "web-200"]),
		("all", vec!["api-100", "web-200"]),
	] {
		let fake = proxies();
		let (out, result) = read(&fake, &project(""), &[], tailed(tail)).await;
		result.unwrap();
		assert_eq!(out.len(), kept.len(), "tail {tail}: {out:?}");
		for (line, want) in out.iter().zip(kept) {
			let ok = if let Some(n) = want.strip_prefix("cut:") {
				line.contains(r#""reason":"older_records_not_shown""#)
					&& line.contains(&format!(
						r#""detail":"{n} older records not shown; use --tail to change it""#
					))
			} else if want == "web-200" {
				line.contains(r#""time":200,"project":"proj","service":"web""#)
			} else {
				line.contains(r#""time":100,"project":"proj","service":"api""#)
			};
			assert!(ok, "tail {tail}: {out:?}");
		}
	}
}

#[tokio::test]
async fn tail_with_follow_is_refused_before_any_request() {
	let fake = fake(&[], vec![]);
	let opts = LogsOptions::new(true, Some("2".to_string()), None, None, false);
	let (out, result) = read(&fake, &project(""), &["web"], opts).await;
	let message = result.unwrap_err().to_string();
	assert!(
		message.contains("--tail cannot be used with --follow"),
		"{message}"
	);
	assert!(out.is_empty() && requests(&fake).is_empty());
}

#[tokio::test]
async fn notices_are_kept_and_do_not_count_toward_the_tail() {
	let fake = fake(
		&[entry("web-egress", "running")],
		vec![(
			"web-egress",
			format!("{LISTENING}{}{}{UNTIMED}", denied(100), denied(200)),
		)],
	);
	let (out, result) = read(&fake, &project(""), &["web"], tailed("1")).await;
	result.unwrap();
	assert_eq!(out.len(), 3, "{out:?}");
	assert!(
		out[0].contains("older_records_not_shown") && out[0].contains("1 older records"),
		"{out:?}"
	);
	assert!(out[1].contains(r#""time":200"#), "{out:?}");
	assert!(out[2].contains("malformed_line"), "{out:?}");
}

#[tokio::test]
async fn a_report_of_notices_alone_announces_no_cut() {
	let fake = fake(
		&[entry("web-egress", "running")],
		vec![("web-egress", format!("{LISTENING}{UNTIMED}"))],
	);
	let (out, result) = read(&fake, &project(""), &["web"], tailed("0")).await;
	result.unwrap();
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(out[0].contains("malformed_line"), "{out:?}");
}

#[tokio::test]
async fn an_unusable_tail_is_refused_before_any_request_and_names_the_value() {
	for value in ["abc", "-1", "", "18446744073709551616"] {
		let fake = fake(&[entry("web-egress", "running")], vec![]);
		let (out, result) = read(&fake, &project(""), &[], tailed(value)).await;
		let message = result.unwrap_err().to_string();
		assert!(
			message.contains("invalid --tail value"),
			"{value:?}: {message}"
		);
		assert!(
			message.contains(&format!("{value:?}")),
			"{value:?}: {message}"
		);
		assert!(out.is_empty() && requests(&fake).is_empty(), "{value:?}");
	}
}
