//! Serve tests for the mark `private` on `forward` and `fixed` lines of a version 3 rules file.

use std::net::IpAddr;
use std::sync::Arc;

use super::tests::{read_all, within};
use super::{fixed, forward, Outcome, Shared};
use crate::rules::{FixedForward, Rules};
use crate::serve::testkit::{listener, pair, quick, Fake};

/// Rules of version 3 with the given body after a fixed header.
fn v3(body: &str) -> Rules {
	Rules::parse(&format!("podup-egress 3\nlisten 3128\n{body}"))
		.expect("the rules of the test parse")
}

/// Serves the first forward of `body` on a connection whose client reads what comes back.
async fn run_forward(body: &str, fake: Fake) -> (Outcome, Arc<Shared<Fake>>, Vec<u8>) {
	let shared = Arc::new(Shared {
		rules: v3(body),
		outside: fake,
		limits: quick(),
	});
	let (mut client, mut near) = pair().await;
	let task_shared = Arc::clone(&shared);
	let task = tokio::spawn(async move {
		let rule = &task_shared.rules.forwards()[0];
		forward(&task_shared, &mut near, rule).await
	});
	let outcome = within(task).await.expect("the task ends");
	let bytes = within(read_all(&mut client)).await;
	(outcome, shared, bytes)
}

#[tokio::test]
async fn a_private_forward_reaches_a_private_address() {
	let (destination, route) = listener().await;
	let fake = Fake::default().route("10.1.2.3:5432", route);
	let shared = Arc::new(Shared {
		rules: v3("forward 5432 10.1.2.3 5432 private\n"),
		outside: fake,
		limits: quick(),
	});
	let (client, mut near) = pair().await;
	let task_shared = Arc::clone(&shared);
	let task = tokio::spawn(async move {
		let rule = &task_shared.rules.forwards()[0];
		forward(&task_shared, &mut near, rule).await
	});
	let (far, _) = within(destination.accept())
		.await
		.expect("the destination accepts");
	drop(client);
	drop(far);
	let outcome = within(task).await.expect("the task ends");
	assert_eq!(outcome.verdict, "allowed");
	assert_eq!(
		outcome.address,
		Some("10.1.2.3".parse::<IpAddr>().expect("the address parses"))
	);
	assert_eq!(shared.outside.tried().len(), 1);
}

#[tokio::test]
async fn a_forward_without_the_mark_never_reaches_a_private_address() {
	let (_destination, route) = listener().await;
	let fake = Fake::default().route("10.1.2.3:5432", route);
	let (outcome, shared, bytes) = run_forward("forward 5432 10.1.2.3 5432\n", fake).await;
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "private");
	assert!(shared.outside.tried().is_empty());
	assert!(bytes.is_empty());
}

#[tokio::test]
async fn a_private_forward_to_a_name_on_loopback_is_denied_and_nothing_is_connected() {
	let fake = Fake::default().name("db.example.org", &["127.0.0.1"]);
	let (outcome, shared, bytes) =
		run_forward("forward 5432 db.example.org 5432 private\n", fake).await;
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "loopback");
	assert!(shared.outside.tried().is_empty());
	assert!(bytes.is_empty());
}

#[tokio::test]
async fn a_private_forward_to_a_name_on_the_metadata_address_is_denied_and_nothing_is_connected() {
	let fake = Fake::default().name("db.example.org", &["169.254.169.254"]);
	let (outcome, shared, bytes) =
		run_forward("forward 5432 db.example.org 5432 private\n", fake).await;
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "link_local");
	assert!(shared.outside.tried().is_empty());
	assert!(bytes.is_empty());
}

/// Serves one fixed rule whose far end is already gone, so the tunnel ends as soon as it opens.
async fn run_fixed(rule: FixedForward, fake: Fake) -> (Outcome, Arc<Shared<Fake>>) {
	let (far, mut near) = pair().await;
	drop(far);
	let shared = Arc::new(Shared {
		rules: v3(""),
		outside: fake,
		limits: quick(),
	});
	let outcome = within(fixed(&shared, &mut near, &rule)).await;
	(outcome, shared)
}

fn private_fixed(addresses: &[&str]) -> FixedForward {
	FixedForward {
		listen: 5432,
		name: "db.internal".to_string(),
		port: 5432,
		addresses: addresses
			.iter()
			.map(|text| text.parse().expect("the test address parses"))
			.collect(),
		private: true,
	}
}

#[tokio::test]
async fn a_private_fixed_line_to_loopback_is_denied_and_nothing_is_connected() {
	let (outcome, shared) = run_fixed(private_fixed(&["127.0.0.1"]), Fake::default()).await;
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "loopback");
	assert!(shared.outside.tried().is_empty());
}

#[tokio::test]
async fn a_private_fixed_line_to_the_metadata_address_is_denied_and_nothing_is_connected() {
	let (outcome, shared) = run_fixed(private_fixed(&["169.254.169.254"]), Fake::default()).await;
	assert_eq!(outcome.verdict, "denied");
	assert_eq!(outcome.reason, "link_local");
	assert!(shared.outside.tried().is_empty());
}
