//! Reader tests for `--tail`: which refusals it keeps, the notice that says how
//! many it left out, and the values it refuses before any request.

use super::tests::{denied, entry, fake, project, read, requests, LISTENING, UNTIMED};
use super::*;
use crate::engine::fake_podman::FakePodman;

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
async fn all_with_follow_is_refused_before_any_request() {
	let fake = fake(&[], vec![]);
	let opts = LogsOptions::new(true, Some("all".to_string()), None, None, false);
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

/// A web proxy whose log is `log`, and no other proxy.
fn web_log(log: String) -> FakePodman {
	fake(&[entry("web-egress", "running")], vec![("web-egress", log)])
}

#[tokio::test]
async fn a_failed_connection_counts_toward_the_tail_like_a_refusal() {
	let failed = r#"{"v":1,"time":150,"event":"connect","host":"b.example","port":443,"verdict":"failed","reason":"connect_timeout"}"#;
	let log = format!("{LISTENING}{}{failed}\n", denied(100));
	let (out, result) = read(&web_log(log.clone()), &project(""), &["web"], tailed("0")).await;
	result.unwrap();
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(
		out[0].contains(r#""detail":"2 older records not shown"#),
		"{out:?}"
	);
	let (out, _) = read(&web_log(log), &project(""), &["web"], tailed("1")).await;
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(
		out[0].contains(r#""detail":"1 older records not shown"#),
		"{out:?}"
	);
	assert!(
		out[1].contains(r#""event":"egress_failed","time":150"#),
		"{out:?}"
	);
	// A forward that failed is cut the same way.
	let forward = r#"{"v":1,"time":10,"event":"forward","host":"db.example.org","port":5432,"verdict":"failed","reason":"connect_timeout"}"#;
	let log = format!("{LISTENING}{forward}\n{}", denied(20));
	let (out, _) = read(&web_log(log), &project(""), &["web"], tailed("1")).await;
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(out[0].contains("1 older records not shown"), "{out:?}");
	assert!(
		out[1].contains(r#""time":20"#) && out[1].contains("egress_denied"),
		"{out:?}"
	);
}

#[tokio::test]
async fn a_cut_takes_the_oldest_refusals_of_every_service() {
	let fake = fake(
		&[
			entry("web-egress", "running"),
			entry("api-egress", "running"),
		],
		vec![
			(
				"web-egress",
				format!("{LISTENING}{}{}", denied(100), denied(300)),
			),
			("api-egress", format!("{LISTENING}{}", denied(200))),
		],
	);
	let (out, result) = read(&fake, &project(""), &[], tailed("1")).await;
	result.unwrap();
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(
		out[0].contains(r#""detail":"2 older records not shown"#),
		"{out:?}"
	);
	assert!(
		out[1].contains(r#""time":300,"project":"proj","service":"web""#),
		"{out:?}"
	);
}

#[tokio::test]
async fn the_cut_notice_belongs_to_no_service_and_counts_its_lines() {
	let log = format!("{LISTENING}{}{}", denied(100), denied(200));
	let (out, result) = read(&web_log(log), &project(""), &["web"], tailed("0")).await;
	result.unwrap();
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(out[0].contains(r#""service":"","#), "{out:?}");
	assert!(
		out[0].contains(r#""reason":"older_records_not_shown""#),
		"{out:?}"
	);
	assert!(out[0].ends_with(r#""lines":2}"#), "{out:?}");
}

#[tokio::test]
async fn a_proxy_with_no_container_is_not_counted_toward_the_tail() {
	let fake = fake(
		&[entry("api-egress", "running")],
		vec![(
			"api-egress",
			format!("{LISTENING}{}{}", denied(100), denied(200)),
		)],
	);
	let (out, result) = read(&fake, &project(""), &[], tailed("1")).await;
	result.unwrap();
	assert_eq!(out.len(), 3, "{out:?}");
	assert!(
		out[0].contains(r#""service":"web","reason":"proxy_missing""#),
		"{out:?}"
	);
	assert!(out[1].contains("1 older records not shown"), "{out:?}");
	assert!(
		out[2].contains(r#""time":200,"project":"proj","service":"api""#),
		"{out:?}"
	);
}

#[tokio::test]
async fn a_cut_tail_spans_the_containers_of_one_service() {
	let second = entry("web-egress", "running")
		.replace("id-web-egress", "id-web-egress-2")
		.replace("/proj-web-egress-1", "/proj-web-egress-2");
	let fake = fake(
		&[entry("web-egress", "running"), second],
		vec![
			("web-egress", format!("{LISTENING}{}", denied(100))),
			("web-egress-2", format!("{LISTENING}{}", denied(200))),
		],
	);
	let (out, result) = read(&fake, &project(""), &["web"], tailed("1")).await;
	result.unwrap();
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(out[0].contains("1 older records not shown"), "{out:?}");
	assert!(out[1].contains(r#""time":200"#), "{out:?}");
}

#[tokio::test]
async fn the_table_shows_the_cut_notice_and_then_the_kept_refusal() {
	let fake = web_log(format!("{LISTENING}{}{}", denied(100), denied(200)));
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let opts = LogsOptions::new(false, Some("1".to_string()), None, None, false);
	let mut table = Vec::new();
	engine
		.egress_report(
			&project(""),
			&[],
			&["web".to_string()],
			false,
			opts,
			&mut table,
		)
		.await
		.unwrap();
	let table = String::from_utf8(table).unwrap();
	assert_eq!(table.lines().count(), 3, "{table}");
	let notice = table.lines().nth(1).unwrap();
	assert!(notice.contains("egress_gap"), "{table}");
	assert!(
		notice.contains("1 older records not shown; use --tail to change it"),
		"{table}"
	);
	assert!(
		table.lines().nth(2).unwrap().contains("egress_denied"),
		"{table}"
	);
}
