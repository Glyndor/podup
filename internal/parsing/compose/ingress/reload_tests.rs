//! Reloads of a file that holds a generated ingress filter: the file
//! `podup config` prints is read again and gives the same filter, a change
//! inside it is refused, and what the author wrote is kept.

use super::add_ingress;
use crate::compose::types::{ComposeFile, NetworkConfig, PortMapping, REDACTED_PLACEHOLDER};
use crate::parse_str;

/// A project with one service that declares the filter.
pub(super) const ONE_SERVICE: &str = "services:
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

/// A project directory holding the policy `ONE_SERVICE` names.
pub(super) fn project() -> tempfile::TempDir {
	let dir = tempfile::tempdir().expect("a temporary directory");
	std::fs::write(
		dir.path().join("ingress.policy"),
		"podup-ingress 1\npublic-host www.example.com\n",
	)
	.expect("the policy is written");
	dir
}

/// Parse `yaml`, build the default network as the CLI does, and generate the
/// filter from the policy in `dir`.
pub(super) fn load(yaml: &str, dir: &tempfile::TempDir) -> ComposeFile {
	let mut file = parse_str(yaml).expect("the project parses");
	crate::compose::normalize_default_network(&mut file);
	add_ingress(&mut file, dir.path()).expect("the filter is generated");
	file
}

/// The file as `podup config` reads it back: each network carries the name the
/// engine gives it, `project_<key>`. The policy of a filter is printed in clear,
/// so the config is left as it is.
pub(super) fn as_config_output(file: &mut ComposeFile) {
	for (key, net) in file.networks.iter_mut() {
		net.get_or_insert_with(Default::default).name = Some(format!("project_{key}"));
	}
}

/// The text a model is compared by.
pub(super) fn text<T: serde::Serialize>(value: &T) -> String {
	serde_yaml::to_string(value).expect("the value renders")
}

/// The refusal a reload of `file` in `dir` gets.
pub(super) fn refusal(file: &mut ComposeFile, dir: &tempfile::TempDir) -> String {
	add_ingress(file, dir.path())
		.expect_err("the reload must be refused")
		.to_string()
}

#[test]
fn a_config_output_read_again_is_accepted_as_the_generated_file() {
	let dir = project();
	let generated = load(ONE_SERVICE, &dir);
	let mut read = load(ONE_SERVICE, &dir);
	as_config_output(&mut read);
	add_ingress(&mut read, dir.path()).expect("the config output is accepted");
	assert_eq!(
		text(&read.services["app-ingress"]),
		text(&generated.services["app-ingress"])
	);
	assert_eq!(
		read.configs["ingress-app"].content,
		generated.configs["ingress-app"].content
	);
}

#[test]
fn a_config_output_with_its_policy_redacted_is_accepted_as_the_generated_file() {
	let dir = project();
	let generated = load(ONE_SERVICE, &dir);
	let mut read = load(ONE_SERVICE, &dir);
	as_config_output(&mut read);
	read.configs["ingress-app"].content = Some(REDACTED_PLACEHOLDER.to_string());
	add_ingress(&mut read, dir.path()).expect("the redacted config output is accepted");
	assert_eq!(
		read.configs["ingress-app"].content,
		generated.configs["ingress-app"].content
	);
}

#[test]
fn an_internal_network_without_internal_is_refused_by_name() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	file.networks["ingress-in-app"].as_mut().unwrap().internal = None;
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'ingress-in-app' in the file differs"),
		"{error}"
	);
}

#[test]
fn a_filter_with_another_image_is_refused_by_name() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	file.services["app-ingress"].image = Some("other:1".to_string());
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'app-ingress' in the file differs"),
		"{error}"
	);
}

#[test]
fn a_filter_with_one_more_port_is_refused_by_name() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	file.services["app-ingress"]
		.ports
		.push(PortMapping::Short("0.0.0.0:9090:9090".to_string()));
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'app-ingress' in the file differs"),
		"{error}"
	);
}

#[test]
fn a_filter_with_another_mem_limit_is_refused_by_name() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	file.services["app-ingress"].mem_limit = Some("256m".to_string());
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'app-ingress' in the file differs"),
		"{error}"
	);
}

#[test]
fn a_config_with_one_rule_removed_is_refused_by_name() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	let content = file.configs["ingress-app"].content.clone().unwrap();
	let edited = content.replacen("deny base.dot-segment form=dot-segment\n", "", 1);
	assert_ne!(edited, content, "the rule is in the text");
	file.configs["ingress-app"].content = Some(edited);
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'ingress-app' in the file differs"),
		"{error}"
	);
}

#[test]
fn a_policy_changed_on_disk_between_the_loads_is_refused_by_the_config_name() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	std::fs::write(
		dir.path().join("ingress.policy"),
		"podup-ingress 1\npublic-host other.example.com\n",
	)
	.expect("the policy is written");
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'ingress-app' in the file differs"),
		"{error}"
	);
}

#[test]
fn the_filter_of_an_owner_that_lost_its_declaration_is_refused_and_the_model_is_unchanged() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	file.services["app"].ingress = None;
	let before = text(&file);
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'app-ingress' is a generated ingress filter of 'app', which no longer declares x-podup-ingress"),
		"{error}"
	);
	assert_eq!(text(&file), before);
}

#[test]
fn a_second_service_on_the_published_address_is_refused_naming_both_services() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	let web = parse_str("services:\n  web:\n    image: y\n    ports: [\"127.0.0.1:8080:80\"]\n")
		.expect("the service parses");
	file.services
		.insert("web".to_string(), web.services["web"].clone());
	let error = super::validate::validate(&file)
		.expect_err("the second publisher must be refused")
		.to_string();
	assert!(error.contains("service 'web' ports"), "{error}");
	assert!(error.contains("service 'app'"), "{error}");
	assert!(!error.contains("'app-ingress'"), "{error}");
}

#[test]
fn an_author_network_map_with_aliases_and_a_dependency_map_survive_a_reload() {
	let yaml = "services:
  app:
    image: x
    networks:
      inside:
        aliases: [api]
    depends_on:
      db:
        condition: service_started
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
  db:
    image: x
networks:
  inside:
    internal: true
";
	let dir = project();
	let first = load(yaml, &dir);
	let mut second = load(yaml, &dir);
	as_config_output(&mut second);
	add_ingress(&mut second, dir.path()).expect("the reload is accepted");
	assert!(text(&second.services["app"].networks).contains("api"));
	assert!(text(&second.services["app"].depends_on).contains("db"));
	assert_eq!(
		text(&second.services["app"].networks),
		text(&first.services["app"].networks)
	);
	assert_eq!(
		text(&second.services["app"].depends_on),
		text(&first.services["app"].depends_on)
	);
}

/// The file `yaml` declares, parsed, for the parts a test adds to a reload.
fn parsed(yaml: &str) -> ComposeFile {
	parse_str(yaml).expect("the part parses")
}

#[test]
fn another_service_on_the_inbound_network_is_refused_by_name_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	let web = parsed("services:\n  web:\n    image: y\n    networks: [ingress-in-app]\n");
	file.services
		.insert("web".to_string(), web.services["web"].clone());
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'web' is attached to 'ingress-in-app'"),
		"{error}"
	);
	assert!(
		error.contains("only the filter and the service may join it"),
		"{error}"
	);
}

#[test]
fn another_service_on_the_published_network_is_refused_by_name_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	let web = parsed("services:\n  web:\n    image: y\n    networks: [ingress-pub-app]\n");
	file.services
		.insert("web".to_string(), web.services["web"].clone());
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'web' is attached to 'ingress-pub-app'"),
		"{error}"
	);
	assert!(error.contains("only the filter may join it"), "{error}");
}

#[test]
fn the_service_itself_on_the_published_network_is_refused_by_name_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	crate::compose::sidecar::attach_network(&mut file.services["app"].networks, "ingress-pub-app");
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'app' is attached to 'ingress-pub-app'"),
		"{error}"
	);
}

#[test]
fn a_job_on_the_inbound_network_is_refused_by_name_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	let job = parsed(
		"services:\n  web:\n    image: y\njobs:\n  backup:\n    image: y\n    triggers: {manual: true}\n    networks: [ingress-in-app]\n",
	);
	file.jobs
		.insert("backup".to_string(), job.jobs["backup"].clone());
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'backup' is attached to 'ingress-in-app'"),
		"{error}"
	);
}

#[test]
fn an_init_step_of_a_job_on_the_inbound_network_is_refused_by_name_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	let job = parsed(
		"services:\n  web:\n    image: y\njobs:\n  backup:\n    image: y\n    triggers: {manual: true}\n    pre_start:\n      - image: z\n        networks: [ingress-in-app]\n",
	);
	file.jobs
		.insert("backup".to_string(), job.jobs["backup"].clone());
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'backup/pre_start' is attached to 'ingress-in-app'"),
		"{error}"
	);
}

#[test]
fn a_published_network_that_turns_internal_is_refused_by_name_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	file.networks["ingress-pub-app"]
		.as_mut()
		.expect("the published network")
		.internal = Some(true);
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'ingress-pub-app' in the file differs"),
		"{error}"
	);
}

#[test]
fn an_init_step_of_another_service_on_the_inbound_network_is_refused_by_name_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	let web = parsed(
		"services:\n  web:\n    image: y\n    pre_start:\n      - image: z\n        networks: [ingress-in-app]\n",
	);
	file.services
		.insert("web".to_string(), web.services["web"].clone());
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'web/pre_start' is attached to 'ingress-in-app'"),
		"{error}"
	);
}

#[test]
fn a_long_form_network_with_an_alias_on_the_inbound_network_is_refused_by_name_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	let web = parsed(
		"services:\n  web:\n    image: y\n    networks:\n      ingress-in-app:\n        aliases: [api]\n",
	);
	file.services
		.insert("web".to_string(), web.services["web"].clone());
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'web' is attached to 'ingress-in-app'"),
		"{error}"
	);
}

#[test]
fn a_job_carrying_the_filter_mark_is_refused_by_name_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	let job = parsed(
		"services:\n  web:\n    image: y\njobs:\n  backup:\n    image: y\n    triggers: {manual: true}\n    x-podup-ingress-proxy: app\n",
	);
	file.jobs
		.insert("backup".to_string(), job.jobs["backup"].clone());
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("service 'backup' carries x-podup-ingress-proxy for 'app'"),
		"{error}"
	);
}

#[test]
fn an_init_step_carrying_the_filter_mark_is_refused_by_name_on_reload() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	let web = parsed(
		"services:\n  web:\n    image: y\n    pre_start:\n      - image: z\n        x-podup-ingress-proxy: app\n",
	);
	file.services
		.insert("web".to_string(), web.services["web"].clone());
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("service 'web/pre_start' carries x-podup-ingress-proxy for 'app'"),
		"{error}"
	);
}

/// Give the network `key` of `file` the `name:` given, as a hand edit would.
fn rename(file: &mut ComposeFile, key: &str, name: &str) {
	file.networks[key].get_or_insert_with(Default::default).name = Some(name.to_string());
}

/// Declare the network `key` of `file` with the `name:` given, or with none.
fn declare(file: &mut ComposeFile, key: &str, name: Option<&str>) {
	file.networks.insert(
		key.to_string(),
		Some(NetworkConfig {
			name: name.map(str::to_string),
			..Default::default()
		}),
	);
}

/// A second service with a filter, next to `app`, on its own published address.
const TWO_SERVICES: &str = "services:
  app:
    image: x
    networks: [inside]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3000
      publish: \"127.0.0.1:8080\"
  web:
    image: x
    networks: [inside]
    x-podup-ingress:
      policy: ./ingress.policy
      port: 3001
      publish: \"127.0.0.1:8081\"
networks:
  inside:
    internal: true
";

#[test]
fn a_filter_network_renamed_shared_alone_is_refused_and_the_file_is_kept() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	rename(&mut file, "ingress-in-app", "shared");
	let before = text(&file);
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'ingress-in-app' of 'app' is 'shared'"),
		"{error}"
	);
	assert_eq!(text(&file), before);
}

#[test]
fn a_filter_network_renamed_shared_is_refused_beside_another_network_shared() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	rename(&mut file, "ingress-in-app", "shared");
	declare(&mut file, "shared", Some("shared"));
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'ingress-in-app' of 'app' is 'shared'"),
		"{error}"
	);
}

#[test]
fn a_filter_network_with_the_name_podup_prints_is_accepted_beside_a_network_shared() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	declare(&mut file, "shared", Some("shared"));
	add_ingress(&mut file, dir.path()).expect("the printed name is accepted");
}

#[test]
fn a_filter_network_without_a_name_is_accepted_beside_a_network_named_shared() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	declare(&mut file, "shared", Some("shared"));
	add_ingress(&mut file, dir.path()).expect("the unnamed filter network is accepted");
}

#[test]
fn a_filter_network_named_with_nothing_before_the_underscore_is_refused() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	as_config_output(&mut file);
	rename(&mut file, "ingress-in-app", "_ingress-in-app");
	let error = refusal(&mut file, &dir);
	assert!(
		error.contains("'ingress-in-app' of 'app' is '_ingress-in-app'"),
		"{error}"
	);
}

#[test]
fn another_network_whose_key_ends_in_a_filter_key_is_refused() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	declare(&mut file, "x_ingress-in-app", None);
	let error = refusal(&mut file, &dir);
	assert!(error.contains("'x_ingress-in-app' is"), "{error}");
}

#[test]
fn another_network_with_its_own_name_is_accepted_beside_the_filter() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	declare(&mut file, "x_ingress-in-app", Some("other"));
	add_ingress(&mut file, dir.path()).expect("the other network is accepted");
}

#[test]
fn an_external_network_called_shared_is_accepted_beside_the_filter() {
	let dir = project();
	let mut file = load(ONE_SERVICE, &dir);
	file.networks.insert(
		"shared".to_string(),
		Some(NetworkConfig {
			external: Some(true),
			..Default::default()
		}),
	);
	add_ingress(&mut file, dir.path()).expect("the external network is accepted");
}

#[test]
fn two_filters_whose_networks_are_given_one_name_are_refused_and_printed_names_accepted() {
	let dir = project();
	let mut file = load(TWO_SERVICES, &dir);
	as_config_output(&mut file);
	add_ingress(&mut file, dir.path()).expect("the printed names are accepted");
	rename(&mut file, "ingress-in-app", "shared");
	rename(&mut file, "ingress-in-web", "shared");
	let error = refusal(&mut file, &dir);
	assert!(error.contains("is 'shared'"), "{error}");
}
