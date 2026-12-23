use super::mounts::{check_mount_missing_hardening, check_tmpfs_unbounded};
use podup::compose::types::{ComposeFile, Service};

fn checks(yaml: &str) -> (Vec<String>, Vec<String>) {
	let file: ComposeFile = podup::parse_str(yaml).expect("compose yaml parses");
	let service: &Service = file.services.get("web").expect("web service exists");
	let tmpfs = check_tmpfs_unbounded("web", service, &file)
		.into_iter()
		.map(|f| f.reason)
		.collect();
	let hardening = check_mount_missing_hardening("web", service, &file)
		.into_iter()
		.map(|f| f.reason)
		.collect();
	(tmpfs, hardening)
}

fn service(body: &str) -> String {
	format!("services:\n  web:\n    image: alpine\n{body}")
}

#[test]
fn tmpfs_size_variants_and_last_size_win() {
	for (mount, fires) in [
		("/run", true),
		("/run:size=64m", false),
		("/run:size=0", true),
		("/run:size=", true),
		("/run:size=64m,size=0", true),
		("/run:size=50%", false),
	] {
		let (findings, _) = checks(&service(&format!("    tmpfs:\n      - '{mount}'\n")));
		assert_eq!(findings.len(), usize::from(fires), "{mount}: {findings:?}");
	}
}

#[test]
fn long_tmpfs_requires_a_nonzero_size_and_read_only_root_does_not_matter() {
	let missing =
		service("    read_only: true\n    volumes:\n      - type: tmpfs\n        target: /run\n");
	let set = service("    volumes:\n      - type: tmpfs\n        target: /run\n        tmpfs:\n          size: 64\n");
	assert_eq!(
		checks(&missing).0,
		["tmpfs /run has no size limit: set size="]
	);
	assert!(checks(&set).0.is_empty());
	assert!(checks(&service("    read_only: true\n")).0.is_empty());
}

#[test]
fn tmpfs_with_noexec_is_hardened_and_short_and_long_mount_reasons_match() {
	let (_, short) = checks(&service("    volumes: ['cache:/app/cache:noexec']\n"));
	let (_, long) = checks(&service("    volumes:\n      - type: volume\n        source: cache\n        target: /app/cache\n        volume:\n          noexec: true\n"));
	assert_eq!(short, long);
	assert!(short.is_empty());
	assert!(checks(&service("    tmpfs: ['/run:size=64m,noexec']\n"))
		.1
		.is_empty());
}

#[test]
fn tmpfs_short_mount_hardening_and_size_units() {
	let (_, missing) = checks(&service("    tmpfs: ['/run:size=64m']\n"));
	assert_eq!(missing, ["mount /run is writable and lacks noexec"]);
	assert!(checks(&service("    tmpfs: ['/run:size=64m,noexec']\n"))
		.1
		.is_empty());
	let (_, flags) = checks(&service("    tmpfs: ['/run:size=64m,noexec,suid,dev']\n"));
	assert_eq!(flags, ["mount /run is writable and lacks nosuid, nodev"]);
	assert_eq!(
		checks(&service("    tmpfs: ['/run:size=64mk']\n")).0.len(),
		1
	);
}

#[test]
fn anonymous_volume_bind_mount_and_image_mount_are_handled() {
	assert_eq!(checks(&service("    volumes: ['/data']\n")).1.len(), 1);
	assert!(checks(&service("    volumes: ['./d:/b:ro,noexec']\n"))
		.1
		.is_empty());
}

#[test]
fn short_mount_flags_are_ordered_and_last_value_wins() {
	let (_, noexec_exec) = checks(&service("    volumes: ['cache:/data:noexec,exec']\n"));
	let (_, exec_noexec) = checks(&service("    volumes: ['cache:/data:exec,noexec']\n"));
	assert_eq!(noexec_exec, ["mount /data is writable and lacks noexec"]);
	assert!(exec_noexec.is_empty());
	let (_, suid_dev) = checks(&service("    volumes: ['cache:/data:suid,dev']\n"));
	assert_eq!(
		suid_dev,
		["mount /data is writable and lacks noexec, nosuid, nodev"]
	);
}

#[test]
fn read_only_mounts_are_skipped_in_both_forms() {
	assert!(checks(&service("    volumes: ['cache:/data:ro']\n"))
		.1
		.is_empty());
	assert!(checks(&service("    volumes:\n      - type: volume\n        source: cache\n        target: /data\n        read_only: true\n")).1.is_empty());
}

#[test]
fn writable_named_bind_and_anonymous_mounts_fire_once_each() {
	let yaml = service("    volumes: ['cache:/named', './host:/bind', /anonymous]\n");
	let (_, findings) = checks(&yaml);
	assert_eq!(findings.len(), 3, "{findings:?}");
	assert!(findings.iter().any(|f| f.contains("/named")));
	assert!(findings.iter().any(|f| f.contains("/bind")));
	assert!(findings.iter().any(|f| f.contains("/anonymous")));
	assert!(checks(&service("")).1.is_empty());
}

#[test]
fn multiple_mounts_produce_multiple_findings() {
	let (_, findings) = checks(&service("    volumes: ['cache:/one', './host:/two']\n"));
	assert_eq!(findings.len(), 2);
}

#[test]
fn tmpfs_size_accepts_every_byte_suffix_the_engine_reads() {
	for size in [
		"1024b", "1024", "64k", "64kb", "64KiB", "64m", "64MB", "64MiB", "1g", "1G", "1t", "1p",
		"50%",
	] {
		let (findings, _) = checks(&service(&format!(
			"    tmpfs:\n      - '/run:size={size}'\n"
		)));
		assert!(findings.is_empty(), "size={size}: {findings:?}");
	}
	for size in ["0", "0b", "0m", "", "lots", "-1"] {
		let (findings, _) = checks(&service(&format!(
			"    tmpfs:\n      - '/run:size={size}'\n"
		)));
		assert_eq!(findings.len(), 1, "size={size}: {findings:?}");
	}
}

#[test]
fn a_long_form_tmpfs_size_of_zero_is_unbounded() {
	let zero = service(
		"    volumes:\n      - type: tmpfs\n        target: /run\n        tmpfs:\n          size: 0\n",
	);
	assert_eq!(checks(&zero).0.len(), 1, "{zero}");
}

#[test]
fn a_long_form_bind_with_no_options_reports_every_missing_option() {
	// `bind:` is not read for hardening: the mount is judged on the options
	// the file states, and the runtime's own defaults are not counted.
	let (_, hardening) = checks(&service(
		"    volumes:\n      - type: bind\n        source: ./data\n        target: /data\n        bind: {}\n",
	));
	assert_eq!(hardening.len(), 1, "{hardening:?}");
	assert!(hardening[0].contains("noexec"), "{hardening:?}");
}

#[test]
fn a_zero_percent_tmpfs_size_is_unbounded() {
	let (findings, _) = checks(&service("    tmpfs:\n      - '/run:size=0%'\n"));
	assert_eq!(findings.len(), 1, "{findings:?}");
}
