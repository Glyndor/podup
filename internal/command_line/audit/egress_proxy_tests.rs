//! The audit walks a generated egress proxy like any service. The proxy keeps
//! its root read-only, drops every capability, has limits and no ports, so the
//! audit reports nothing on it. The file goes through the public loader, which
//! is where the proxies are generated.

use std::path::PathBuf;

use super::audit_file;
use podup::compose::parse_files_with_project_in;

#[test]
fn the_generated_proxy_has_no_audit_finding() {
	let yaml = "services:
  app:
    image: x
    networks: [inside]
    x-podup-egress:
      - host: example.com
      - tcp: \"db.example:5432\"
networks:
  inside:
    internal: true
";
	let path: PathBuf =
		std::env::temp_dir().join(format!("podup-egress-audit-{}.yaml", std::process::id()));
	std::fs::write(&path, yaml).unwrap();
	let loaded = parse_files_with_project_in(std::slice::from_ref(&path), &[], true, None, None);
	let _ = std::fs::remove_file(&path);
	let file = loaded.expect("the declaration loads");
	assert!(
		file.services.contains_key("app-egress"),
		"the proxy is generated"
	);
	let report = audit_file(&file, &[]);
	let on_proxy: Vec<_> = report
		.findings
		.iter()
		.filter(|finding| finding.service == "app-egress")
		.collect();
	assert!(on_proxy.is_empty(), "{on_proxy:?}");
}
