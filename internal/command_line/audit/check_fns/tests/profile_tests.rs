use super::*;
use podup::parse_str;

fn findings(yaml: &str) -> Vec<Finding> {
	let file = parse_str(yaml).expect("compose parses");
	let service = file
		.services
		.get("web")
		.expect("the fixture declares `web`");
	let mut out = check_profile_no_user("web", service, &file);
	out.extend(check_profile_no_healthcheck("web", service, &file));
	out
}

#[test]
fn a_profiled_service_without_a_user_and_a_healthcheck_is_reported() {
	let found = findings(
		"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\nnetworks:\n  front:\n",
	);
	assert!(
		found.iter().any(|f| f.check == "profile_no_user"),
		"{found:?}"
	);
	assert!(
		found.iter().any(|f| f.check == "profile_no_healthcheck"),
		"{found:?}"
	);
}

#[test]
fn a_service_outside_the_profile_is_not_reported() {
	let found = findings(
		"services:\n  web:\n    image: alpine\n    networks: [front]\nnetworks:\n  front:\n",
	);
	assert!(found.is_empty(), "{found:?}");
}

#[test]
fn a_profiled_service_with_a_user_and_a_healthcheck_is_not_reported() {
	let found = findings(
		"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    user: \"1000:1000\"\n    healthcheck:\n      test: [\"CMD\", \"true\"]\n    networks: [front]\nnetworks:\n  front:\n",
	);
	assert!(found.is_empty(), "{found:?}");
}

fn audited(yaml: &str) -> Vec<Finding> {
	let file = parse_str(yaml).expect("compose parses");
	crate::audit::audit_file(&file, &[]).findings
}

fn checks_of(found: &[Finding], check: &str) -> usize {
	found.iter().filter(|f| f.check == check).count()
}

#[test]
fn a_profiled_job_without_a_user_is_reported_like_a_service() {
	let found = audited(
		"services:\n  app:\n    image: alpine\n    networks: [front]\njobs:\n  migrate:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\n    triggers:\n      manual: true\nnetworks:\n  front:\n",
	);
	assert_eq!(
		found
			.iter()
			.filter(|f| f.check == "profile_no_user" && f.service == "migrate")
			.count(),
		1,
		"{found:?}"
	);
}

#[test]
fn an_empty_or_blank_user_is_no_user() {
	for user in ["\"\"", "\"   \""] {
		let found = findings(&format!(
			"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    user: {user}\n    networks: [front]\nnetworks:\n  front:\n"
		));
		assert_eq!(
			checks_of(&found, "profile_no_user"),
			1,
			"user {user}: {found:?}"
		);
	}
}

#[test]
fn a_disabled_healthcheck_detects_nothing_and_is_reported() {
	let found = findings(
		"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    user: \"1000:1000\"\n    healthcheck:\n      disable: true\n    networks: [front]\nnetworks:\n  front:\n",
	);
	assert_eq!(checks_of(&found, "profile_no_healthcheck"), 1, "{found:?}");
}

#[test]
fn no_new_privileges_switched_off_is_reported_by_the_existing_check() {
	for entry in ["no-new-privileges:false", "no-new-privileges=false"] {
		let found = audited(&format!(
			"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    security_opt: [{entry}]\n    networks: [front]\nnetworks:\n  front:\n"
		));
		assert_eq!(
			checks_of(&found, "no_new_privileges_off"),
			1,
			"{entry}: {found:?}"
		);
	}
}

#[test]
fn a_none_test_is_a_disabled_healthcheck_and_is_reported() {
	let found = findings(
		"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    user: \"1000:1000\"\n    healthcheck:\n      test: [\"NONE\"]\n    networks: [front]\nnetworks:\n  front:\n",
	);
	assert_eq!(checks_of(&found, "profile_no_healthcheck"), 1, "{found:?}");
}
