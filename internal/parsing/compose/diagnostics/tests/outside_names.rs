use super::one_line::logged;
use super::*;

const VOLUMES_FROM_TEXT: &str = "volumes_from names 'ghost', which is not a service of this file; a container with that name is used";
const LINKS_TEXT: &str =
	"links names 'ghost', which is not a service of this file; the link is ignored";

fn outside(yaml: &str) -> Vec<String> {
	diagnostics_for(yaml)
		.into_iter()
		.filter(|m| m.contains("which is not a service of this file"))
		.collect()
}

#[test]
fn a_volumes_from_name_that_is_no_service_is_warned_with_the_sentence() {
	let msgs = outside("services:\n  web:\n    image: x\n    volumes_from: [ghost]\n");
	assert_eq!(msgs, vec![format!("service 'web': {VOLUMES_FROM_TEXT}")]);
}

#[test]
fn a_container_prefix_in_volumes_from_is_explicit_and_not_warned() {
	let msgs = outside(
		"services:\n  web:\n    image: x\n    volumes_from: [\"container:ghost\", \"container:ghost:ro\"]\n",
	);
	assert!(msgs.is_empty(), "got: {msgs:?}");
}

#[test]
fn a_links_name_that_is_no_service_is_warned_bare_and_aliased() {
	let msgs = outside("services:\n  web:\n    image: x\n    links: [ghost]\n");
	assert_eq!(msgs, vec![format!("service 'web': {LINKS_TEXT}")]);
	let msgs = outside("services:\n  web:\n    image: x\n    links: [\"ghost:g\"]\n");
	assert_eq!(msgs, vec![format!("service 'web': {LINKS_TEXT}")]);
}

#[test]
fn external_links_is_explicit_and_not_warned() {
	let msgs = outside("services:\n  web:\n    image: x\n    external_links: [legacy:db]\n");
	assert!(msgs.is_empty(), "got: {msgs:?}");
}

#[test]
fn a_service_off_its_profile_is_a_service_of_the_file() {
	let msgs = outside(
		"services:\n  db:\n    image: x\n    profiles: [debug]\n  web:\n    image: x\n    volumes_from: [db]\n    links: [db]\n",
	);
	assert!(msgs.is_empty(), "got: {msgs:?}");
}

#[test]
fn the_same_name_twice_in_one_list_is_warned_once() {
	let msgs = outside(
		"services:\n  web:\n    image: x\n    volumes_from: [ghost, ghost:ro]\n    links: [ghost, ghost:g]\n",
	);
	assert_eq!(
		msgs,
		vec![
			format!("service 'web': {VOLUMES_FROM_TEXT}"),
			format!("service 'web': {LINKS_TEXT}"),
		]
	);
}

#[test]
fn a_name_with_a_control_character_is_written_escaped() {
	let yaml = "services:\n  web:\n    image: x\n    volumes_from: [\"a\\u001bb\"]\n";
	let msgs = outside(yaml);
	assert_eq!(msgs.len(), 1, "got: {msgs:?}");
	let out = logged(&msgs);
	let body = out
		.strip_suffix('\n')
		.unwrap_or_else(|| panic!("no line feed at the end: {out:?}"));
	assert_eq!(out.matches('\n').count(), 1, "more than one line: {out:?}");
	assert!(
		!body.chars().any(char::is_control),
		"raw control character in {out:?}"
	);
	assert!(body.contains("'a\\u{1b}b'"), "{out:?}");
}

#[test]
fn the_outside_name_cases_table() {
	let vf = |owner: &str, target: &str| {
		format!("{owner}: volumes_from names '{target}', which is not a service of this file; a container with that name is used")
	};
	let cases: Vec<(&str, &str, Vec<String>)> = vec![
		(
			"two services each name the same outside container",
			"services:\n  web:\n    image: x\n    volumes_from: [ghost]\n  api:\n    image: x\n    volumes_from: [ghost]\n",
			vec![vf("service 'web'", "ghost"), vf("service 'api'", "ghost")],
		),
		(
			"a job named by another job is a declared container",
			"services:\n  web:\n    image: x\njobs:\n  migrate:\n    image: x\n    triggers:\n      manual: true\n  report:\n    image: x\n    triggers:\n      manual: true\n    volumes_from: [migrate]\n    links: [migrate]\n",
			vec![],
		),
		(
			"a service named with mode and link alias is a declared container",
			"services:\n  db:\n    image: x\n  web:\n    image: x\n    volumes_from: [\"db:ro\"]\n    links: [\"db:database\"]\n",
			vec![],
		),
		(
			"a job that names an outside container is warned under the job name",
			"services:\n  web:\n    image: x\njobs:\n  batch:\n    image: x\n    triggers:\n      manual: true\n    volumes_from: [ghost]\n",
			vec![vf("job 'batch'", "ghost")],
		),
		(
			"the service prefix is stripped and the bare name is warned",
			"services:\n  web:\n    image: x\n    volumes_from: [\"service:ghost\"]\n",
			vec![vf("service 'web'", "ghost")],
		),
	];
	for (label, yaml, expected) in cases {
		assert_eq!(outside(yaml), expected, "{label}");
	}
}
