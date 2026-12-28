//! One refusal for every reader of a key that names it: the path, the place and
//! a fixed reason, never the value.

use crate::compose::parse_str;

/// The values no message may repeat.
const MARKERS: [&str; 2] = ["s3cr3t-marker", "918273"];

/// Each document and the message that refuses it.
const REFUSALS: &[(&str, &str)] = &[
	// A key written twice.
	(
		"services:\n  web:\n    image: nginx\n    image: s3cr3t-marker\n",
		"services.web at line 3, column 5: the key is written twice",
	),
	// A list as the value of a variable.
	(
		"services:\n  web:\n    image: nginx\n    environment: {DB_PASSWORD: [s3cr3t-marker, b]}\n",
		"services.web.environment.DB_PASSWORD at line 4, column 19: expected a mapping of names to text, numbers or booleans",
	),
	// A restart policy that does not exist.
	(
		"services:\n  web:\n    image: nginx\n    restart: s3cr3t-marker\n",
		"services.web.restart at line 4, column 5: expected one of no, always, on-failure, unless-stopped",
	),
	// A mapping where a command is expected.
	(
		"services:\n  web:\n    image: nginx\n    command: {token: s3cr3t-marker}\n",
		"services.web.command at line 4, column 5: expected text or a list of text",
	),
	// A number where the dependencies are expected.
	(
		"services:\n  web:\n    image: nginx\n    depends_on: 918273\n",
		"services.web.depends_on at line 4, column 5: expected a list of service names, or a mapping of service names to conditions",
	),
	// A mount type that does not exist.
	(
		"services:\n  web:\n    image: nginx\n    volumes: [{type: s3cr3t-marker}]\n",
		"services.web.volumes[0].type at line 4, column 16: not one of the accepted values",
	),
	// `environment:` in neither shape.
	(
		"services:\n  web:\n    image: nginx\n    environment: s3cr3t-marker\n",
		"services.web.environment at line 4, column 5: expected a list or a mapping of names to text, numbers or booleans",
	),
	// A restart count that is not a number.
	(
		"services:\n  web:\n    image: nginx\n    restart: \"on-failure:s3cr3t-marker\"\n",
		"services.web.restart at line 4, column 5: expected one of no, always, on-failure, unless-stopped",
	),
	// A watch action.
	(
		"services:\n  web:\n    image: nginx\n    develop: {watch: [{path: a, action: s3cr3t-marker}]}\n",
		"services.web.develop.watch[0].action at line 4, column 33: expected one of sync, rebuild, restart, sync+restart, sync+exec",
	),
	// `extra_hosts:`.
	(
		"services:\n  web:\n    image: nginx\n    extra_hosts: s3cr3t-marker\n",
		"services.web.extra_hosts at line 4, column 5: expected a list of host:address, or a mapping of host names to addresses",
	),
	// `mem_limit:`.
	(
		"services:\n  web:\n    image: nginx\n    mem_limit: [s3cr3t-marker]\n",
		"services.web.mem_limit at line 4, column 5: expected text or a number",
	),
	// A list of text.
	(
		"services:\n  web:\n    image: nginx\n    tmpfs: {a: s3cr3t-marker}\n",
		"services.web.tmpfs at line 4, column 5: expected text or a list of text",
	),
	// `labels:`.
	(
		"services:\n  web:\n    image: nginx\n    labels: s3cr3t-marker\n",
		"services.web.labels at line 4, column 5: expected a list of name=value, or a mapping of names to text",
	),
	// A label that is a list.
	(
		"services:\n  web:\n    image: nginx\n    labels: {a: [s3cr3t-marker]}\n",
		"services.web.labels.a at line 4, column 14: expected text",
	),
	// `sysctls:`.
	(
		"services:\n  web:\n    image: nginx\n    sysctls: s3cr3t-marker\n",
		"services.web.sysctls at line 4, column 5: expected a list of name=value, or a mapping of names to values",
	),
	// `build.ssh:`.
	(
		"services:\n  web:\n    image: nginx\n    build: {ssh: s3cr3t-marker}\n",
		"services.web.build.ssh at line 4, column 13: expected a list of keys, or a mapping of names to paths",
	),
	// A build argument.
	(
		"services:\n  web:\n    image: nginx\n    build: {args: {TOKEN: [s3cr3t-marker]}}\n",
		"services.web.build.args.TOKEN at line 4, column 20: expected a mapping of names to text, numbers or booleans",
	),
	// `build:` itself.
	(
		"services:\n  web:\n    image: nginx\n    build: 918273\n",
		"services.web.build at line 4, column 5: expected a path, or a mapping of build keys",
	),
	// `networks:` of a service.
	(
		"services:\n  web:\n    image: nginx\n    networks: s3cr3t-marker\n",
		"services.web.networks at line 4, column 5: expected a list of network names, or a mapping of network names to settings",
	),
	// A command line with an open quote.
	(
		"services:\n  web:\n    image: nginx\n    command: \"s3cr3t-marker 'open\"\n",
		"services.web.command at line 4, column 5: invalid command line string: unterminated single quote",
	),
	// A mount that is a number.
	(
		"services:\n  web:\n    image: nginx\n    volumes: [918273]\n",
		"services.web.volumes[0] at line 4, column 15: expected text, or a mapping that describes a mount",
	),
	// A config reference.
	(
		"services:\n  web:\n    image: nginx\n    configs: [918273]\n",
		"services.web.configs[0] at line 4, column 15: expected a name, or a mapping that names the source",
	),
	// A secret reference.
	(
		"services:\n  web:\n    image: nginx\n    secrets: [918273]\n",
		"services.web.secrets[0] at line 4, column 15: expected a name, or a mapping that names the source",
	),
	// A build secret.
	(
		"services:\n  web:\n    image: nginx\n    build: {secrets: [918273]}\n",
		"services.web.build.secrets[0] at line 4, column 23: expected a name, or a mapping that names the source",
	),
	// `extends:`.
	(
		"services:\n  web:\n    image: nginx\n    extends: 918273\n",
		"services.web.extends at line 4, column 5: expected a service name, or a mapping with `service`",
	),
	// An env file.
	(
		"services:\n  web:\n    image: nginx\n    env_file: 918273\n",
		"services.web.env_file at line 4, column 5: expected a path, a mapping with `path`, or a list of them",
	),
	// A device without a target.
	(
		"services:\n  web:\n    image: nginx\n    devices: [\"/dev/null\", {source: s3cr3t-marker}]\n",
		"services.web.devices[1] at line 4, column 28: a long-form device is missing `target`",
	),
	// A device that is a number.
	(
		"services:\n  web:\n    image: nginx\n    devices: [918273]\n",
		"services.web.devices[0] at line 4, column 15: expected text, or a mapping with `source`",
	),
	// A ulimit.
	(
		"services:\n  web:\n    image: nginx\n    ulimits: {nofile: s3cr3t-markerx}\n",
		"services.web.ulimits.nofile at line 4, column 15: expected a number, or a mapping with `soft` and `hard`",
	),
	// The devices of a GPU request.
	(
		"services:\n  web:\n    image: nginx\n    gpus: s3cr3t-marker\n",
		"services.web.gpus at line 4, column 5: expected `all`, a number, or a list of devices",
	),
	// A device count.
	(
		"services:\n  web:\n    image: nginx\n    deploy: {resources: {reservations: {devices: [{capabilities: [gpu], count: [s3cr3t-marker]}]}}}\n",
		"services.web.deploy.resources.reservations.devices[0].count at line 4, column 73: expected `all` or a number",
	),
	// A port.
	(
		"services:\n  web:\n    image: nginx\n    ports: [[918273]]\n",
		"services.web.ports[0] at line 4, column 13: expected text, or a mapping with `target`",
	),
	// A published port.
	(
		"services:\n  web:\n    image: nginx\n    ports: [{target: 80, published: [s3cr3t-marker]}]\n",
		"services.web.ports[0] at line 4, column 13: expected text, or a mapping with `target`",
	),
	// An included file.
	(
		"include: [918273]\nservices:\n  web:\n    image: nginx\n",
		"include[0] at line 1, column 11: expected a path, or a mapping with `path`",
	),
];

#[test]
fn each_refusal_names_the_key_the_place_and_a_fixed_reason() {
	for (yaml, message) in REFUSALS {
		let error = parse_str(yaml).expect_err("the document must be refused");
		assert_eq!(
			error.to_string(),
			format!("failed to parse compose file: {message}"),
			"{yaml}"
		);
	}
}

#[test]
fn no_refusal_repeats_the_value() {
	for (yaml, _) in REFUSALS {
		assert!(MARKERS.iter().any(|marker| yaml.contains(marker)), "{yaml}");
		let error = parse_str(yaml).expect_err("the document must be refused");
		for shown in [error.to_string(), format!("{error:?}")] {
			for marker in MARKERS {
				assert!(!shown.contains(marker), "{shown}\n{yaml}");
			}
		}
	}
}

/// A compose file has its modes checked before and after the typed read, so
/// the reader of a `mode:` is called here on its own.
#[test]
fn a_mode_the_reader_refuses_is_not_repeated() {
	let document: serde_yaml::Value = serde_yaml::from_str("mode: 918273").expect("valid YAML");
	let error = serde_yaml::from_value::<crate::compose::types::TmpfsOptions>(document)
		.expect_err("the mode must be refused");
	let error = crate::error::ComposeError::Parse(error);
	assert_eq!(
		error.to_string(),
		"failed to parse compose file: mode: invalid mode: expected an octal number such as \"0440\""
	);
	assert!(!format!("{error:?}").contains("918273"), "{error:?}");
}
