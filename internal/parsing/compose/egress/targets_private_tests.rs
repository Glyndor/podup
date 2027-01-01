//! The `up`-time lookup of a `tcp:` name marked `private: true`: an address it
//! resolves to is admitted only as a private one, and only on a proxy that
//! reads version 3 of the rules file.

use std::sync::atomic::AtomicUsize;
use std::sync::Arc;
use std::time::Duration;

use super::resolve_targets_for_proxy;
use super::resolve_targets_with;
use super::tests::{answering, ip, loaded, rules_text};

const PRIVATE_NAMED: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - tcp: \"api.example.com:443\"
        private: true
networks:
  inside:
    internal: true
";

#[tokio::test]
async fn a_private_name_admits_a_private_address_and_writes_version_three() {
	let mut file = loaded(PRIVATE_NAMED);
	let calls = Arc::new(AtomicUsize::new(0));
	resolve_targets_for_proxy(
		&mut file,
		Duration::from_secs(5),
		answering(vec![ip("10.0.0.5")], calls),
		3,
	)
	.await
	.expect("a private name with the mark admits a private address");
	let text = rules_text(&file);
	assert!(text.starts_with("podup-egress 3\n"), "{text}");
	assert!(
		text.contains("fixed 443 api.example.com 443 10.0.0.5 private\n"),
		"{text}"
	);
}

#[tokio::test]
async fn a_private_name_on_a_version_two_proxy_is_refused_and_the_config_stays() {
	let mut file = loaded(PRIVATE_NAMED);
	let before = rules_text(&file);
	let calls = Arc::new(AtomicUsize::new(0));
	let err = resolve_targets_for_proxy(
		&mut file,
		Duration::from_secs(5),
		answering(vec![ip("10.0.0.5")], calls),
		2,
	)
	.await
	.expect_err("a version 2 proxy reads no version 3, so version 3 is refused");
	assert!(
		err.to_string()
			.contains("needs a newer egress proxy than the one this podup starts"),
		"{err}"
	);
	assert_eq!(rules_text(&file), before);
}

#[tokio::test]
async fn a_private_name_loads_with_version_three_under_the_constant() {
	let mut file = loaded(PRIVATE_NAMED);
	let calls = Arc::new(AtomicUsize::new(0));
	resolve_targets_with(
		&mut file,
		Duration::from_secs(5),
		answering(vec![ip("10.0.0.5")], calls),
	)
	.await
	.expect("PROXY_RULES_VERSION reads version 3, so a private name loads");
	let text = rules_text(&file);
	assert!(text.starts_with("podup-egress 3\n"), "{text}");
	assert!(
		text.contains("fixed 443 api.example.com 443 10.0.0.5 private\n"),
		"{text}"
	);
}

#[tokio::test]
async fn a_private_name_resolving_to_the_metadata_address_is_refused_without_a_way_out() {
	let mut file = loaded(PRIVATE_NAMED);
	let calls = Arc::new(AtomicUsize::new(0));
	let err = resolve_targets_with(
		&mut file,
		Duration::from_secs(5),
		answering(vec![ip("169.254.169.254")], calls),
	)
	.await
	.expect_err("the metadata address is never admitted");
	let msg = err.to_string();
	assert!(msg.contains("refuses (link_local)"), "{msg}");
	assert!(!msg.contains("set private: true"), "{msg}");
}
