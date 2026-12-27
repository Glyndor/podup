use super::attach_log_query;
use crate::compose::parse_str;
// The fake Podman speaks over a unix socket and exists on unix only, like the
// test below that drives it.
#[cfg(unix)]
use crate::compose::types::{ComposeFile, Service};
#[cfg(unix)]
use crate::engine::fake_podman;
#[cfg(unix)]
use crate::engine::Engine;
#[cfg(unix)]
use crate::error::ComposeError;

#[test]
fn attach_query_suppresses_log_backlog() {
	// `tail=0` means attach streams live output only, not the full history.
	let q = attach_log_query();
	assert!(q.contains("follow=true"), "got: {q}");
	assert!(q.contains("tail=0"), "got: {q}");
}

#[cfg(unix)]
fn engine_with(client: crate::libpod::Client, project: &str) -> Engine {
	Engine::with_base_dir(client, project.into(), std::env::temp_dir())
}

/// A service with no host binding for the requested port must surface as
/// `<service> publishes no host port for <port>/<proto>`, not as an
/// `unsupported feature:` (which reads as a podup limitation). The variant
/// must not be `Unsupported` either, and the message must not carry the old
/// `no host binding for ... port ...` wording.
#[tokio::test]
#[cfg(unix)]
async fn port_without_binding_reports_publishes_no_host_port() {
	let fake = fake_podman::start(|method, target| {
		// Container list with one running container for our service.
		if method == "GET" && target.contains("/containers/json") {
			(
				200,
				r#"[{"Id":"abc123","Names":["/talker-test-talker-1"],"Image":"alpine","State":"running","Labels":{"podup.project":"talker-test","podup.service":"talker","podup.config-hash":"h"},"Ports":[],"Created":"2026-01-01T00:00:00Z"}]"#.to_string(),
			)
		// Container inspect with NO binding for 80/tcp.
		} else if method == "GET" && target.contains("/containers/talker-test-talker-1/json") {
			(
				200,
				r#"{"State":{"Status":"running"},"NetworkSettings":{"Ports":{}}}"#.to_string(),
			)
		} else {
			(404, r#"{"message":"not used"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "talker-test");
	let file = parse_str(
		"services:\n  talker:\n    image: alpine:latest\n    command: [\"sleep\", \"infinity\"]\n",
	)
	.unwrap();

	let err = e
		.port_with_index(&file, "talker", "80", "tcp", None)
		.await
		.expect_err("a service with no host binding must error");
	let msg = err.to_string();
	assert_eq!(
		msg, "talker publishes no host port for 80/tcp",
		"the new message names the service and port: {msg}"
	);
	assert!(
		matches!(err, ComposeError::PortNotPublished(_)),
		"the message has its own variant, not Unsupported: {err:?}"
	);
}

/// #1742: `podup top` over a multi-service project used to issue one
/// `/containers/json` GET per service to find running replicas, mirroring the
/// pre-#1445 `logs` path. The fix collapses that into the same bulk
/// `live_project_running_replicas_sorted` lookup `logs`/`port`/`exec`/`cp`
/// already share (#1445). A regression that put the call back inside the
/// per-service loop would grow `fake.requests` by one row per service;
/// counting requests is what catches it.
#[tokio::test]
#[cfg(unix)]
async fn top_issues_one_container_list_for_the_whole_project() {
	let containers = r#"[
		{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}},
		{"Names":["/proj-api-1"],"State":"running","Labels":{"podup.service":"api","podup.config-hash":"h"}},
		{"Names":["/proj-db-1"],"State":"running","Labels":{"podup.service":"db","podup.config-hash":"h"}},
		{"Names":["/proj-cache-1"],"State":"running","Labels":{"podup.service":"cache","podup.config-hash":"h"}}
	]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else if method == "GET" && target.contains("/top") {
			// The per-container `/top` payload is empty here: the test is
			// about how many listing calls are made, not what the
			// process table says.
			(200, r#"{"Titles":[],"Processes":[]}"#.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");

	let mut file = ComposeFile::default();
	for svc in ["web", "api", "db", "cache"] {
		file.services.insert(svc.into(), Service::default());
	}

	e.top_with_options(&file, &[], false)
		.await
		.expect("top over a present container list must succeed");

	let lists = fake
		.requests
		.lock()
		.unwrap()
		.iter()
		.filter(|r| r.contains("/containers/json"))
		.count();
	assert_eq!(
		lists,
		1,
		"four services must share one container-list round-trip, not one each (#1742); \
		 requests were {:?}",
		fake.requests.lock().unwrap()
	);
}

/// `attach` streams a running container's output until the container stops. A
/// stream that dies while the container keeps running lost output, and the
/// command has to say so: it used to break out of the loop and report
/// success, so a script could not tell a finished attach from a lost one.
#[tokio::test]
#[cfg(unix)]
async fn attach_reports_a_stream_that_died_under_a_running_container() {
	// One multiplexed stdout frame, the shape libpod frames its log body in.
	let frame = "\u{1}\0\0\0\0\0\0\u{5}hello".to_string();
	let containers = r#"[{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			fake_podman::FakeReply::Body(200, containers.to_string())
		} else if method == "GET" && target.contains("/proj-web-1/json") {
			fake_podman::FakeReply::Body(200, r#"{"State":{"Status":"running"}}"#.to_string())
		} else if method == "GET" && target.contains("/proj-web-1/logs") {
			// The stream dies where the chunk terminator should be, and the
			// container keeps running: live output was lost.
			fake_podman::FakeReply::ChunkedTruncated(vec![frame.clone()])
		} else {
			fake_podman::FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	let out = e.attach_with_index(&file, "web", None).await;
	assert!(
		out.is_err(),
		"an attach that lost its output must not report success"
	);
}

/// The other side of the same rule: a container that stops takes its stream
/// down with it, which is a finished read and not a lost one. The container is
/// running when the attach starts and stopped when the stream ends, which is
/// what the two listings below say.
#[tokio::test]
#[cfg(unix)]
async fn attach_accepts_a_stream_that_ended_with_its_container() {
	use std::sync::atomic::{AtomicUsize, Ordering};
	use std::sync::Arc;

	// The first listing resolves the replica to attach to; the second one is
	// the out-of-band re-check that asks whether the container is still up.
	let calls = Arc::new(AtomicUsize::new(0));
	let seen = calls.clone();
	let frame = "\u{1}\0\0\0\0\0\0\u{5}hello".to_string();
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			let state = if seen.fetch_add(1, Ordering::SeqCst) == 0 {
				"running"
			} else {
				"exited"
			};
			fake_podman::FakeReply::Body(
				200,
				format!(
					r#"[{{"Names":["/proj-web-1"],"State":"{state}","Labels":{{"podup.service":"web","podup.config-hash":"h"}}}}]"#
				),
			)
		} else if method == "GET" && target.contains("/proj-web-1/json") {
			fake_podman::FakeReply::Body(200, r#"{"State":{"Status":"running"}}"#.to_string())
		} else if method == "GET" && target.contains("/proj-web-1/logs") {
			fake_podman::FakeReply::ChunkedTruncated(vec![frame.clone()])
		} else {
			fake_podman::FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	e.attach_with_index(&file, "web", None)
		.await
		.expect("a stream that ended with its container is a finished read");
}

/// `attach --index 2` on a service scaled to ten follows replica 2 by its
/// number. The replicas used to be ordered as text, so index 2 reached `web-10`.
#[tokio::test]
#[cfg(unix)]
async fn attach_index_two_follows_replica_two_of_ten() {
	let entries: Vec<String> = (1..=10)
		.map(|i| {
			format!(
				r#"{{"Names":["/proj-web-{i}"],"State":"running","Labels":{{"podup.service":"web","podup.config-hash":"h"}}}}"#
			)
		})
		.collect();
	let listing = format!("[{}]", entries.join(","));
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			fake_podman::FakeReply::Body(200, listing.clone())
		} else if method == "GET" && target.contains("/proj-web-2/json") {
			fake_podman::FakeReply::Body(200, r#"{"State":{"Status":"running"}}"#.to_string())
		} else if method == "GET" && target.contains("/proj-web-2/logs") {
			fake_podman::FakeReply::ChunkedEnd(vec![])
		} else {
			fake_podman::FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	e.attach_with_index(&file, "web", Some(2))
		.await
		.expect("replica 2 is running and its stream ends cleanly");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.any(|r| r.contains("/containers/proj-web-2/logs")),
		"{requests:?}"
	);
	assert!(
		!requests.iter().any(|r| r.contains("proj-web-10")),
		"{requests:?}"
	);
}

/// `attach` without `--index` follows the lowest-numbered replica that runs. A
/// stopped `web-1` used to be chosen and refused as not running.
#[tokio::test]
#[cfg(unix)]
async fn attach_without_an_index_follows_a_running_replica_before_a_stopped_one() {
	let containers = r#"[{"Names":["/proj-web-1"],"State":"exited","Labels":{"podup.service":"web","podup.config-hash":"h"}},{"Names":["/proj-web-2"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			fake_podman::FakeReply::Body(200, containers.to_string())
		} else if method == "GET" && target.contains("/proj-web-1/json") {
			fake_podman::FakeReply::Body(200, r#"{"State":{"Status":"exited"}}"#.to_string())
		} else if method == "GET" && target.contains("/proj-web-2/json") {
			fake_podman::FakeReply::Body(200, r#"{"State":{"Status":"running"}}"#.to_string())
		} else if method == "GET" && target.contains("/proj-web-2/logs") {
			fake_podman::FakeReply::ChunkedEnd(vec![])
		} else {
			fake_podman::FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	e.attach_with_index(&file, "web", None)
		.await
		.expect("replica 2 runs, so attach follows it");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.any(|r| r.contains("/containers/proj-web-2/logs")),
		"{requests:?}"
	);
}

/// With every replica stopped, `attach` without `--index` still names the
/// lowest-numbered one as not running, as it did before.
#[tokio::test]
#[cfg(unix)]
async fn attach_without_an_index_reports_a_service_with_no_running_replica() {
	let containers = r#"[{"Names":["/proj-web-1"],"State":"exited","Labels":{"podup.service":"web","podup.config-hash":"h"}},{"Names":["/proj-web-2"],"State":"exited","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			fake_podman::FakeReply::Body(200, containers.to_string())
		} else if method == "GET" && target.contains("/json") {
			fake_podman::FakeReply::Body(200, r#"{"State":{"Status":"exited"}}"#.to_string())
		} else {
			fake_podman::FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	let err = e
		.attach_with_index(&file, "web", None)
		.await
		.expect_err("no replica runs, so there is nothing to attach to");
	let msg = err.to_string();
	assert!(msg.contains("proj-web-1"), "{msg}");
	assert!(msg.contains("not running"), "{msg}");
}

/// `port --index 2` names replica 2 by its number, so a removed `web-1` does not
/// shift the answer onto `web-3`.
#[tokio::test]
#[cfg(unix)]
async fn port_index_two_names_replica_two_when_replica_one_is_gone() {
	let containers = r#"[{"Names":["/proj-web-2"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}},{"Names":["/proj-web-3"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else if method == "GET" && target.contains("/proj-web-2/json") {
			(200, PUBLISHED_80.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	e.port_with_index(&file, "web", "80", "tcp", Some(2))
		.await
		.expect("replica 2 publishes port 80");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.any(|r| r.contains("/containers/proj-web-2/json")),
		"{requests:?}"
	);
	assert!(
		!requests.iter().any(|r| r.contains("proj-web-3")),
		"{requests:?}"
	);
}

/// A one-off `run` container is not a replica, so `port --index 2` on a service
/// with one replica does not answer from the one-off left behind by `run`.
#[tokio::test]
#[cfg(unix)]
async fn port_index_never_answers_from_a_one_off_container() {
	let containers = r#"[{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}},{"Names":["/proj-web-run-4242"],"State":"running","Labels":{"podup.service":"web","podup.oneoff":"true","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			(200, containers.to_string())
		} else if method == "GET" && target.contains("/json") {
			(200, PUBLISHED_80.to_string())
		} else {
			(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	let err = e
		.port_with_index(&file, "web", "80", "tcp", Some(2))
		.await
		.expect_err("there is no replica 2");
	assert!(err.to_string().contains("replica"), "{err}");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		!requests.iter().any(|r| r.contains("proj-web-run")),
		"{requests:?}"
	);
}

/// An inspect answer that publishes container port 80 on host port 8080.
#[cfg(unix)]
const PUBLISHED_80: &str = r#"{"State":{"Status":"running"},"NetworkSettings":{"Ports":{"80/tcp":[{"HostIp":"0.0.0.0","HostPort":"8080"}]}}}"#;

/// A replica removed after the listing is skipped: attach follows the running
/// replica instead of ending on the removed one's not-found answer.
#[tokio::test]
#[cfg(unix)]
async fn attach_without_an_index_skips_a_replica_removed_after_the_listing() {
	let containers = r#"[{"Names":["/proj-web-1"],"State":"exited","Labels":{"podup.service":"web","podup.config-hash":"h"}},{"Names":["/proj-web-2"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			fake_podman::FakeReply::Body(200, containers.to_string())
		} else if method == "GET" && target.contains("/proj-web-1/json") {
			fake_podman::FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		} else if method == "GET" && target.contains("/proj-web-2/json") {
			fake_podman::FakeReply::Body(200, r#"{"State":{"Status":"running"}}"#.to_string())
		} else if method == "GET" && target.contains("/proj-web-2/logs") {
			fake_podman::FakeReply::ChunkedEnd(vec![])
		} else {
			fake_podman::FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	e.attach_with_index(&file, "web", None)
		.await
		.expect("replica 2 runs, so attach follows it");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(
		requests
			.iter()
			.any(|r| r.contains("/containers/proj-web-2/logs")),
		"{requests:?}"
	);
}

/// A container that reads as running but is gone when its log is opened is not a
/// raw not-found: attach names the service as not running.
#[tokio::test]
#[cfg(unix)]
async fn attach_reports_a_container_gone_before_its_log_opens_as_not_running() {
	let containers = r#"[{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			fake_podman::FakeReply::Body(200, containers.to_string())
		} else if method == "GET" && target.contains("/proj-web-1/json") {
			fake_podman::FakeReply::Body(200, r#"{"State":{"Status":"running"}}"#.to_string())
		} else {
			fake_podman::FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	let err = e
		.attach_with_index(&file, "web", None)
		.await
		.expect_err("the container is gone");
	assert!(
		matches!(&err, ComposeError::NotRunning(service) if service == "web"),
		"{err:?}"
	);
}

/// `attach --index 0` is refused before the daemon is asked anything, and the
/// message says replica numbers start at 1.
#[tokio::test]
#[cfg(unix)]
async fn attach_index_zero_is_refused_before_any_request() {
	let fake =
		fake_podman::start_replying(|_, _| fake_podman::FakeReply::Body(200, "[]".to_string()));
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	let err = e
		.attach_with_index(&file, "web", Some(0))
		.await
		.expect_err("index 0 names no replica");
	assert!(
		matches!(&err, ComposeError::ReplicaIndex { index: 0, service } if service == "web"),
		"{err:?}"
	);
	assert!(err.to_string().contains("1-based"), "{err}");
	let requests = fake.requests.lock().unwrap().clone();
	assert!(requests.is_empty(), "{requests:?}");
}

/// A replica the listing named and that is removed before its status is read
/// is a missing replica for `--index`, the error an index out of range gives,
/// not the raw 404 of the daemon.
#[tokio::test]
#[cfg(unix)]
async fn attach_index_two_names_a_replica_removed_after_the_listing_as_missing() {
	let containers = r#"[{"Names":["/proj-web-1"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}},{"Names":["/proj-web-2"],"State":"running","Labels":{"podup.service":"web","podup.config-hash":"h"}}]"#;
	let fake = fake_podman::start_replying(move |method, target| {
		// Replica 2 is listed, and every read of it answers not found.
		if method == "GET" && target.contains("/containers/json") {
			fake_podman::FakeReply::Body(200, containers.to_string())
		} else {
			fake_podman::FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		}
	});
	let e = engine_with(fake.client(), "proj");
	let mut file = ComposeFile::default();
	file.services.insert("web".into(), Service::default());

	let err = e
		.attach_with_index(&file, "web", Some(2))
		.await
		.expect_err("replica 2 is gone");
	assert!(
		matches!(&err, ComposeError::ReplicaIndex { index: 2, service } if service == "web"),
		"{err:?}"
	);
}
