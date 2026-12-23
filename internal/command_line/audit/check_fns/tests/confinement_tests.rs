use podup::compose::types::{ComposeFile, Service};

use super::{
	check_custom_confinement_profile, check_custom_selinux_label, check_unmasked_system_paths,
};

fn service(entries: &[&str]) -> Service {
	let list = entries
		.iter()
		.map(|entry| format!("\"{entry}\""))
		.collect::<Vec<_>>()
		.join(", ");
	let yaml = format!("services:\n  web:\n    image: alpine\n    security_opt: [{list}]\n");
	podup::parse_str(&yaml)
		.expect("the fixture must parse")
		.services
		.swap_remove("web")
		.expect("the fixture declares `web`")
}

#[test]
fn custom_confinement_profile_reports_seccomp_and_apparmor_in_both_spellings() {
	for entry in [
		"seccomp=/etc/podman/strict.json",
		"seccomp:/etc/podman/strict.json",
		"apparmor=my-profile",
		"apparmor:my-profile",
	] {
		let findings =
			check_custom_confinement_profile("web", &service(&[entry]), &ComposeFile::default());
		assert_eq!(findings.len(), 1, "{entry}: {findings:#?}");
		assert_eq!(findings[0].check, "custom_confinement_profile");
		assert!(findings[0].reason.contains(entry));
		assert!(findings[0].reason.ends_with("reported, not assessed"));
	}
}

#[test]
fn custom_confinement_profile_is_silent_for_empty_and_non_custom_values() {
	for entry in [
		"seccomp=",
		"apparmor:",
		"seccomp=unconfined",
		"apparmor:unconfined",
		"label=disable",
		"mask=",
		"no-new-privileges:true",
		"unknown=value",
	] {
		assert!(
			check_custom_confinement_profile("web", &service(&[entry]), &ComposeFile::default())
				.is_empty(),
			"{entry}"
		);
	}
}

#[test]
fn default_profile_names_are_reported_because_the_engine_passes_them_through() {
	for entry in [
		"seccomp=default",
		"seccomp=runtime/default",
		"apparmor=default",
		"apparmor=runtime/default",
	] {
		assert_eq!(
			check_custom_confinement_profile("web", &service(&[entry]), &ComposeFile::default())
				.len(),
			1,
			"{entry}"
		);
	}
}

#[test]
fn custom_selinux_label_reports_supported_components_in_both_spellings() {
	for entry in [
		"label=user:system_u",
		"label:role:system_r",
		"label=type:container_t",
		"label:level:s0",
	] {
		let findings =
			check_custom_selinux_label("web", &service(&[entry]), &ComposeFile::default());
		assert_eq!(findings.len(), 1, "{entry}: {findings:#?}");
		assert_eq!(findings[0].check, "custom_selinux_label");
		assert!(findings[0].reason.contains(entry));
		assert!(findings[0].reason.ends_with("reported, not assessed"));
	}
}

#[test]
fn custom_selinux_label_ignores_empty_or_other_options() {
	for entry in [
		"label=",
		"label=user:",
		"label=disable",
		"seccomp=unconfined",
		"mask=",
		"no-new-privileges:true",
		"unknown=value",
	] {
		assert!(
			check_custom_selinux_label("web", &service(&[entry]), &ComposeFile::default())
				.is_empty(),
			"{entry}"
		);
	}
}

#[test]
fn unmasked_system_paths_reports_entries_in_both_spellings() {
	for entry in ["unmask=/proc/kcore", "unmask:/sys/kernel/security"] {
		let findings =
			check_unmasked_system_paths("web", &service(&[entry]), &ComposeFile::default());
		assert_eq!(findings.len(), 1, "{entry}: {findings:#?}");
		assert_eq!(findings[0].check, "unmasked_system_paths");
		assert!(findings[0].reason.contains(entry));
		assert_eq!(
			findings[0].reason,
			format!("security_opt: {entry} shows the container a system path the runtime hides")
		);
	}
	let findings =
		check_unmasked_system_paths("web", &service(&["unmask=ALL"]), &ComposeFile::default());
	assert_eq!(findings.len(), 1);
	assert_eq!(
		findings[0].reason,
		"security_opt: unmask=ALL shows the container every system path the runtime hides"
	);
}

#[test]
fn unmasked_system_paths_ignores_empty_or_other_options() {
	for entry in [
		"unmask=",
		"unmask:",
		"mask=/proc/kcore",
		"seccomp=unconfined",
		"label=disable",
		"no-new-privileges:true",
		"unknown=value",
	] {
		assert!(
			check_unmasked_system_paths("web", &service(&[entry]), &ComposeFile::default())
				.is_empty(),
			"{entry}"
		);
	}
}

#[test]
fn each_check_returns_one_finding_per_matching_entry() {
	let file = ComposeFile::default();
	assert_eq!(
		check_custom_confinement_profile(
			"web",
			&service(&["seccomp=profile", "apparmor=profile"]),
			&file
		)
		.len(),
		2
	);
	assert_eq!(
		check_custom_selinux_label("web", &service(&["label=user:u", "label=type:t"]), &file).len(),
		2
	);
	assert_eq!(
		check_unmasked_system_paths(
			"web",
			&service(&["unmask=/proc/a", "unmask=/proc/b"]),
			&file
		)
		.len(),
		2
	);
}

#[test]
fn unconfined_security_opt_and_custom_profile_are_mutually_exclusive() {
	let file = ComposeFile::default();
	let unconfined = service(&["seccomp=unconfined"]);
	assert!(check_custom_confinement_profile("web", &unconfined, &file).is_empty());
	assert_eq!(
		super::super::check_unconfined_security_opt("web", &unconfined, &file)[0].check,
		"unconfined_security_opt"
	);
	let profile = service(&["seccomp=/etc/podman/strict.json"]);
	assert_eq!(
		check_custom_confinement_profile("web", &profile, &file)[0].check,
		"custom_confinement_profile"
	);
	assert!(super::super::check_unconfined_security_opt("web", &profile, &file).is_empty());
}

#[test]
fn security_opt_keys_and_values_are_read_as_the_engine_reads_them() {
	// The engine keeps the text on each side of the first `:` or `=` as it
	// is, so `unmask =ALL` is a key the engine does not know and is silent.
	let findings =
		check_unmasked_system_paths("web", &service(&["unmask =ALL"]), &ComposeFile::default());
	assert!(findings.is_empty(), "{findings:?}");
	let findings =
		check_unmasked_system_paths("web", &service(&["unmask=ALL"]), &ComposeFile::default());
	assert_eq!(findings.len(), 1, "{findings:?}");
	// A value with a leading space is the profile path the engine receives.
	let findings = check_custom_confinement_profile(
		"web",
		&service(&["seccomp= /etc/podman/strict.json"]),
		&ComposeFile::default(),
	);
	assert_eq!(findings.len(), 1, "{findings:?}");
}

#[test]
fn a_filetype_label_is_a_custom_selinux_label_as_quadlet_maps_it() {
	let findings = check_custom_selinux_label(
		"web",
		&service(&["label=filetype:container_file_t"]),
		&ComposeFile::default(),
	);
	assert_eq!(findings.len(), 1, "{findings:?}");
}

#[test]
fn a_bare_no_new_privileges_entry_is_read_the_same_way_by_every_check() {
	// The engine reads an entry with no separator as the key with an empty
	// value, and `no-new-privileges` with an empty value means enabled.
	let entries = service(&["no-new-privileges"]);
	assert!(check_custom_confinement_profile("web", &entries, &ComposeFile::default()).is_empty());
	assert!(check_custom_selinux_label("web", &entries, &ComposeFile::default()).is_empty());
	assert!(check_unmasked_system_paths("web", &entries, &ComposeFile::default()).is_empty());
	assert!(
		super::super::check_no_new_privileges_off("web", &entries, &ComposeFile::default())
			.is_empty()
	);
}
