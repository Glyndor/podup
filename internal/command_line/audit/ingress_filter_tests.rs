//! The audit walks a generated ingress filter like any service. The filter
//! keeps its root read-only, drops every capability, has limits, and is the
//! only container with a way in, so the audit reports nothing on it. The file
//! goes through the public loader, which is where the filters are generated.

use std::path::PathBuf;

use super::audit_file;
use podup::compose::parse_files_with_project_in;

/// A policy file the operator wrote.
const POLICY: &str = "podup-ingress 1\npublic-host www.example.com\n";

/// A project with one service that declares the filter.
const ONE_SERVICE: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
networks:
  inside:
    internal: true
";

/// The loaded file, with the filter generated.
fn loaded() -> podup::compose::types::ComposeFile {
	let tmp = tempfile::tempdir().expect("a private directory");
	let dir = tmp.path();
	std::fs::write(dir.join("ingress.policy"), POLICY).expect("the policy");
	let path: PathBuf = dir.join("docker-compose.yaml");
	std::fs::write(&path, ONE_SERVICE).expect("the compose file");
	let loaded =
		parse_files_with_project_in(std::slice::from_ref(&path), &[], true, Some(dir), None);
	loaded.expect("the declaration loads")
}

#[test]
fn the_generated_filter_has_no_audit_finding() {
	let file = loaded();
	assert!(
		file.services.contains_key("app-ingress"),
		"the filter is generated"
	);
	let report = audit_file(&file, &[]);
	let on_filter: Vec<_> = report
		.findings
		.iter()
		.filter(|finding| finding.service == "app-ingress")
		.collect();
	assert!(on_filter.is_empty(), "{on_filter:?}");
}

#[test]
fn the_generated_filter_is_not_reported_as_having_a_route_out() {
	let file = loaded();
	let report = audit_file(&file, &["undeclared_outbound"]);
	let on_filter: Vec<_> = report
		.findings
		.iter()
		.filter(|finding| finding.service == "app-ingress")
		.collect();
	assert!(on_filter.is_empty(), "{on_filter:?}");
}
