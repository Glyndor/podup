//! The sidecars podup generates (the ingress filter and the egress proxy) are
//! checked after their start: a filter that exits, restarts or never comes up
//! fails `up` and names the file to look at. The engine is a fake Unix socket
//! that answers the sidecar's state as the test sets it.

#![cfg(unix)]

use std::fs;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

#[path = "../../hostile/support/fake_engine.rs"]
mod fake_engine;

use fake_engine::{FakeEngine, Reply};

const INGRESS: &str = "services:
  app:
    image: web-image
    networks: [inside]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 80
      publish: \"127.0.0.1:8080\"
networks:
  inside:
    internal: true
";

const EGRESS: &str = "services:
  app:
    image: web-image
    networks: [inside]
    x-podup-egress:
      - host: example.com
networks:
  inside:
    internal: true
";

const POLICY: &str = "podup-ingress 1\npublic-host www.example.com\n";

/// The state the sidecar reports once it has been started.
fn sidecar_state(line: &str, state: &str, restarts: u32) -> Option<Reply> {
	if !line.starts_with("GET") || !line.contains("-ingress") && !line.contains("-egress") {
		return None;
	}
	if line.contains("/json") {
		return Some(Reply {
			status: 200,
			body: format!(
				r#"{{"Id":"{id}","Names":["app-sidecar"],"Image":"ingress-image","ImageID":"","Config":{{"Labels":{{"podup.project":"proj","podup.service":"app-sidecar","podup.config-hash":"h"}}}},"State":{{"Status":"{state}","ExitCode":1}},"RestartCount":{restarts}}}"#,
				id = "a".repeat(64)
			),
		});
	}
	if line.contains("/logs") {
		// One multiplexed frame: stdout, six bytes, "hello\n".
		return Some(Reply {
			status: 200,
			body: "\u{1}\0\0\0\0\0\0\u{6}hello\n".into(),
		});
	}
	None
}

fn filter_running(line: &str, _: &str) -> Option<Reply> {
	sidecar_state(line, "running", 0)
}

fn filter_exits(line: &str, _: &str) -> Option<Reply> {
	sidecar_state(line, "exited", 0)
}

/// A filter in a crash loop: each look sees one more restart and a later start.
fn crash_loop(line: &str, looks: &AtomicU32) -> Option<Reply> {
	if !line.starts_with("GET") || !line.contains("-ingress") || !line.contains("/json") {
		return sidecar_state(line, "running", 0);
	}
	let restarts = 3 + looks.fetch_add(1, Ordering::SeqCst);
	Some(Reply {
		status: 200,
		body: format!(
			r#"{{"Id":"{id}","Names":["app-sidecar"],"Image":"ingress-image","ImageID":"","Config":{{"Labels":{{"podup.project":"proj","podup.service":"app-sidecar","podup.config-hash":"h"}}}},"State":{{"Status":"running","StartedAt":"2026-08-01T00:00:{restarts:02}Z"}},"RestartCount":{restarts}}}"#,
			id = "a".repeat(64)
		),
	})
}

/// A filter that was restarted three times before `up` and runs listening
/// now: the count does not grow, so the restarts are history.
fn historical_restarts(line: &str) -> Option<Reply> {
	if line.starts_with("GET") && line.contains("-ingress") && line.contains("/logs") {
		return Some(Reply {
			status: 200,
			body: "\u{1}\0\0\0\0\0\0\u{16}{\"event\":\"listening\"}\n".into(),
		});
	}
	if line.starts_with("GET") && line.contains("-ingress") && line.contains("/json") {
		return Some(Reply {
			status: 200,
			body: format!(
				r#"{{"Id":"{id}","Names":["app-sidecar"],"Image":"ingress-image","ImageID":"","Config":{{"Labels":{{"podup.project":"proj","podup.service":"app-sidecar","podup.config-hash":"h"}}}},"State":{{"Status":"running","StartedAt":"2026-08-01T00:00:03Z"}},"RestartCount":3}}"#,
				id = "a".repeat(64)
			),
		});
	}
	None
}

/// The project's containers as the listing reports them: the app and its filter.
fn listing(line: &str) -> Option<Reply> {
	if !line.starts_with("GET") || !line.contains("/containers/json") {
		return None;
	}
	let entry = |name: &str, service: &str, state: &str| {
		format!(
			r#"{{"Id":"{id}","Names":["{name}"],"Image":"img","ImageID":"","State":"{state}","Status":"","Labels":{{"podup.project":"proj","podup.service":"{service}","podup.config-hash":"h"}},"Created":"2026-08-01T00:58:45Z","StartedAt":1,"Ports":[]}}"#,
			id = "a".repeat(64),
		)
	};
	Some(Reply {
		status: 200,
		body: format!(
			"[{},{}]",
			entry("proj-app-1", "app", "running"),
			entry("proj-app-ingress-1", "app-ingress", "exited")
		),
	})
}

fn start_with_filter_exiting(line: &str, _: &str) -> Option<Reply> {
	listing(line).or_else(|| filter_exits(line, ""))
}

fn start_with_filter_running(line: &str, _: &str) -> Option<Reply> {
	listing(line).or_else(|| filter_running(line, ""))
}

fn project(engine: &FakeEngine, compose: &str) {
	fs::write(engine.dir().join("compose.yaml"), compose).expect("compose file");
	fs::write(engine.dir().join("ingress.policy"), POLICY).expect("policy file");
}

fn up(engine: &FakeEngine) -> (Option<i32>, String) {
	engine.run_with_status(None, &[], &["-p", "proj", "-f", "compose.yaml", "up", "-d"])
}

#[test]
fn a_running_filter_lets_up_finish() {
	let engine = FakeEngine::start(filter_running);
	project(&engine, INGRESS);
	let (code, out) = up(&engine);
	assert_eq!(code, Some(0), "{out}");
}

#[test]
fn a_filter_that_exits_at_once_fails_up_and_names_the_policy() {
	let engine = FakeEngine::start(filter_exits);
	project(&engine, INGRESS);
	let (code, out) = up(&engine);
	assert_ne!(code, Some(0), "{out}");
	assert!(out.contains("app-ingress"), "{out}");
	assert!(
		out.contains("did not start: it is exited (exit code 1)"),
		"{out}"
	);
	assert!(out.contains("hello"), "the last log line is shown: {out}");
	assert!(
		out.contains("check the policy file named by x-podup-ingress"),
		"{out}"
	);
}

#[test]
fn a_filter_that_keeps_restarting_fails_up() {
	let looks = Arc::new(AtomicU32::new(0));
	let engine = FakeEngine::start_stateful(move |line, _| {
		listing(line).or_else(|| crash_loop(line, &looks))
	});
	project(&engine, INGRESS);
	let (code, out) = up(&engine);
	assert_ne!(code, Some(0), "{out}");
	assert!(out.contains("it was restarted"), "{out}");
	assert!(
		out.contains("check the policy file named by x-podup-ingress"),
		"{out}"
	);
}

#[test]
fn a_filter_with_historical_restarts_that_do_not_grow_is_ok() {
	let engine = FakeEngine::start_stateful(move |line, _| {
		listing(line).or_else(|| historical_restarts(line))
	});
	project(&engine, INGRESS);
	let (code, out) = up(&engine);
	assert_eq!(code, Some(0), "{out}");
}

fn verb(engine: &FakeEngine, verb: &str) -> (Option<i32>, String) {
	engine.run_with_status(None, &[], &["-p", "proj", "-f", "compose.yaml", verb])
}

#[test]
fn start_fails_naming_the_filter_when_it_exits_at_once() {
	let engine = FakeEngine::start(start_with_filter_exiting);
	project(&engine, INGRESS);
	let (code, out) = verb(&engine, "start");
	assert_ne!(code, Some(0), "{out}");
	assert!(out.contains("proj-app-ingress-1 did not start"), "{out}");
}

#[test]
fn start_with_a_running_filter_is_ok() {
	let engine = FakeEngine::start(start_with_filter_running);
	project(&engine, INGRESS);
	let (code, out) = verb(&engine, "start");
	assert_eq!(code, Some(0), "{out}");
}

#[test]
fn restart_fails_naming_the_filter_when_it_exits_at_once() {
	let engine = FakeEngine::start(start_with_filter_exiting);
	project(&engine, INGRESS);
	let (code, out) = verb(&engine, "restart");
	assert_ne!(code, Some(0), "{out}");
	assert!(out.contains("proj-app-ingress-1 did not start"), "{out}");
}

#[test]
fn restart_with_a_running_filter_is_ok() {
	let engine = FakeEngine::start(start_with_filter_running);
	project(&engine, INGRESS);
	let (code, out) = verb(&engine, "restart");
	assert_eq!(code, Some(0), "{out}");
}

#[test]
fn an_egress_proxy_that_exits_at_once_fails_up() {
	let engine = FakeEngine::start(filter_exits);
	project(&engine, EGRESS);
	let (code, out) = up(&engine);
	assert_ne!(code, Some(0), "{out}");
	assert!(out.contains("proj-app-egress-1 did not start"), "{out}");
	assert!(
		out.contains("check the rules named by x-podup-egress"),
		"{out}"
	);
}

#[test]
fn a_running_egress_proxy_lets_up_finish() {
	let engine = FakeEngine::start(filter_running);
	project(&engine, EGRESS);
	let (code, out) = up(&engine);
	assert_eq!(code, Some(0), "{out}");
}

const DIGEST_MISMATCH: &str = "services:
  app:
    image: web-image
    networks: [inside]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 80
      publish: \"127.0.0.1:8080\"
      pack:
        name: baseline
        version: \"1.0.0\"
        digest: \"sha256:0000000000000000000000000000000000000000000000000000000000000000\"
networks:
  inside:
    internal: true
";

/// The engine answers nothing itself: every request gets the default answer.
fn no_answer(_: &str, _: &str) -> Option<Reply> {
	None
}

/// The requests that change the engine: a create, a start, a removal.
fn changes(engine: &FakeEngine) -> Vec<String> {
	engine
		.requests()
		.iter()
		.map(|r| String::from_utf8_lossy(r).into_owned())
		.filter(|r| {
			r.lines()
				.next()
				.is_some_and(|l| ["POST", "PUT", "DELETE"].iter().any(|m| l.starts_with(m)))
		})
		.collect()
}

#[test]
fn a_policy_with_an_unknown_directive_changes_nothing() {
	let engine = FakeEngine::start(no_answer);
	project(&engine, INGRESS);
	fs::write(
		engine.dir().join("ingress.policy"),
		"podup-ingress 1\npublic-host www.example.com\nunknown-directive yes\n",
	)
	.expect("policy file");
	let (code, out) = up(&engine);
	assert_ne!(code, Some(0), "{out}");
	assert!(out.contains("unknown directive"), "{out}");
	assert_eq!(changes(&engine), Vec::<String>::new(), "{out}");
}

#[test]
fn a_pack_whose_digest_does_not_match_changes_nothing() {
	let engine = FakeEngine::start(no_answer);
	project(&engine, DIGEST_MISMATCH);
	let (code, out) = up(&engine);
	assert_ne!(code, Some(0), "{out}");
	assert!(out.contains("has digest"), "{out}");
	assert_eq!(changes(&engine), Vec::<String>::new(), "{out}");
}

#[test]
fn a_missing_policy_file_changes_nothing() {
	let engine = FakeEngine::start(no_answer);
	fs::write(engine.dir().join("compose.yaml"), INGRESS).expect("compose file");
	let (code, out) = up(&engine);
	assert_ne!(code, Some(0), "{out}");
	assert_eq!(changes(&engine), Vec::<String>::new(), "{out}");
}

/// The control for the three refusals: the same project with a valid policy
/// does change the engine, so the empty lists above come from the refusals.
#[test]
fn a_valid_policy_creates_the_filter_with_the_port_and_the_service_without_one() {
	let engine = FakeEngine::start(filter_running);
	project(&engine, INGRESS);
	let (code, out) = up(&engine);
	assert_eq!(code, Some(0), "{out}");
	let creates = changes(&engine);
	// The name is in the request body; the request line only has the path. A new
	// container is created under a staging name and renamed once it is up.
	let create_of = |name: &str| {
		creates
			.iter()
			.find(|r| {
				r.lines()
					.next()
					.is_some_and(|l| l.contains("containers/create"))
					&& (r.contains(&format!("\"name\":\"{name}\""))
						|| r.contains(&format!("\"name\":\"{name}-podup-new\"")))
			})
			.unwrap_or_else(|| panic!("no create of {name} in {creates:?}"))
	};
	let filter = create_of("proj-app-ingress-1");
	assert!(filter.contains("\"portmappings\""), "{filter}");
	assert!(filter.contains("8080"), "{filter}");
	let service = create_of("proj-app-1");
	assert!(!service.contains("portmappings"), "{service}");
	assert!(!service.contains("8080"), "{service}");
}
