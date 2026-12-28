//! `generate quadlet` refuses, whatever profiles are active, a file that
//! declares what the export cannot write, and exports the rest as before.
//! The declaring service sits behind an inactive profile, the case a profile
//! filter would otherwise hide from the refusal.

use std::process::{Command, Output};
use tempfile::tempdir;

const EGRESS: &str = "services:
  base:
    image: alpine
  app:
    image: alpine
    profiles: [web]
    networks: [inside]
    x-podup-egress:
      - host: example.com
networks:
  inside:
    internal: true
";

const INGRESS: &str = "services:
  base:
    image: alpine
  app:
    image: alpine
    profiles: [web]
    networks: [inside]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
networks:
  inside:
    internal: true
";

const PLAIN: &str = "services:
  base:
    image: alpine
  web:
    image: alpine
    profiles: [web]
";

/// Run `generate quadlet` on `compose`, in a directory of its own, with no
/// profile active.
fn generate(compose: &str) -> Output {
	let dir = tempdir().expect("tempdir");
	let path = dir.path().join("compose.yaml");
	std::fs::write(&path, compose).expect("write the compose file");
	std::fs::write(
		dir.path().join("ingress.policy"),
		"podup-ingress 1\npublic-host www.example.com\n",
	)
	.expect("write the policy");
	Command::new(env!("CARGO_BIN_EXE_podup"))
		.arg("-f")
		.arg(&path)
		.args(["-p", "tquadlet", "generate", "quadlet"])
		.output()
		.expect("run podup generate quadlet")
}

#[test]
fn an_egress_declaration_behind_an_inactive_profile_is_refused() {
	let out = generate(EGRESS);
	let err = String::from_utf8_lossy(&out.stderr);
	assert!(!out.status.success(), "the export must be refused");
	assert!(
		err.contains("service 'app' declares x-podup-egress or is its egress proxy, and its rules are inline content that the Quadlet export does not write yet"),
		"{err}"
	);
}

#[test]
fn an_ingress_declaration_behind_an_inactive_profile_is_refused() {
	let out = generate(INGRESS);
	let err = String::from_utf8_lossy(&out.stderr);
	assert!(!out.status.success(), "the export must be refused");
	assert!(
		err.contains("service 'app' declares x-podup-ingress, and the policy of its filter is inline content that the Quadlet export does not write yet"),
		"{err}"
	);
}

#[test]
fn a_service_behind_an_inactive_profile_is_exported_as_before() {
	let out = generate(PLAIN);
	let stdout = String::from_utf8_lossy(&out.stdout);
	assert!(
		out.status.success(),
		"{}",
		String::from_utf8_lossy(&out.stderr)
	);
	assert!(stdout.contains("# tquadlet-base.container"), "{stdout}");
	assert!(!stdout.contains("# tquadlet-web.container"), "{stdout}");
}
