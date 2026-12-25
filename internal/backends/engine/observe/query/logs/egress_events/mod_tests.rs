use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;
use crate::engine::fake_podman::{self, FakePodman, FakeReply};

pub(super) const LISTENING: &str = "{\"v\":1,\"time\":1,\"event\":\"listening\",\"doors\":1}\n";

pub(super) fn denied(time: u64) -> String {
	format!(
        "{{\"v\":1,\"time\":{time},\"event\":\"connect\",\"host\":\"b.example\",\"port\":443,\"verdict\":\"denied\",\"reason\":\"rule\"}}\n"
    )
}

/// `web` and `api` declare egress, `db` does not.
pub(super) fn project(web_extra: &str) -> ComposeFile {
	let yaml = format!(
        "services:\n  web:\n    image: alpine\n    networks: [inner]\n{web_extra}    x-podup-egress:\n      - host: a.example\n  api:\n    image: alpine\n    networks: [inner]\n    x-podup-egress:\n      - host: a.example\n  db:\n    image: alpine\n    networks: [inner]\nnetworks:\n  inner:\n    internal: true\n"
    );
	let mut file = crate::parse_str(&yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	crate::compose::egress::add_proxies(&mut file).unwrap();
	file
}

/// The listing entry of a proxy container: its ID is `id-<service>`.
pub(super) fn entry(service: &str, state: &str) -> String {
	format!(
		r#"{{"Id":"id-{service}","Names":["/proj-{service}-1"],"State":"{state}","Labels":{{"podup.project":"proj","podup.service":"{service}"}}}}"#
	)
}

/// The log as frames of one stream at most 100 bytes long, so lines are split
/// between frames and every length byte is ASCII. `stream` is `\u{1}` for
/// stdout and `\u{2}` for stderr.
pub(super) fn frames_of(stream: char, log: &str) -> String {
	log.as_bytes()
		.chunks(100)
		.map(|chunk| {
			format!(
				"{stream}\0\0\0\0\0\0{}{}",
				char::from(chunk.len() as u8),
				std::str::from_utf8(chunk).unwrap()
			)
		})
		.collect()
}

/// The log as stdout frames.
pub(super) fn frames(log: &str) -> String {
	frames_of('\u{1}', log)
}

pub(super) fn fake(containers: &[String], logs: Vec<(&'static str, String)>) -> FakePodman {
	let listing = format!("[{}]", containers.join(","));
	fake_podman::start(move |_, target| {
		if target.contains("/containers/json") {
			return (200, listing.clone());
		}
		let found = logs
			.iter()
			.find(|(name, _)| target.contains(&format!("/containers/id-{name}/logs")));
		match found {
			Some((_, log)) => (200, frames(log)),
			None => (404, r#"{"message":"no such container"}"#.to_string()),
		}
	})
}

pub(super) fn window(follow: bool, since: Option<&str>, until: Option<&str>) -> LogsOptions {
	LogsOptions::new(
		follow,
		None,
		since.map(str::to_string),
		until.map(str::to_string),
		false,
	)
}

pub(super) async fn read(
	fake: &FakePodman,
	file: &ComposeFile,
	services: &[&str],
	opts: LogsOptions,
) -> (Vec<String>, Result<()>) {
	read_profiled(fake, file, &[], services, opts).await
}

/// [`read`] with the profiles that are active.
pub(super) async fn read_profiled(
	fake: &FakePodman,
	file: &ComposeFile,
	profiles: &[&str],
	services: &[&str],
	opts: LogsOptions,
) -> (Vec<String>, Result<()>) {
	let engine = Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir());
	let profiles: Vec<String> = profiles.iter().map(|p| p.to_string()).collect();
	let services: Vec<String> = services.iter().map(|s| s.to_string()).collect();
	let mut out = Vec::new();
	let result = engine
		.read_egress(file, &profiles, &services, &opts, &mut |record: &Record| {
			out.push(record.json()?);
			Ok(())
		})
		.await;
	(out, result)
}

pub(super) fn all() -> LogsOptions {
	window(false, None, None)
}

pub(super) fn requests(fake: &FakePodman) -> Vec<String> {
	fake.requests.lock().unwrap().clone()
}

#[tokio::test]
async fn records_of_two_proxies_are_in_time_order() {
	let fake = fake(
		&[
			entry("web-egress", "running"),
			entry("api-egress", "running"),
		],
		vec![
			("web-egress", format!("{LISTENING}{}", denied(200))),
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
		out[1].contains(r#""time":200,"project":"proj","service":"web""#),
		"{out:?}"
	);
}

#[tokio::test]
async fn one_log_is_printed_in_time_order() {
	let dropped = "{\"v\":1,\"time\":300,\"event\":\"dropped\",\"lines\":2}\n";
	let fake = fake(
		&[entry("web-egress", "running")],
		vec![("web-egress", format!("{LISTENING}{dropped}{}", denied(100)))],
	);
	let (out, result) = read(&fake, &project(""), &["web"], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(
		out[0].contains(r#""time":100"#) && out[0].contains("egress_denied"),
		"{out:?}"
	);
	assert!(
		out[1].contains(r#""time":300"#) && out[1].contains("lines_dropped"),
		"{out:?}"
	);
}

#[tokio::test]
async fn a_stopped_proxy_is_reported_and_still_read() {
	let fake = fake(
		&[entry("web-egress", "exited")],
		vec![("web-egress", format!("{LISTENING}{}", denied(5)))],
	);
	let (out, result) = read(&fake, &project(""), &["web"], window(true, None, None)).await;
	result.unwrap();
	assert!(out[0].contains("proxy_not_running"), "{out:?}");
	assert!(out[1].contains("egress_denied"), "{out:?}");
	assert!(requests(&fake).iter().any(|r| r.contains("follow=false")));
}

#[tokio::test]
async fn a_proxy_with_no_container_is_a_gap() {
	let fake = fake(&[], vec![]);
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 2);
	assert!(out.iter().all(|r| r.contains("proxy_missing")), "{out:?}");
	assert!(!requests(&fake).iter().any(|r| r.contains("/logs")));
}

#[tokio::test]
async fn a_log_that_is_gone_does_not_hide_the_other_proxy() {
	let fake = fake(
		&[
			entry("web-egress", "running"),
			entry("api-egress", "running"),
		],
		vec![("api-egress", format!("{LISTENING}{}", denied(5)))],
	);
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	result.unwrap();
	assert!(
		out[0].contains(r#""service":"web","reason":"proxy_missing""#),
		"{out:?}"
	);
	assert!(out[1].contains(r#""service":"api","host""#), "{out:?}");
}

#[tokio::test]
async fn a_cut_log_is_a_gap_and_an_error() {
	let listing = format!("[{}]", entry("web-egress", "running"));
	let cut = frames(&format!("{LISTENING}{}", denied(5)));
	let fake = fake_podman::start_replying(move |_, target| {
		if target.contains("/containers/json") {
			FakeReply::Body(200, listing.clone())
		} else {
			FakeReply::ChunkedTruncated(vec![cut.clone()])
		}
	});
	let (out, result) = read(&fake, &project(""), &["web"], all()).await;
	assert!(
		matches!(result, Err(ComposeError::StreamTruncated(_))),
		"{result:?}"
	);
	assert!(out[0].contains("egress_denied"), "{out:?}");
	assert!(out[1].contains("stream_ended"), "{out:?}");
}

#[tokio::test]
async fn a_project_without_egress_is_an_error_and_sends_nothing() {
	let fake = fake(&[], vec![]);
	let file = crate::parse_str("services:\n  db:\n    image: alpine\n").unwrap();
	let (out, result) = read(&fake, &file, &[], all()).await;
	assert_eq!(result.unwrap_err().to_string(), NO_EGRESS);
	assert!(out.is_empty() && requests(&fake).is_empty());
}

#[tokio::test]
async fn an_unknown_service_is_refused_before_any_request() {
	let fake = fake(&[], vec![]);
	let (_, result) = read(&fake, &project(""), &["nope"], all()).await;
	assert!(matches!(result, Err(ComposeError::ServiceNotFound(_))));
	assert!(requests(&fake).is_empty());
}

#[tokio::test]
async fn a_selection_without_egress_reads_nothing() {
	let fake = fake(&[], vec![]);
	let (out, result) = read(&fake, &project(""), &["db"], all()).await;
	result.unwrap();
	assert!(out.is_empty() && requests(&fake).is_empty());
}

#[tokio::test]
async fn a_bad_window_is_refused_before_any_request() {
	let fake = fake(&[], vec![]);
	for (opts, expected) in [
		(window(false, Some("abc"), None), "invalid --since"),
		(window(false, Some("-5m"), None), "leading '-'"),
		(window(false, None, Some("abc")), "invalid --until"),
	] {
		let (_, result) = read(&fake, &project(""), &[], opts).await;
		let message = result.unwrap_err().to_string();
		assert!(message.contains(expected), "{message}");
	}
	assert!(requests(&fake).is_empty());
}

#[tokio::test]
async fn the_window_reaches_the_log_request() {
	let fake = fake(
		&[entry("web-egress", "running")],
		vec![("web-egress", String::new())],
	);
	let opts = window(false, Some("10m"), Some("-1m"));
	let (out, result) = read(&fake, &project(""), &["web"], opts).await;
	result.unwrap();
	assert!(out.is_empty(), "an empty window is not a gap: {out:?}");
	assert!(requests(&fake)
		.iter()
		.any(|r| r.contains("follow=false") && r.contains("&since=10m&until=-1m")));
}

#[tokio::test]
async fn naming_a_profiled_service_reads_its_proxy() {
	let file = project("    profiles: [debug]\n");
	let fake = fake(&[], vec![]);
	let (out, _) = read(&fake, &file, &[], all()).await;
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(out[0].contains(r#""service":"api""#));
	let (out, _) = read(&fake, &file, &["web"], all()).await;
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(out[0].contains(r#""service":"web""#));
}

#[tokio::test]
async fn another_project_and_a_one_off_are_not_read() {
	let other = entry("web-egress", "running")
		.replace(r#""podup.project":"proj""#, r#""podup.project":"other""#);
	let one_off = entry("web-egress", "running").replace(
		r#""podup.service""#,
		r#""podup.oneoff":"true","podup.service""#,
	);
	let fake = fake(&[other, one_off], vec![]);
	let (out, result) = read(&fake, &project(""), &["web"], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 1);
	assert!(out[0].contains("proxy_missing"));
	assert!(!requests(&fake).iter().any(|r| r.contains("/logs")));
}

/// The first listing says running; later ones say `after`.
pub(super) fn followed(after: &'static str) -> FakePodman {
	let listings = AtomicUsize::new(0);
	let log = frames(&format!("{LISTENING}{}", denied(5)));
	fake_podman::start(move |_, target| {
		if target.contains("/containers/json") {
			let first = listings.fetch_add(1, Ordering::SeqCst) == 0;
			let state = if first { "running" } else { after };
			(200, format!("[{}]", entry("web-egress", state)))
		} else {
			(200, log.clone())
		}
	})
}

#[tokio::test]
async fn a_proxy_that_stops_while_followed_is_not_an_error() {
	let fake = followed("exited");
	let (out, result) = read(&fake, &project(""), &["web"], window(true, None, None)).await;
	result.unwrap();
	assert!(out[1].contains("proxy_not_running"), "{out:?}");
	assert!(requests(&fake).iter().any(|r| r.contains("follow=true")));
}

#[tokio::test]
async fn a_followed_log_that_ends_while_running_is_an_error() {
	let fake = followed("running");
	let (out, result) = read(&fake, &project(""), &["web"], window(true, None, None)).await;
	assert!(
		matches!(result, Err(ComposeError::StreamTruncated(_))),
		"{result:?}"
	);
	assert!(out[1].contains("stream_ended"), "{out:?}");
}

/// Two proxies: `web` (first in the file) and `api`. `web` answers its log
/// request with `web_status`; `api` answers with one denied line.
pub(super) fn two_proxies(web_status: u16) -> FakePodman {
	let listing = format!(
		"[{},{}]",
		entry("web-egress", "running"),
		entry("api-egress", "running")
	);
	let log = frames(&format!("{LISTENING}{}", denied(100)));
	fake_podman::start(move |_, target| {
		if target.contains("/containers/json") {
			(200, listing.clone())
		} else if target.contains("/containers/id-web-egress/logs") {
			(
				web_status,
				r#"{"message":"answered by the test"}"#.to_string(),
			)
		} else {
			(200, log.clone())
		}
	})
}

#[tokio::test]
async fn with_both_containers_a_failed_log_request_is_an_error_and_writes_nothing() {
	let fake = two_proxies(500);
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	let message = result.unwrap_err().to_string();
	assert!(message.contains("500"), "{message}");
	assert!(out.is_empty(), "{out:?}");
}

#[tokio::test]
async fn a_proxy_answering_404_is_a_gap_and_the_next_proxy_is_still_printed() {
	let fake = two_proxies(404);
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(
		out[0].contains(r#""service":"web","reason":"proxy_missing""#),
		"{out:?}"
	);
	assert!(
		out[1].contains("egress_denied") && out[1].contains(r#""service":"api""#),
		"{out:?}"
	);
}

#[tokio::test]
async fn the_window_is_the_engines_and_a_record_keeps_its_own_time() {
	let fake = fake(
		&[entry("web-egress", "running")],
		vec![("web-egress", format!("{LISTENING}{}", denied(5)))],
	);
	let opts = window(false, Some("10m"), Some("-1m"));
	let (out, result) = read(&fake, &project(""), &["web"], opts).await;
	result.unwrap();
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(
		out[0].contains(r#""time":5,"project":"proj","service":"web""#),
		"{out:?}"
	);
	assert!(requests(&fake).iter().any(
		|r| r.contains("/containers/id-web-egress/logs") && r.contains("&since=10m&until=-1m")
	));
}

#[tokio::test]
async fn a_gap_known_before_the_reads_is_printed_before_a_later_proxy_fails() {
	let listing = format!("[{}]", entry("api-egress", "running"));
	let fake = fake_podman::start(move |_, target| {
		if target.contains("/containers/json") {
			(200, listing.clone())
		} else {
			(500, r#"{"message":"answered by the test"}"#.to_string())
		}
	});
	let (out, result) = read(&fake, &project(""), &[], all()).await;
	let message = result.unwrap_err().to_string();
	assert!(message.contains("500"), "{message}");
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(
		out[0].contains(r#""service":"web","reason":"proxy_missing""#),
		"{out:?}"
	);
}

/// A line of web with no time: malformed, so it is untimed.
pub(super) const UNTIMED: &str = "{\"v\":1,\"event\":\"connect\",\"host\":\"a\",\"port\":1,\"verdict\":\"denied\",\"reason\":\"rule\"}\n";

#[tokio::test]
async fn a_profile_activates_the_proxy_of_its_owner() {
	let file = project("    profiles: [debug]\n");
	let fake = fake(
		&[
			entry("web-egress", "running"),
			entry("api-egress", "running"),
		],
		vec![
			("web-egress", format!("{LISTENING}{}", denied(5))),
			("api-egress", LISTENING.to_string()),
		],
	);
	let (out, _) = read(&fake, &file, &[], all()).await;
	assert!(out.is_empty(), "web is off without its profile: {out:?}");
	let (out, result) = read_profiled(&fake, &file, &["debug"], &[], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(out[0].contains(r#""service":"web""#), "{out:?}");
}

#[tokio::test]
async fn a_followed_log_that_ends_cleanly_with_an_until_is_not_a_cut() {
	let fake = fake(
		&[entry("web-egress", "running")],
		vec![("web-egress", format!("{LISTENING}{}", denied(5)))],
	);
	let (out, result) = read(
		&fake,
		&project(""),
		&["web"],
		window(true, None, Some("-1m")),
	)
	.await;
	result.unwrap();
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(out[0].contains("egress_denied"), "{out:?}");
}

#[tokio::test]
async fn an_empty_log_is_a_history_gap_only_for_a_running_proxy() {
	let running = fake(
		&[entry("web-egress", "running")],
		vec![("web-egress", String::new())],
	);
	let (out, result) = read(&running, &project(""), &["web"], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(out[0].contains("history_truncated"), "{out:?}");
	let stopped = fake(
		&[entry("web-egress", "exited")],
		vec![("web-egress", String::new())],
	);
	let (out, _) = read(&stopped, &project(""), &["web"], all()).await;
	assert_eq!(out.len(), 1, "{out:?}");
	assert!(out[0].contains("proxy_not_running") && !out[0].contains("history_truncated"));
}

#[tokio::test]
async fn a_running_log_without_its_listening_line_says_its_start_is_cut() {
	let fake = fake(
		&[entry("web-egress", "running")],
		vec![("web-egress", denied(5))],
	);
	let (out, result) = read(&fake, &project(""), &["web"], all()).await;
	result.unwrap();
	assert_eq!(out.len(), 2, "{out:?}");
	assert!(
		out[0].contains("history_truncated") && out[0].contains(r#""time":5"#),
		"{out:?}"
	);
	assert!(out[1].contains("egress_denied"), "{out:?}");
}

#[tokio::test]
async fn a_followed_stream_cut_inside_a_line_is_a_stream_ended_gap() {
	let listing = format!("[{}]", entry("web-egress", "running"));
	let line = denied(5);
	let cut = frames(&format!("{LISTENING}{}", &line[..line.len() / 2]));
	let fake = fake_podman::start_replying(move |_, target| {
		if target.contains("/containers/json") {
			FakeReply::Body(200, listing.clone())
		} else {
			FakeReply::ChunkedTruncated(vec![cut.clone()])
		}
	});
	let (out, result) = read(&fake, &project(""), &["web"], window(true, None, None)).await;
	assert!(
		matches!(result, Err(ComposeError::StreamTruncated(_))),
		"{result:?}"
	);
	assert!(out.iter().any(|r| r.contains("stream_ended")), "{out:?}");
	assert!(!out.iter().any(|r| r.contains("egress_denied")), "{out:?}");
}

#[tokio::test]
async fn a_followed_log_that_ends_while_its_container_cannot_be_checked_is_a_stream_ended_gap() {
	let listings = AtomicUsize::new(0);
	let listing = format!("[{}]", entry("web-egress", "running"));
	let log = frames(&format!("{LISTENING}{}", denied(5)));
	let fake = fake_podman::start(move |_, target| {
		if !target.contains("/containers/json") {
			(200, log.clone())
		} else if listings.fetch_add(1, Ordering::SeqCst) == 0 {
			(200, listing.clone())
		} else {
			(500, r#"{"message":"answered by the test"}"#.to_string())
		}
	});
	let (out, result) = read(&fake, &project(""), &["web"], window(true, None, None)).await;
	assert!(
		matches!(result, Err(ComposeError::StreamTruncated(_))),
		"{result:?}"
	);
	assert!(out.last().unwrap().contains("stream_ended"), "{out:?}");
	assert!(!out.concat().contains("proxy_not_running"), "{out:?}");
}
