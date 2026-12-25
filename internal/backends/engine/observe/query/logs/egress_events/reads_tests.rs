//! Reader tests for the order of a bounded read, `--tail`, the container a log
//! is asked for by, what a proxy wrote on its standard error, and the report
//! the public entry point writes.

use std::sync::atomic::{AtomicUsize, Ordering};

use serde_json::Value;

use super::tests::{
	all, denied, entry, fake, frames, frames_of, project, read, requests, window, LISTENING,
	UNTIMED,
};
use super::*;
use crate::engine::fake_podman::{self, FakeReply};

#[tokio::test]
async fn services_with_equal_times_sort_by_service_then_by_position_in_their_logs() {
	let fake = fake(
		&[
			entry("web-egress", "running"),
			entry("api-egress", "running"),
		],
		vec![
			(
				"web-egress",
				format!(
					"{LISTENING}{{\"v\":1,\"time\":100,\"event\":\"dropped\",\"lines\":2}}\n{}",
					denied(100)
				),
			),
			("api-egress", format!("{LISTENING}{}", denied(100))),
		],
	);
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 3, "{out:?}");
	assert!(out[0].contains(r#""service":"api","host""#), "{out:?}");
	assert!(
		out[1].contains("lines_dropped") && out[1].contains(r#""service":"web""#),
		"{out:?}"
	);
	assert!(
		out[2].contains("egress_denied") && out[2].contains(r#""service":"web""#),
		"{out:?}"
	);
}

#[tokio::test]
async fn skewed_times_sort_by_time_whatever_the_file_and_the_service() {
	let fake = fake(
		&[
			entry("web-egress", "running"),
			entry("api-egress", "running"),
		],
		vec![
			(
				"web-egress",
				format!("{LISTENING}{}{}", denied(300), denied(120)),
			),
			("api-egress", format!("{LISTENING}{}", denied(200))),
		],
	);
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	result.unwrap();
	let times: Vec<&str> = out
		.iter()
		.map(|line| {
			if line.contains(r#""time":120"#) {
				"120"
			} else if line.contains(r#""time":200"#) {
				"200"
			} else {
				"300"
			}
		})
		.collect();
	assert_eq!(times, ["120", "200", "300"], "{out:?}");
}

#[tokio::test]
async fn a_line_with_no_time_sorts_after_the_last_timed_line_of_its_service() {
	// The web log holds a line with no time, which is malformed and so untimed.
	let untimed = "{\"v\":1,\"event\":\"connect\",\"host\":\"a\",\"port\":1,\"verdict\":\"denied\",\"reason\":\"rule\"}\n";
	let fake = fake(
		&[
			entry("web-egress", "running"),
			entry("api-egress", "running"),
		],
		vec![
			("web-egress", format!("{LISTENING}{}{untimed}", denied(200))),
			("api-egress", format!("{LISTENING}{}", denied(300))),
		],
	);
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 3, "{out:?}");
	assert!(
		out[0].contains(r#""time":200"#) && out[0].contains(r#""service":"web""#),
		"{out:?}"
	);
	assert!(
		out[1].contains("malformed_line") && out[1].contains(r#""service":"web""#),
		"{out:?}"
	);
	assert!(
		out[2].contains(r#""time":300"#) && out[2].contains(r#""service":"api""#),
		"{out:?}"
	);
}

#[tokio::test]
async fn the_log_is_asked_for_by_the_id_the_listing_gave_not_by_a_name_that_was_reused() {
	let listing = format!("[{}]", entry("web-egress", "running"));
	let fake = fake_podman::start(move |_, target| {
		if target.contains("/containers/json") {
			(200, listing.clone())
		} else if target.contains("/containers/id-web-egress/logs") {
			(200, frames(&format!("{LISTENING}{}", denied(5))))
		} else if target.contains("/containers/proj-web-egress-1/logs") {
			// A container recreated under the same name since the listing.
			(200, frames(&format!("{LISTENING}{}", denied(77))))
		} else {
			(404, r#"{"message":"no such container"}"#.to_string())
		}
	});
	let (out, result) = read(&fake, &project(""), &["web"], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(out[0].contains(r#""time":5"#), "{out:?}");
	let paths = requests(&fake);
	assert!(
		paths
			.iter()
			.any(|r| r.contains("/containers/id-web-egress/logs")),
		"{paths:?}"
	);
	assert!(
		!paths
			.iter()
			.any(|r| r.contains("/containers/proj-web-egress-1/logs")),
		"{paths:?}"
	);
}

#[tokio::test]
async fn a_proxy_that_failed_to_start_leaves_its_error_in_the_report() {
	let listing = format!("[{}]", entry("web-egress", "exited"));
	let log = frames_of(
		'\u{2}',
		"podup-egress: cannot read the rules file: no such file\n",
	);
	let fake = fake_podman::start(move |_, target| {
		if target.contains("/containers/json") {
			(200, listing.clone())
		} else {
			(200, log.clone())
		}
	});
	let (out, result) = read(&fake, &project(""), &["web"], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(out[0].contains("proxy_not_running"), "{out:?}");
	assert!(
		out[1].contains(r#""reason":"proxy_error""#)
			&& out[1]
				.contains(r#""detail":"podup-egress: cannot read the rules file: no such file""#),
		"{out:?}"
	);
}

#[tokio::test]
async fn the_report_has_one_header_before_its_records_and_none_without_any() {
	let shown = fake(
		&[entry("web-egress", "running")],
		vec![("web-egress", format!("{LISTENING}{}", denied(5)))],
	);
	let engine = Engine::with_base_dir(shown.client(), "proj".into(), std::env::temp_dir());
	let mut table = Vec::new();
	engine
		.egress_report(
			&project(""),
			&[],
			&["web".to_string()],
			false,
			all(),
			&mut table,
		)
		.await
		.unwrap();
	let table = String::from_utf8(table).unwrap();
	assert_eq!(table.matches("DETAIL").count(), 1, "{table}");
	assert_eq!(table.lines().count(), 2, "{table}");
	assert!(
		table.lines().nth(1).unwrap().contains("egress_denied"),
		"{table}"
	);

	let silent = fake(
		&[entry("web-egress", "running")],
		vec![("web-egress", LISTENING.to_string())],
	);
	let engine = Engine::with_base_dir(silent.client(), "proj".into(), std::env::temp_dir());
	let mut none = Vec::new();
	engine
		.egress_report(
			&project(""),
			&[],
			&["web".to_string()],
			false,
			all(),
			&mut none,
		)
		.await
		.unwrap();
	assert!(none.is_empty(), "{}", String::from_utf8_lossy(&none));
}

#[tokio::test]
async fn a_json_report_has_no_header_and_one_record_per_line() {
	let fake = fake(
		&[entry("web-egress", "running")],
		vec![("web-egress", format!("{LISTENING}{}", denied(5)))],
	);
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let mut json = Vec::new();
	engine
		.egress_report(
			&project(""),
			&[],
			&["web".to_string()],
			true,
			all(),
			&mut json,
		)
		.await
		.unwrap();
	let json = String::from_utf8(json).unwrap();
	assert!(!json.contains("TIME"), "{json}");
	assert_eq!(json.lines().count(), 1, "{json}");
	assert!(json.lines().all(|line| line.starts_with('{')), "{json}");
}

#[tokio::test]
async fn a_service_with_no_timed_record_sorts_after_every_timed_record() {
	let fake = fake(
		&[
			entry("web-egress", "running"),
			entry("api-egress", "running"),
		],
		vec![
			("web-egress", format!("{LISTENING}{UNTIMED}")),
			("api-egress", format!("{LISTENING}{}", denied(100))),
		],
	);
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(
		out[0].contains(r#""time":100,"project":"proj","service":"api""#),
		"{out:?}"
	);
	assert!(
		out[1].contains("malformed_line") && out[1].contains(r#""service":"web""#),
		"{out:?}"
	);
}

#[tokio::test]
async fn a_proxy_error_comes_after_the_refusals_of_its_proxy() {
	let listing = format!("[{}]", entry("web-egress", "running"));
	let body = format!(
		"{}{}",
		frames(&format!("{LISTENING}{}", denied(5))),
		frames_of('\u{2}', "boom\n")
	);
	let fake = fake_podman::start(move |_, target| {
		if target.contains("/containers/json") {
			(200, listing.clone())
		} else {
			(200, body.clone())
		}
	});
	let (out, result) = read(&fake, &project(""), &["web"], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(
		out[0].contains(r#""time":5"#) && out[0].contains("egress_denied"),
		"{out:?}"
	);
	assert!(out[1].contains(r#""reason":"proxy_error""#), "{out:?}");
}

#[tokio::test]
async fn a_followed_proxy_recreated_under_the_same_name_is_reported_as_stopped() {
	let first = format!("[{}]", entry("web-egress", "running"));
	// The same name, a new ID.
	let second = format!(
		"[{}]",
		entry("web-egress", "running").replace("id-web-egress", "id-web-egress-2")
	);
	let listings = AtomicUsize::new(0);
	let log = frames(&format!("{LISTENING}{}", denied(5)));
	let fake = fake_podman::start(move |_, target| {
		if target.contains("/containers/json") {
			let listed = listings.fetch_add(1, Ordering::SeqCst);
			(
				200,
				if listed == 0 {
					first.clone()
				} else {
					second.clone()
				},
			)
		} else {
			(200, log.clone())
		}
	});
	let (out, result) = read(&fake, &project(""), &["web"], window(true, None, None)).await;
	result.unwrap();
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(out[0].contains("egress_denied"), "{out:?}");
	assert!(out[1].contains("proxy_not_running"), "{out:?}");
	assert!(!out.concat().contains("stream_ended"), "{out:?}");
}

#[test]
fn records_at_the_same_time_sort_by_service_then_proxy_then_position() {
	let placed =
		|service: &str, proxy: usize, position: u64, time: Option<u64>, lines: u64| Placed {
			service: service.to_string(),
			proxy,
			position,
			record: Record::gap("demo", service, "lines_dropped", Some(lines), time),
		};
	let out = ordered(
		vec![
			placed("web", 1, 0, Some(5), 1),
			placed("web", 0, 0, Some(5), 2),
			placed("api", 2, 0, Some(5), 3),
			placed("web", 0, 1, None, 4),
		],
		"demo",
		None,
	);
	let lines: Vec<u64> = out
		.iter()
		.map(|r| {
			serde_json::from_str::<Value>(&r.json().unwrap()).unwrap()["lines"]
				.as_u64()
				.unwrap()
		})
		.collect();
	// api first by name; then web's proxy 0 at position 0, then its untimed line
	// (after the timed ones of its service), then web's proxy 1.
	assert_eq!(lines, [3, 2, 4, 1]);
}

#[test]
fn untimed_records_of_one_service_and_proxy_keep_their_log_order() {
	let placed = |position: u64, lines: u64| Placed {
		service: "web".to_string(),
		proxy: 0,
		position,
		record: Record::gap("demo", "web", "lines_dropped", Some(lines), None),
	};
	let out = ordered(vec![placed(1, 2), placed(0, 1)], "demo", None);
	let lines: Vec<u64> = out
		.iter()
		.map(|r| {
			serde_json::from_str::<Value>(&r.json().unwrap()).unwrap()["lines"]
				.as_u64()
				.unwrap()
		})
		.collect();
	assert_eq!(lines, [1, 2]);
}

/// A writer whose first write fails, counting the writes it receives.
struct Broken {
	writes: usize,
}

impl std::io::Write for Broken {
	fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
		self.writes += 1;
		Err(std::io::Error::other("disk full"))
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

#[tokio::test]
async fn a_writer_that_fails_ends_the_report_with_its_error() {
	let shown = fake(
		&[entry("web-egress", "running")],
		vec![(
			"web-egress",
			format!("{LISTENING}{}{}", denied(5), denied(6)),
		)],
	);
	let engine = Engine::with_base_dir(shown.client(), "proj".into(), std::env::temp_dir());
	let mut broken = Broken { writes: 0 };
	let err = engine
		.egress_report(
			&project(""),
			&[],
			&["web".to_string()],
			false,
			all(),
			&mut broken,
		)
		.await
		.unwrap_err();
	assert!(err.to_string().contains("disk full"), "{err}");
	assert_eq!(
		broken.writes, 1,
		"the report stops at the first failed write"
	);
}

#[tokio::test]
async fn a_cut_log_keeps_its_gap_in_its_own_services_place() {
	let listing = format!(
		"[{},{}]",
		entry("web-egress", "running"),
		entry("api-egress", "running")
	);
	let web = frames(&format!("{LISTENING}{}", denied(5)));
	let api = frames(&format!("{LISTENING}{}", denied(300)));
	let fake = fake_podman::start_replying(move |_, target| {
		if target.contains("/containers/json") {
			FakeReply::Body(200, listing.clone())
		} else if target.contains("/containers/id-web-egress/logs") {
			FakeReply::ChunkedTruncated(vec![web.clone()])
		} else {
			FakeReply::ChunkedEnd(vec![api.clone()])
		}
	});
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	assert!(
		matches!(result, Err(ComposeError::StreamTruncated(_))),
		"{result:?}"
	);
	assert_eq!(out.len(), 3, "{out:?}");
	assert!(out[0].contains(r#""time":5"#) && out[0].contains("egress_denied"));
	assert!(out[1].contains("stream_ended") && out[1].contains(r#""service":"web""#));
	assert!(out[2].contains(r#""time":300"#) && out[2].contains(r#""service":"api""#));
}

#[tokio::test]
async fn a_proxy_error_with_no_line_feed_follows_the_empty_history_gap() {
	let listing = format!("[{}]", entry("web-egress", "running"));
	let body = frames_of('\u{2}', "podup-egress: cannot read the rules file");
	let fake = fake_podman::start(move |_, target| {
		if target.contains("/containers/json") {
			(200, listing.clone())
		} else {
			(200, body.clone())
		}
	});
	let (out, result) = read(&fake, &project(""), &["web"], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(out[0].contains("history_truncated"), "{out:?}");
	assert!(
		out[1].contains(
			r#""reason":"proxy_error","detail":"podup-egress: cannot read the rules file""#
		),
		"{out:?}"
	);
}

#[tokio::test]
async fn the_containers_of_one_service_are_all_read_in_name_order() {
	let second = entry("web-egress", "running")
		.replace("id-web-egress", "id-web-egress-2")
		.replace("/proj-web-egress-1", "/proj-web-egress-2");
	let connect = |host: &str| {
		format!(
			"{LISTENING}{{\"v\":1,\"time\":100,\"event\":\"connect\",\"host\":\"{host}\",\"port\":443,\"verdict\":\"denied\",\"reason\":\"rule\"}}\n"
		)
	};
	let fake = fake(
		&[entry("web-egress", "exited"), second],
		vec![
			("web-egress", connect("one.example")),
			("web-egress-2", connect("two.example")),
		],
	);
	let (out, result) = read(&fake, &project(""), &["web"], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 3, "{out:?}");
	assert!(out[0].contains("proxy_not_running"), "{out:?}");
	assert!(out[1].contains("one.example"), "{out:?}");
	assert!(out[2].contains("two.example"), "{out:?}");
}

#[tokio::test]
async fn a_stopped_proxy_is_reported_before_the_records_of_every_proxy() {
	let fake = fake(
		&[
			entry("web-egress", "exited"),
			entry("api-egress", "running"),
		],
		vec![
			("web-egress", format!("{LISTENING}{}", denied(5))),
			("api-egress", format!("{LISTENING}{}", denied(100))),
		],
	);
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 3, "{out:?}");
	assert!(
		out[0].contains(r#""service":"web","reason":"proxy_not_running""#),
		"{out:?}"
	);
	assert!(out[1].contains(r#""time":5"#) && out[1].contains(r#""service":"web""#));
	assert!(out[2].contains(r#""time":100"#) && out[2].contains(r#""service":"api""#));
}
