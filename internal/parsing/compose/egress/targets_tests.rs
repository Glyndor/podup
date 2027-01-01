//! The `up`-time lookup of `tcp:` names: what it admits, when it fails, and
//! when the rules it writes change.

use std::io;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use super::resolve_targets_with;
use crate::compose::egress::add_proxies;
use crate::compose::types::ComposeFile;
use crate::parse_str;

const NAMED: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"api.example.com:443\"
networks:
  inside:
    internal: true
";

pub(super) fn loaded(yaml: &str) -> ComposeFile {
	let mut file = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	add_proxies(&mut file).unwrap();
	file
}

pub(super) fn rules_text(file: &ComposeFile) -> String {
	file.configs["egress-app"]
		.content
		.clone()
		.unwrap_or_default()
}

/// A lookup that answers `addresses` and counts its calls.
pub(super) fn answering(
	addresses: Vec<IpAddr>,
	calls: Arc<AtomicUsize>,
) -> impl Fn(String, u16) -> std::future::Ready<io::Result<Vec<IpAddr>>> {
	move |_host: String, _port: u16| {
		calls.fetch_add(1, Ordering::SeqCst);
		std::future::ready(Ok(addresses.clone()))
	}
}

pub(super) fn ip(text: &str) -> IpAddr {
	text.parse().unwrap()
}

#[tokio::test]
async fn one_private_address_among_public_ones_refuses_the_rule() {
	let mut file = loaded(NAMED);
	let calls = Arc::new(AtomicUsize::new(0));
	let lookup = answering(vec![ip("203.0.113.7"), ip("10.0.0.5")], calls.clone());
	let err = resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect_err("a rule with a refused address is refused as a whole");
	let msg = err.to_string();
	assert!(msg.contains("api.example.com"), "{msg}");
	assert!(msg.contains("refuses"), "{msg}");
	assert_eq!(calls.load(Ordering::SeqCst), 1, "one lookup per name");
}

#[tokio::test]
async fn a_name_whose_addresses_are_all_private_fails_up() {
	let mut file = loaded(NAMED);
	let calls = Arc::new(AtomicUsize::new(0));
	let lookup = answering(vec![ip("10.0.0.5"), ip("127.0.0.1")], calls);
	assert!(
		resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
			.await
			.is_err()
	);
}

#[tokio::test]
async fn a_lookup_that_does_not_answer_in_time_fails_up() {
	let mut file = loaded(NAMED);
	let lookup = |_host: String, _port: u16| async {
		tokio::time::sleep(Duration::from_secs(60)).await;
		Ok::<Vec<IpAddr>, io::Error>(vec![ip("203.0.113.7")])
	};
	let err = resolve_targets_with(&mut file, Duration::from_millis(50), lookup)
		.await
		.expect_err("the deadline stops the wait");
	assert!(err.to_string().contains("did not answer"), "{err}");
}

#[tokio::test]
async fn a_failed_lookup_fails_up() {
	let mut file = loaded(NAMED);
	let lookup = |_host: String, _port: u16| async {
		Err::<Vec<IpAddr>, io::Error>(io::Error::other("no such host"))
	};
	let err = resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect_err("a failed lookup is not an empty answer");
	assert!(err.to_string().contains("no such host"), "{err}");
}

#[tokio::test]
async fn a_literal_address_needs_no_lookup() {
	let mut file = loaded(
		"services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"203.0.113.7:9000\"
networks:
  inside:
    internal: true
",
	);
	let calls = Arc::new(AtomicUsize::new(0));
	let before = rules_text(&file);
	resolve_targets_with(
		&mut file,
		Duration::from_secs(5),
		answering(vec![ip("198.51.100.1")], calls.clone()),
	)
	.await
	.unwrap();
	assert_eq!(calls.load(Ordering::SeqCst), 0);
	assert_eq!(rules_text(&file), before);
	assert!(before.contains("forward 9000 203.0.113.7 9000"), "{before}");
}

#[tokio::test]
async fn unchanged_addresses_give_the_same_rules_and_changed_ones_do_not() {
	let calls = Arc::new(AtomicUsize::new(0));
	let mut first = loaded(NAMED);
	resolve_targets_with(
		&mut first,
		Duration::from_secs(5),
		answering(vec![ip("203.0.113.8"), ip("203.0.113.7")], calls.clone()),
	)
	.await
	.unwrap();
	let mut again = loaded(NAMED);
	resolve_targets_with(
		&mut again,
		Duration::from_secs(5),
		answering(vec![ip("203.0.113.7"), ip("203.0.113.8")], calls.clone()),
	)
	.await
	.unwrap();
	assert_eq!(
		rules_text(&first),
		rules_text(&again),
		"order does not matter"
	);
	assert!(rules_text(&first).contains("fixed 443 api.example.com 443 203.0.113.7 203.0.113.8"));

	let mut moved = loaded(NAMED);
	resolve_targets_with(
		&mut moved,
		Duration::from_secs(5),
		answering(vec![ip("203.0.113.9")], calls),
	)
	.await
	.unwrap();
	assert_ne!(rules_text(&first), rules_text(&moved));
}

#[tokio::test]
async fn the_declaration_and_the_config_hash_input_do_not_change_with_the_lookup() {
	let mut file = loaded(NAMED);
	let service_before = serde_yaml::to_string(&file.services["app"]).unwrap();
	resolve_targets_with(
		&mut file,
		Duration::from_secs(5),
		answering(vec![ip("203.0.113.7")], Arc::new(AtomicUsize::new(0))),
	)
	.await
	.unwrap();
	assert_eq!(
		serde_yaml::to_string(&file.services["app"]).unwrap(),
		service_before
	);
}

#[tokio::test]
async fn every_refused_address_class_refuses_the_whole_rule() {
	let classes = [
		"0.0.0.0",
		"127.0.0.1",
		"10.0.0.1",
		"169.254.1.1",
		"224.0.0.1",
		"100.64.0.1",
		"::",
		"::1",
		"fe80::1",
		"ff02::1",
		"::ffff:10.0.0.1",
		"::ffff:127.0.0.1",
		"64:ff9b::a00:1",
		"::ffff:0:a00:1",
	];
	for class in classes {
		let mut file = loaded(NAMED);
		let answer = vec![ip(class), ip("203.0.113.7")];
		let lookup = move |_h: String, _p: u16| {
			let answer = answer.clone();
			async move { Ok::<Vec<IpAddr>, io::Error>(answer) }
		};
		let result = resolve_targets_with(&mut file, Duration::from_secs(5), lookup).await;
		assert!(result.is_err(), "{class} must refuse the whole rule");
	}
}

#[tokio::test]
async fn a_refused_address_beyond_the_sixteen_kept_still_refuses_the_rule() {
	let mut file = loaded(NAMED);
	let mut answer: Vec<IpAddr> = (1..=17).map(|i| ip(&format!("203.0.113.{i}"))).collect();
	answer.push(ip("10.0.0.5"));
	let lookup = move |_h: String, _p: u16| {
		let answer = answer.clone();
		async move { Ok::<Vec<IpAddr>, io::Error>(answer) }
	};
	assert!(
		resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
			.await
			.is_err()
	);
}

/// A lookup that records each call's arguments and answers `answer` (or fails when it is `None`).
fn recording(
	answer: Option<Vec<IpAddr>>,
	calls: Arc<std::sync::Mutex<Vec<(String, u16)>>>,
) -> impl Fn(String, u16) -> std::future::Ready<io::Result<Vec<IpAddr>>> {
	move |host: String, port: u16| {
		if let Ok(mut seen) = calls.lock() {
			seen.push((host, port));
		}
		std::future::ready(match &answer {
			Some(found) => Ok(found.clone()),
			None => Err(io::Error::other("no such host")),
		})
	}
}

#[tokio::test]
async fn only_the_enabled_services_are_looked_up() {
	let mut file = loaded(NAMED);
	let enabled: std::collections::HashSet<String> = ["web".to_string()].into_iter().collect();
	let calls = Arc::new(AtomicUsize::new(0));
	let counted = calls.clone();
	let lookup = move |_h: String, _p: u16| {
		counted.fetch_add(1, Ordering::SeqCst);
		std::future::ready(Err::<Vec<IpAddr>, io::Error>(io::Error::other(
			"no such host",
		)))
	};
	super::resolve_targets_inner(
		&mut file,
		Some(&enabled),
		Duration::from_secs(5),
		lookup,
		crate::compose::egress::PROXY_RULES_VERSION,
	)
	.await
	.expect("the disabled declaration is not looked up");
	assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn an_empty_answer_fails_with_its_reason() {
	let mut file = loaded(NAMED);
	let calls = Arc::new(AtomicUsize::new(0));
	let err = resolve_targets_with(&mut file, Duration::from_secs(5), answering(vec![], calls))
		.await
		.expect_err("no address is refused");
	assert!(err.to_string().contains("resolved to no address"), "{err}");
}

#[tokio::test]
async fn the_lookup_gets_the_fully_qualified_name_and_the_declared_port() {
	let mut file = loaded(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"api.example.com:8443\"\nnetworks:\n  inside:\n    internal: true\n",
	);
	let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
	resolve_targets_with(
		&mut file,
		Duration::from_secs(5),
		recording(Some(vec![ip("203.0.113.7")]), calls.clone()),
	)
	.await
	.unwrap();
	assert_eq!(
		*calls.lock().unwrap(),
		vec![("api.example.com.".to_string(), 8443)]
	);
}

#[tokio::test]
async fn a_literal_address_is_not_looked_up_and_is_written_as_a_forward() {
	// A literal is written as a forward, and `up` has nothing to look up for it.
	// A literal the proxy refuses is not loaded at all (see `rules_file_tests`).
	let mut file = loaded(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"203.0.113.7:443\"\nnetworks:\n  inside:\n    internal: true\n",
	);
	let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
	resolve_targets_with(
		&mut file,
		Duration::from_secs(5),
		recording(None, calls.clone()),
	)
	.await
	.expect("a literal is not resolved at up");
	assert!(calls.lock().unwrap().is_empty());
	assert!(rules_text(&file).contains("forward 443 203.0.113.7 443"));
}

#[tokio::test]
async fn one_address_listed_twice_is_written_once() {
	let mut file = loaded(NAMED);
	let calls = Arc::new(AtomicUsize::new(0));
	resolve_targets_with(
		&mut file,
		Duration::from_secs(5),
		answering(vec![ip("203.0.113.7"), ip("203.0.113.7")], calls),
	)
	.await
	.unwrap();
	let text = rules_text(&file);
	assert!(
		text.contains("fixed 443 api.example.com 443 203.0.113.7\n"),
		"{text}"
	);
	assert_eq!(text.matches("203.0.113.7").count(), 1, "{text}");
}

#[tokio::test]
async fn a_declaration_with_only_hosts_is_not_looked_up() {
	let mut file = loaded(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\nnetworks:\n  inside:\n    internal: true\n",
	);
	let before = rules_text(&file);
	let calls = Arc::new(AtomicUsize::new(0));
	resolve_targets_with(
		&mut file,
		Duration::from_secs(5),
		answering(vec![ip("203.0.113.7")], calls.clone()),
	)
	.await
	.unwrap();
	assert_eq!(calls.load(Ordering::SeqCst), 0);
	assert_eq!(rules_text(&file), before);
}

#[tokio::test]
async fn when_one_of_two_names_fails_neither_config_is_changed() {
	let mut file = loaded(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"a.example.com:443\"\n      - tcp: \"b.example.com:8443\"\nnetworks:\n  inside:\n    internal: true\n",
	);
	let before = rules_text(&file);
	let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
	let lookup = {
		let calls = calls.clone();
		move |host: String, port: u16| {
			if let Ok(mut seen) = calls.lock() {
				seen.push((host.clone(), port));
			}
			let answer = if host.starts_with("a.") {
				Ok(vec![ip("203.0.113.7")])
			} else {
				Err(io::Error::other("no such host"))
			};
			std::future::ready(answer)
		}
	};
	assert!(
		resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
			.await
			.is_err()
	);
	assert_eq!(
		rules_text(&file),
		before,
		"the first name is not written either"
	);
}

#[tokio::test]
async fn a_missing_rules_config_stops_the_run_and_says_so() {
	let mut file = loaded(NAMED);
	file.configs.shift_remove("egress-app");
	let calls = Arc::new(AtomicUsize::new(0));
	let err = resolve_targets_with(
		&mut file,
		Duration::from_secs(5),
		answering(vec![ip("203.0.113.7")], calls),
	)
	.await
	.expect_err("the config must exist");
	assert!(err.to_string().contains("load the file again"), "{err}");
}

#[tokio::test]
async fn many_names_resolve_concurrently_within_the_bound() {
	use std::time::Instant;
	let mut yaml = String::from(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n",
	);
	for i in 0..10 {
		yaml.push_str(&format!("      - tcp: \"n{i}.example:{}\"\n", 9000 + i));
	}
	yaml.push_str("networks:\n  inside:\n    internal: true\n");
	let mut file = loaded(&yaml);
	let lookup = |_h: String, _p: u16| async {
		tokio::time::sleep(Duration::from_millis(200)).await;
		Ok::<Vec<IpAddr>, io::Error>(vec![ip("203.0.113.7")])
	};
	let started = Instant::now();
	resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect("every name resolves");
	let took = started.elapsed();
	// Ten lookups of 200 ms in sequence take two seconds; with the bound of eight they overlap.
	assert!(took < Duration::from_millis(1000), "took {took:?}");
}

#[tokio::test]
async fn a_failing_second_name_leaves_the_first_config_unchanged() {
	const TWO: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"a.example.com:443\"
      - tcp: \"b.example.com:8443\"
networks:
  inside:
    internal: true
";
	let mut file = loaded(TWO);
	let before = rules_text(&file);
	let lookup = |host: String, _port: u16| {
		std::future::ready(if host.starts_with("a.") {
			Ok::<Vec<IpAddr>, io::Error>(vec![ip("203.0.113.7")])
		} else {
			Err(io::Error::other("no such host"))
		})
	};
	let err = resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect_err("the second name does not resolve")
		.to_string();
	assert!(err.contains("b.example.com"), "{err}");
	assert_eq!(
		rules_text(&file),
		before,
		"no config is updated on a failed run"
	);
}

#[tokio::test]
async fn a_private_address_without_the_mark_says_how_to_allow_it() {
	let mut file = loaded(NAMED);
	let calls = Arc::new(AtomicUsize::new(0));
	let err = resolve_targets_with(
		&mut file,
		Duration::from_secs(5),
		answering(vec![ip("10.0.0.5")], calls),
	)
	.await
	.expect_err("a private address without the mark is refused");
	let msg = err.to_string();
	assert!(msg.contains("refuses (private)"), "{msg}");
	assert!(
		msg.ends_with(
			"; set private: true on this entry to allow it; the rule is not written, so up stops"
		),
		"{msg}"
	);
}
