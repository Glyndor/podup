//! The `up`-time lookup of `tcp:` names, by order, scope and count: which
//! failure is named, how many lookups a name takes, how many addresses are kept,
//! and how many run at once.

use std::collections::HashSet;
use std::io;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::{resolve_targets_scoped_with, resolve_targets_with};
use crate::compose::egress::add_proxies;
use crate::compose::types::ComposeFile;
use crate::parse_str;

fn loaded(yaml: &str) -> ComposeFile {
	let mut file = parse_str(yaml).unwrap();
	crate::compose::normalize_default_network(&mut file);
	add_proxies(&mut file).unwrap();
	file
}

fn rules_text(file: &ComposeFile, owner: &str) -> String {
	file.configs[format!("egress-{owner}").as_str()]
		.content
		.clone()
		.unwrap_or_default()
}

fn ip(text: &str) -> IpAddr {
	text.parse().unwrap()
}

fn service_with(tcp: &[&str]) -> String {
	let entries: String = tcp
		.iter()
		.map(|t| format!("      - tcp: \"{t}\"\n"))
		.collect();
	format!(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n{entries}networks:\n  inside:\n    internal: true\n"
	)
}

fn failing(_host: String, _port: u16) -> std::future::Ready<io::Result<Vec<IpAddr>>> {
	std::future::ready(Err(io::Error::other("no such host")))
}

#[tokio::test]
async fn two_names_that_both_fail_name_the_first_in_file_order() {
	let mut file = loaded(&service_with(&["a.example.com:443", "b.example.com:8443"]));
	let err = resolve_targets_with(&mut file, Duration::from_secs(5), failing)
		.await
		.expect_err("neither name resolves")
		.to_string();
	assert!(err.contains("a.example.com"), "{err}");
	assert!(!err.contains("b.example.com"), "{err}");
}

#[tokio::test]
async fn a_name_declared_with_a_trailing_dot_is_asked_once_with_one_dot() {
	let mut file = loaded(&service_with(&["api.example.com.:443"]));
	let asked = Arc::new(Mutex::new(Vec::new()));
	let seen = asked.clone();
	let lookup = move |host: String, _port: u16| {
		seen.lock().unwrap().push(host);
		std::future::ready(Ok::<Vec<IpAddr>, io::Error>(vec![ip("203.0.113.7")]))
	};
	resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect("the name resolves");
	assert_eq!(*asked.lock().unwrap(), ["api.example.com."]);
}

#[tokio::test]
async fn an_uppercase_name_is_asked_in_its_normalised_form() {
	let mut file = loaded(&service_with(&["API.Example.com:443"]));
	let asked = Arc::new(Mutex::new(Vec::new()));
	let seen = asked.clone();
	let lookup = move |host: String, _port: u16| {
		seen.lock().unwrap().push(host);
		std::future::ready(Ok::<Vec<IpAddr>, io::Error>(vec![ip("203.0.113.7")]))
	};
	resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect("the name resolves");
	assert_eq!(*asked.lock().unwrap(), ["api.example.com."]);
	assert!(
		rules_text(&file, "app").contains("fixed 443 api.example.com 443 203.0.113.7"),
		"{}",
		rules_text(&file, "app")
	);
}

#[tokio::test]
async fn one_name_on_two_ports_is_looked_up_twice_and_written_twice() {
	let mut file = loaded(&service_with(&[
		"api.example.com:443",
		"api.example.com:8443",
	]));
	let calls = Arc::new(Mutex::new(0usize));
	let counted = calls.clone();
	let lookup = move |_host: String, _port: u16| {
		*counted.lock().unwrap() += 1;
		std::future::ready(Ok::<Vec<IpAddr>, io::Error>(vec![ip("203.0.113.7")]))
	};
	resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect("both ports resolve");
	assert_eq!(*calls.lock().unwrap(), 2);
	let text = rules_text(&file, "app");
	assert!(
		text.contains("fixed 443 api.example.com 443 203.0.113.7"),
		"{text}"
	);
	assert!(
		text.contains("fixed 8443 api.example.com 8443 203.0.113.7"),
		"{text}"
	);
}

#[tokio::test]
async fn twenty_public_addresses_keep_the_first_sixteen() {
	let mut file = loaded(&service_with(&["api.example.com:443"]));
	let addresses: Vec<IpAddr> = (1..=20).map(|n| ip(&format!("203.0.113.{n}"))).collect();
	let lookup = move |_host: String, _port: u16| {
		std::future::ready(Ok::<Vec<IpAddr>, io::Error>(addresses.clone()))
	};
	resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect("the name resolves");
	let text = rules_text(&file, "app");
	let line = text
		.lines()
		.find(|l| l.starts_with("fixed 443 "))
		.unwrap_or_default();
	// `fixed`, the name, the port, the port again, then the addresses.
	assert_eq!(line.split_whitespace().count(), 4 + 16, "{text}");
	assert!(line.ends_with("203.0.113.16"), "{line}");
}

#[tokio::test]
async fn nine_names_run_within_the_bound_of_eight() {
	let names: Vec<String> = (1..=9)
		.map(|n| format!("n{n}.example.com:800{n}"))
		.collect();
	let refs: Vec<&str> = names.iter().map(String::as_str).collect();
	let mut file = loaded(&service_with(&refs));
	let lookup = |_host: String, _port: u16| async {
		tokio::time::sleep(Duration::from_millis(200)).await;
		Ok::<Vec<IpAddr>, io::Error>(vec![ip("203.0.113.7")])
	};
	let started = Instant::now();
	resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect("all nine resolve");
	let took = started.elapsed();
	// Eight at once and the ninth after them: two rounds of 200 ms, never one and never nine.
	assert!(
		took >= Duration::from_millis(380),
		"too fast for a bound of eight: {took:?}"
	);
	assert!(
		took < Duration::from_millis(800),
		"not concurrent: {took:?}"
	);
}

#[tokio::test]
async fn only_the_enabled_owner_is_looked_up_and_rewritten() {
	let mut file = loaded(
		"services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"api.example.com:443\"\n  other:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"other.example.com:443\"\nnetworks:\n  inside:\n    internal: true\n",
	);
	let before = rules_text(&file, "other");
	let asked = Arc::new(Mutex::new(Vec::new()));
	let seen = asked.clone();
	let lookup = move |host: String, _port: u16| {
		seen.lock().unwrap().push(host);
		std::future::ready(Ok::<Vec<IpAddr>, io::Error>(vec![ip("203.0.113.7")]))
	};
	let enabled: HashSet<String> = ["app".to_string()].into_iter().collect();
	resolve_targets_scoped_with(&mut file, &enabled, Duration::from_secs(5), lookup)
		.await
		.expect("the enabled name resolves");
	assert_eq!(*asked.lock().unwrap(), ["api.example.com."]);
	assert_eq!(
		rules_text(&file, "other"),
		before,
		"the other owner keeps its text"
	);
	assert!(rules_text(&file, "app").contains("fixed 443 api.example.com"));
}

#[tokio::test]
async fn a_first_name_that_fails_is_named_and_no_config_changes() {
	let mut file = loaded(&service_with(&["a.example.com:443", "b.example.com:8443"]));
	let before = rules_text(&file, "app");
	let asked = Arc::new(Mutex::new(Vec::new()));
	let seen = asked.clone();
	let lookup = move |host: String, _port: u16| {
		seen.lock().unwrap().push(host.clone());
		std::future::ready(if host.starts_with("a.") {
			Err(io::Error::other("no such host"))
		} else {
			Ok(vec![ip("203.0.113.7")])
		})
	};
	let err = resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect_err("the first name does not resolve")
		.to_string();
	assert!(err.contains("a.example.com"), "{err}");
	assert_eq!(
		rules_text(&file, "app"),
		before,
		"no config is updated on a failed run"
	);
}

const BOTH_FORMS: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - host: example.com\n      - tcp: \"api.example.com:443\"\nnetworks:\n  inside:\n    internal: true\n";

#[tokio::test]
async fn a_host_entry_and_a_tcp_entry_in_one_service_are_both_written() {
	let mut file = loaded(BOTH_FORMS);
	let lookup = |_host: String, _port: u16| {
		std::future::ready(Ok::<Vec<IpAddr>, io::Error>(vec![ip("203.0.113.7")]))
	};
	resolve_targets_with(&mut file, Duration::from_secs(5), lookup)
		.await
		.expect("the name resolves");
	let text = rules_text(&file, "app");
	assert!(text.contains("allow example.com 443"), "{text}");
	assert!(
		text.contains("fixed 443 api.example.com 443 203.0.113.7"),
		"{text}"
	);
}

#[tokio::test]
async fn a_failing_owner_leaves_another_owners_config_unchanged() {
	const TWO: &str = "services:\n  app:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"api.example.com:443\"\n  other:\n    image: x\n    networks: [inside]\n    x-podup-egress:\n      - tcp: \"other.example.com:443\"\nnetworks:\n  inside:\n    internal: true\n";
	let mut file = loaded(TWO);
	let before = rules_text(&file, "app");
	let lookup = |host: String, _port: u16| {
		std::future::ready(if host.starts_with("api.") {
			Ok::<Vec<IpAddr>, io::Error>(vec![ip("203.0.113.7")])
		} else {
			Err(io::Error::other("no such host"))
		})
	};
	let enabled: HashSet<String> = ["app".to_string(), "other".to_string()]
		.into_iter()
		.collect();
	resolve_targets_scoped_with(&mut file, &enabled, Duration::from_secs(5), lookup)
		.await
		.expect_err("the other owner's name does not resolve");
	assert_eq!(rules_text(&file, "app"), before);
}
