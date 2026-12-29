use std::collections::HashSet;
use std::fs;
use std::path::Path;

use super::super::super::tests::report_in;
use super::super::telemetry_table::PRODUCTS;

const CHECK: &str = "telemetry_enabled";

const DIGEST: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000000";

/// The four images, each with its switch and the off value.
const IMAGES: [(&str, &str, &str); 4] = [
	(
		"grafana/grafana:11",
		"GF_ANALYTICS_REPORTING_ENABLED",
		"false",
	),
	("getmeili/meilisearch:v1", "MEILI_NO_ANALYTICS", "true"),
	("qdrant/qdrant:v1.12", "QDRANT__TELEMETRY_DISABLED", "true"),
	("n8nio/n8n:1", "N8N_DIAGNOSTICS_ENABLED", "false"),
];

/// A service of the given image with extra lines, each indented four spaces.
fn image_service(image: &str, body: &str) -> String {
	format!("services:\n  app:\n    image: {image}\n{body}")
}

fn reported(yaml: &str, dir: &Path) -> Vec<String> {
	report_in(yaml, dir)
		.into_iter()
		.filter(|f| f.check == CHECK)
		.map(|f| f.reason)
		.collect()
}

fn empty_project() -> tempfile::TempDir {
	tempfile::tempdir().unwrap()
}

/// A build context with an optional `package.json` listing one dependency and
/// an optional Containerfile.
fn build_project(dependency: Option<&str>, containerfile: Option<&str>) -> tempfile::TempDir {
	let dir = tempfile::tempdir().unwrap();
	if let Some(dependency) = dependency {
		fs::write(
			dir.path().join("package.json"),
			format!(r#"{{"name":"shop","dependencies":{{"{dependency}":"1.0.0"}}}}"#),
		)
		.unwrap();
	}
	if let Some(containerfile) = containerfile {
		fs::write(dir.path().join("Containerfile"), containerfile).unwrap();
	}
	dir
}

/// The four build products: the package or base image, and the switch.
const BUILDS: [(Option<&str>, &str, &str, &str); 4] = [
	(
		Some("next"),
		"FROM node:20-alpine\nRUN npm ci\n",
		"NEXT_TELEMETRY_DISABLED",
		"1",
	),
	(
		Some("astro"),
		"FROM node:20-alpine\nRUN npm ci\n",
		"ASTRO_TELEMETRY_DISABLED",
		"1",
	),
	(
		Some("gatsby"),
		"FROM node:20-alpine\nRUN npm ci\n",
		"GATSBY_TELEMETRY_DISABLED",
		"1",
	),
	(
		None,
		"FROM mcr.microsoft.com/dotnet/sdk:8.0 AS build\nRUN dotnet publish\n",
		"DOTNET_CLI_TELEMETRY_OPTOUT",
		"1",
	),
];

#[test]
fn each_image_product_is_reported() {
	for (image, _, _) in IMAGES {
		let dir = empty_project();
		let found = reported(&image_service(image, ""), dir.path());
		assert_eq!(found.len(), 1, "{image}: {found:?}");
		assert!(
			found[0].contains("reports usage to its maker"),
			"{}",
			found[0]
		);
	}
}

#[test]
fn turning_the_switch_off_silences_each_image_product() {
	for (image, variable, off) in IMAGES {
		let dir = empty_project();
		let body = format!("    environment:\n      {variable}: \"{off}\"\n");
		let found = reported(&image_service(image, &body), dir.path());
		assert!(found.is_empty(), "{image} with {variable}: {found:?}");
	}
}

#[test]
fn an_egress_list_silences_the_products_with_no_reporting_host() {
	let body = "    x-podup-egress:\n      - host: example.com\n        ports: [443]\n";
	for (image, _, _) in &IMAGES[1..] {
		let dir = empty_project();
		let found = reported(&image_service(image, body), dir.path());
		assert!(found.is_empty(), "{image}: {found:?}");
	}
}

#[test]
fn grafana_is_silent_with_a_list_that_misses_its_host_and_reported_with_one_that_allows_it() {
	let dir = empty_project();
	let missing = "    x-podup-egress:\n      - host: example.com\n        ports: [443]\n";
	assert!(reported(&image_service("grafana/grafana:11", missing), dir.path()).is_empty());

	let allowed = "    x-podup-egress:\n      - tcp: stats.grafana.org:443\n";
	let found = reported(&image_service("grafana/grafana:11", allowed), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].contains("stats.grafana.org"), "{}", found[0]);
}

#[test]
fn an_env_file_silences_each_image_product() {
	for (image, _, _) in IMAGES {
		let dir = empty_project();
		fs::write(dir.path().join("app.env"), "OTHER=1\n").unwrap();
		let found = reported(
			&image_service(image, "    env_file: ./app.env\n"),
			dir.path(),
		);
		assert!(found.is_empty(), "{image}: {found:?}");
	}
}

#[test]
fn the_repository_matches_with_a_registry_a_tag_or_a_digest_but_not_a_lookalike() {
	let dir = empty_project();
	let matching = format!("docker.io/grafana/grafana:11@{DIGEST}");
	assert_eq!(reported(&image_service(&matching, ""), dir.path()).len(), 1);
	for lookalike in ["example/grafana-like:1", "example/notgrafana/grafana-x:1"] {
		assert!(
			reported(&image_service(lookalike, ""), dir.path()).is_empty(),
			"{lookalike} must not match"
		);
	}
}

#[test]
fn a_switch_set_to_the_wrong_value_is_still_reported() {
	let cases = [
		(
			"grafana/grafana:11",
			"GF_ANALYTICS_REPORTING_ENABLED",
			"true",
		),
		("getmeili/meilisearch:v1", "MEILI_NO_ANALYTICS", "false"),
		("n8nio/n8n:1", "N8N_DIAGNOSTICS_ENABLED", "true"),
	];
	for (image, variable, value) in cases {
		let dir = empty_project();
		let body = format!("    environment:\n      {variable}: \"{value}\"\n");
		let found = reported(&image_service(image, &body), dir.path());
		assert_eq!(found.len(), 1, "{image} with {variable}={value}: {found:?}");
	}
}

#[test]
fn each_build_product_is_reported() {
	for (dependency, containerfile, _, _) in BUILDS {
		let dir = build_project(dependency, Some(containerfile));
		let found = reported("services:\n  app:\n    build: .\n", dir.path());
		assert_eq!(found.len(), 1, "{dependency:?}: {found:?}");
	}
}

#[test]
fn an_env_line_in_the_containerfile_silences_each_build_product() {
	for (dependency, containerfile, variable, off) in BUILDS {
		let dir = build_project(
			dependency,
			Some(&format!("{containerfile}ENV {variable}={off}\n")),
		);
		let found = reported("services:\n  app:\n    build: .\n", dir.path());
		assert!(found.is_empty(), "{dependency:?}: {found:?}");
	}
}

#[test]
fn a_build_without_a_containerfile_is_silent() {
	for (dependency, _, _, _) in BUILDS {
		let dir = build_project(dependency, None);
		let found = reported("services:\n  app:\n    build: .\n", dir.path());
		assert!(found.is_empty(), "{dependency:?}: {found:?}");
	}
}

#[test]
fn an_inline_containerfile_is_judged_as_its_text() {
	let dir = empty_project();
	let bare = "services:\n  app:\n    build:\n      dockerfile_inline: |\n        FROM mcr.microsoft.com/dotnet/sdk:9.0\n";
	let found = reported(bare, dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(
		found[0].ends_with("(see https://learn.microsoft.com/en-us/dotnet/core/tools/telemetry)"),
		"{}",
		found[0]
	);
	let silenced = "services:\n  app:\n    build:\n      dockerfile_inline: |\n        FROM mcr.microsoft.com/dotnet/sdk:9.0\n        ENV DOTNET_CLI_TELEMETRY_OPTOUT=1\n";
	assert!(reported(silenced, dir.path()).is_empty());
}

#[test]
fn a_service_that_is_none_of_the_products_is_not_reported() {
	let dir = build_project(Some("react"), Some("FROM node:20-alpine\nRUN npm ci\n"));
	assert!(reported("services:\n  app:\n    build: .\n", dir.path()).is_empty());
	assert!(reported(&image_service("nginx:1", ""), dir.path()).is_empty());
}

const NEXT_BUILD: &str = "services:\n  app:\n    build: .\n";

#[test]
fn an_env_line_with_a_value_other_than_the_off_value_is_reported() {
	let dir = build_project(
		Some("next"),
		Some("FROM node:20-alpine\nENV NEXT_TELEMETRY_DISABLED=0\nRUN npm ci\n"),
	);
	let found = reported(NEXT_BUILD, dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn a_longer_name_that_contains_the_switch_does_not_silence_the_build() {
	for line in [
		"ENV X_NEXT_TELEMETRY_DISABLED=1",
		"ENV NEXT_TELEMETRY_DISABLED_OLD=1",
	] {
		let containerfile = format!("FROM node:20-alpine\n{line}\nRUN npm ci\n");
		let dir = build_project(Some("next"), Some(&containerfile));
		let found = reported(NEXT_BUILD, dir.path());
		assert_eq!(found.len(), 1, "{line}: {found:?}");
	}
}

#[test]
fn an_arg_without_a_value_silences_the_build_only_when_build_args_turn_it_off() {
	let dir = build_project(
		Some("next"),
		Some("FROM node:20-alpine\nARG NEXT_TELEMETRY_DISABLED\nRUN npm ci\n"),
	);
	let with_arg = "services:\n  app:\n    build:\n      context: .\n      args:\n        NEXT_TELEMETRY_DISABLED: \"1\"\n";
	assert!(reported(with_arg, dir.path()).is_empty());
	assert_eq!(reported(NEXT_BUILD, dir.path()).len(), 1);
}

#[test]
fn a_run_line_with_the_off_assignment_before_a_command_silences_the_build() {
	let dir = build_project(
		Some("next"),
		Some("FROM node:20-alpine\nRUN NEXT_TELEMETRY_DISABLED=1 npx next build\n"),
	);
	assert!(reported(NEXT_BUILD, dir.path()).is_empty());
}

#[test]
fn an_env_file_does_not_silence_grafana_when_environment_sets_the_switch_on() {
	let dir = empty_project();
	fs::write(
		dir.path().join("app.env"),
		"GF_ANALYTICS_REPORTING_ENABLED=false\n",
	)
	.unwrap();
	let body = "    environment:\n      GF_ANALYTICS_REPORTING_ENABLED: \"true\"\n    env_file: ./app.env\n";
	let found = reported(&image_service("grafana/grafana:11", body), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
}

#[test]
fn grafana_with_no_network_gives_no_finding() {
	let dir = empty_project();
	let body = "    network_mode: none\n";
	assert!(reported(&image_service("grafana/grafana:11", body), dir.path()).is_empty());
}

#[test]
fn the_off_values_of_grafana_and_qdrant_are_read_as_the_check_reads_them() {
	let dir = empty_project();
	let grafana = "    environment:\n      GF_ANALYTICS_REPORTING_ENABLED: \"FALSE\"\n";
	assert!(reported(&image_service("grafana/grafana:11", grafana), dir.path()).is_empty());
	let qdrant = "    environment:\n      QDRANT__TELEMETRY_DISABLED: \"1\"\n";
	assert!(reported(&image_service("qdrant/qdrant:v1.12", qdrant), dir.path()).is_empty());
}

#[test]
fn a_next_build_with_only_a_dockerfile_is_silent_only_while_the_switch_is_set() {
	let dir = build_project(Some("next"), None);
	let dockerfile = dir.path().join("Dockerfile");
	fs::write(
		&dockerfile,
		"FROM node:20-alpine\nENV NEXT_TELEMETRY_DISABLED=1\nRUN npm ci\n",
	)
	.unwrap();
	assert!(reported(NEXT_BUILD, dir.path()).is_empty());
	fs::write(&dockerfile, "FROM node:20-alpine\nRUN npm ci\n").unwrap();
	assert_eq!(reported(NEXT_BUILD, dir.path()).len(), 1);
}

#[test]
fn an_env_line_in_the_space_form_silences_the_next_build() {
	let dir = build_project(
		Some("next"),
		Some("FROM node:20-alpine\nENV NEXT_TELEMETRY_DISABLED 1\nRUN npm ci\n"),
	);
	assert!(reported(NEXT_BUILD, dir.path()).is_empty());
}

#[test]
fn a_dotnet_base_behind_a_platform_flag_is_reported() {
	let dir = build_project(
		None,
		Some("FROM --platform=$BUILDPLATFORM mcr.microsoft.com/dotnet/sdk:8.0 AS build\nRUN dotnet publish\n"),
	);
	let found = reported(NEXT_BUILD, dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].contains("builds with .NET"), "{}", found[0]);
}

#[test]
fn a_quoted_env_value_of_the_off_value_silences_the_next_build() {
	let dir = build_project(
		Some("next"),
		Some("FROM node:20-alpine\nENV NEXT_TELEMETRY_DISABLED=\"1\"\nRUN npm ci\n"),
	);
	assert!(reported(NEXT_BUILD, dir.path()).is_empty());
}

#[test]
fn grafana_with_a_host_entry_in_egress_is_reported_naming_the_host() {
	let dir = empty_project();
	let body = "    x-podup-egress: [{host: stats.grafana.org}]\n";
	let found = reported(&image_service("grafana/grafana:11", body), dir.path());
	assert_eq!(found.len(), 1, "{found:?}");
	assert!(found[0].contains("stats.grafana.org"), "{}", found[0]);
}

/// A Grafana service on the internal network `data`, with the given egress lines.
fn grafana_on_internal(egress: &str) -> String {
	format!(
		"services:\n  app:\n    image: grafana/grafana:11\n    networks: [data]\n{egress}networks:\n  data:\n    internal: true\n"
	)
}

#[test]
fn a_host_rule_that_covers_the_report_host_is_reported() {
	for rule in [
		"'*.grafana.org'",
		"'*.org'",
		"'STATS.grafana.org.'",
		"stats.grafana.org",
	] {
		let dir = empty_project();
		let body = format!("    x-podup-egress: [{{host: {rule}}}]\n");
		let found = reported(&grafana_on_internal(&body), dir.path());
		assert_eq!(found.len(), 1, "{rule}: {found:?}");
	}
}

#[test]
fn a_host_rule_that_does_not_cover_the_report_host_is_silent() {
	for rule in ["example.org", "'*.example.org'", "grafana.org"] {
		let dir = empty_project();
		let body = format!("    x-podup-egress: [{{host: {rule}}}]\n");
		let found = reported(&grafana_on_internal(&body), dir.path());
		assert!(found.is_empty(), "{rule}: {found:?}");
	}
}

#[test]
fn a_rule_for_another_port_does_not_allow_the_report_destination() {
	let cases = [
		(
			"    x-podup-egress: [{host: stats.grafana.org, ports: [80]}]\n",
			false,
		),
		(
			"    x-podup-egress: [{host: stats.grafana.org, ports: [80, 443]}]\n",
			true,
		),
		("    x-podup-egress: [{tcp: stats.grafana.org:443}]\n", true),
		("    x-podup-egress: [{tcp: stats.grafana.org:25}]\n", false),
	];
	for (body, reported_expected) in cases {
		let dir = empty_project();
		let found = reported(&grafana_on_internal(body), dir.path());
		assert_eq!(!found.is_empty(), reported_expected, "{body}: {found:?}");
	}
}

/// How a product's service is shaped for the check.
#[derive(Clone, Copy)]
enum Probe {
	/// An image whose repository is one of these, given the tag 11.
	Image(&'static [&'static str]),
	/// A build folder whose `package.json` lists this package under `dependencies`.
	Dependency(&'static str),
	/// A build whose Containerfile starts from this image.
	BaseImage(&'static str),
}

/// The eight products as their vendor pages state them, typed out here on purpose:
/// a typo in `telemetry_table` makes the test below fail.
const EIGHT: [(Probe, &str, &str, &str); 8] = [
	(
		Probe::Image(&[
			"grafana/grafana",
			"grafana/grafana-oss",
			"grafana/grafana-enterprise",
		]),
		"GF_ANALYTICS_REPORTING_ENABLED",
		"false",
		"https://grafana.com/docs/grafana/latest/setup-grafana/configure-grafana/",
	),
	(
		Probe::Image(&["getmeili/meilisearch"]),
		"MEILI_NO_ANALYTICS",
		"true",
		"https://www.meilisearch.com/docs/learn/resources/telemetry",
	),
	(
		Probe::Image(&["qdrant/qdrant"]),
		"QDRANT__TELEMETRY_DISABLED",
		"true",
		"https://qdrant.tech/documentation/guides/telemetry/",
	),
	(
		Probe::Image(&["n8nio/n8n"]),
		"N8N_DIAGNOSTICS_ENABLED",
		"false",
		"https://docs.n8n.io/hosting/securing/telemetry-opt-out/",
	),
	(
		Probe::Dependency("next"),
		"NEXT_TELEMETRY_DISABLED",
		"1",
		"https://nextjs.org/telemetry",
	),
	(
		Probe::Dependency("astro"),
		"ASTRO_TELEMETRY_DISABLED",
		"1",
		"https://astro.build/telemetry/",
	),
	(
		Probe::Dependency("gatsby"),
		"GATSBY_TELEMETRY_DISABLED",
		"1",
		"https://www.gatsbyjs.com/docs/telemetry/",
	),
	(
		Probe::BaseImage("mcr.microsoft.com/dotnet/sdk:8.0"),
		"DOTNET_CLI_TELEMETRY_OPTOUT",
		"1",
		"https://learn.microsoft.com/en-us/dotnet/core/tools/telemetry",
	),
];

/// The projects that give the check one service of each shape of `probe`.
fn probe_projects(probe: Probe) -> Vec<(tempfile::TempDir, String)> {
	let build = "services:\n  app:\n    build: .\n";
	match probe {
		Probe::Image(repos) => repos
			.iter()
			.map(|repo| (empty_project(), image_service(&format!("{repo}:11"), "")))
			.collect(),
		Probe::Dependency(dependency) => vec![(
			build_project(Some(dependency), Some("FROM node:20-alpine\nRUN npm ci\n")),
			build.to_string(),
		)],
		Probe::BaseImage(base) => vec![(
			build_project(None, Some(&format!("FROM {base}\nRUN dotnet publish\n"))),
			build.to_string(),
		)],
	}
}

#[test]
fn each_product_of_the_table_is_reported_with_its_switch_and_source() {
	for (probe, variable, off, source) in EIGHT {
		for (dir, yaml) in probe_projects(probe) {
			let found = reported(&yaml, dir.path());
			assert_eq!(found.len(), 1, "{yaml}: {found:?}");
			let switch = format!("{variable}={off}");
			assert!(found[0].contains(&switch), "{yaml}: {}", found[0]);
			assert!(found[0].contains(source), "{yaml}: {}", found[0]);
		}
	}
}

#[test]
fn the_switches_are_pairwise_distinct() {
	let mut seen = HashSet::new();
	for product in PRODUCTS {
		assert!(
			seen.insert(product.variable),
			"{} is the switch of two products",
			product.variable
		);
	}
}

#[test]
fn next_with_the_switch_set_to_true_is_silent_and_set_to_zero_still_reports() {
	let silent = build_project(
		Some("next"),
		Some("FROM node:20-alpine\nENV NEXT_TELEMETRY_DISABLED=true\nRUN npm ci\n"),
	);
	assert!(reported(NEXT_BUILD, silent.path()).is_empty());
	let zero = build_project(
		Some("next"),
		Some("FROM node:20-alpine\nENV NEXT_TELEMETRY_DISABLED=0\nRUN npm ci\n"),
	);
	assert_eq!(reported(NEXT_BUILD, zero.path()).len(), 1);
}
