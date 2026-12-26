//! The window of a log read: a relative `--since` is computed by podup, and a
//! negative `--until` is sent as written.

use super::tests::{denied, entry, fake, project, read, requests, window, LISTENING};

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
	let request = requests(&fake)
		.into_iter()
		.find(|r| r.contains("follow=false"))
		.expect("the log request");
	assert_window_is_absolute(&request);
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
	let request = requests(&fake)
		.into_iter()
		.find(|r| r.contains("/containers/id-web-egress/logs"))
		.expect("the log request");
	assert_window_is_absolute(&request);
}

/// The value of query parameter `key` in `request`, if it has one.
fn query_value<'a>(request: &'a str, key: &str) -> Option<&'a str> {
	let start = request
		.find(&format!("?{key}="))
		.or_else(|| request.find(&format!("&{key}=")))?
		+ 1
		+ key.len()
		+ 1;
	let rest = &request[start..];
	Some(rest.split('&').next().unwrap_or(rest))
}

/// A relative `--since 10m` reaches the engine as the time podup computed from
/// the current time. A negative `--until -1m` is sent as written: the engine reads
/// a negative duration as a time before now.
fn assert_window_is_absolute(request: &str) {
	let since = query_value(request, "since").expect("a since parameter");
	assert!(
		since.parse::<i64>().is_ok_and(|secs| secs > 0),
		"since is not a time: {request}"
	);
	assert_eq!(query_value(request, "until"), Some("-1m"), "{request}");
	assert!(!request.contains("since=10m"), "{request}");
}
