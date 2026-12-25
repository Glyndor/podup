use podup::parse_str;

use super::{check_dev_script_unknown, check_dev_server_on_loopback, check_dev_server_published};

fn run(yaml: &str) -> (usize, usize, usize) {
	let file = parse_str(yaml).expect("valid compose");
	let service = file.services.get("web").expect("web service");
	(
		check_dev_server_published("web", service, &file).len(),
		check_dev_server_on_loopback("web", service, &file).len(),
		check_dev_script_unknown("web", service, &file).len(),
	)
}

fn service(command: &str, ports: &str) -> String {
	format!("services:\n  web:\n    image: node\n    command: {command}\n{ports}")
}

#[test]
fn finds_server_forms_and_exclusions() {
	for cmd in [
		"[vite]",
		"[vite, dev]",
		"[vite, serve]",
		"[next, dev]",
		"[astro, dev]",
		"[webpack, serve]",
		"[webpack-dev-server]",
		"[ng, serve]",
		"[nuxt, dev]",
		"[nuxi, dev]",
		"[remix, dev]",
		"[react-router, dev]",
		"[php, artisan, serve]",
		"[flask, run]",
		"[rails, server]",
	] {
		assert_eq!(
			run(&service(cmd, "    ports: [\"3000:3000\"]\n")).0,
			1,
			"{cmd}"
		);
	}
	for cmd in [
		"[next, start]",
		"[astro, preview]",
		"[vite, build]",
		"[vite, preview]",
		"[vite, optimize]",
		"[echo, vite]",
		"[./deploy, next, dev-notes]",
	] {
		assert_eq!(
			run(&service(cmd, "    ports: [\"3000:3000\"]\n")).0,
			0,
			"{cmd}"
		);
	}
}

#[test]
fn recognizes_package_scripts_and_shell_command_parts() {
	for command in ["[yarn, dev]", "[npm, run, dev]", "[bun, dev]"] {
		assert_eq!(
			run(&service(command, "    ports: [\"3000:3000\"]\n")).2,
			1,
			"{command}"
		);
	}
	assert_eq!(
		run(&service("[npm, dev]", "    ports: [\"3000:3000\"]\n")).2,
		0
	);
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [sh, -c, \"npm ci && npm run dev\"]\n    ports: [\"3000:3000\"]\n").2, 1);
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [sh, -c, \"echo vite\"]\n    ports: [\"3000:3000\"]\n").0, 0);
}

#[test]
fn ipv6_short_port_is_loopback() {
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [vite]\n    ports: [\"[::1]:5173:5173\"]\n").1, 1);
}

#[test]
fn command_entrypoint_shell_and_prefixes() {
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [sh, -c, \"npm ci && vite --host\"]\n    ports: [\"3000:3000\"]\n").0, 1);
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [./node_modules/.bin/next, dev]\n    ports: [\"3000:3000\"]\n").0, 1);
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [NAME=value, next, dev]\n    ports: [\"3000:3000\"]\n").0, 1);
	assert_eq!(run("services:\n  web:\n    image: node\n    entrypoint: [next]\n    command: [dev]\n    ports: [\"3000:3000\"]\n").0, 1);
}

#[test]
fn reports_published_and_loopback_ports_separately() {
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [vite]\n    ports: [\"127.0.0.1:5173:5173\", \"[::1]:5173:5173\", \"localhost:5173:5173\"]\n").1, 3);
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [vite]\n    ports: [\"192.168.1.10:5173:5173\", \"0.0.0.0:5173:5173\", \"5173:5173\"]\n").0, 3);
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [vite]\n    ports:\n      - target: 5173\n        published: 15173\n").0, 1);
	assert_eq!(
		run("services:\n  web:\n    image: node\n    command: [vite]\n    expose: [5173]\n").0,
		0
	);
	assert_eq!(
		run("services:\n  web:\n    image: node\n    command: [vite]\n").0,
		0
	);
}

#[test]
fn unknown_dev_scripts_need_published_ports() {
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [npm, run, dev]\n    ports: [\"3000:3000\"]\n").2, 1);
	assert_eq!(run("services:\n  web:\n    image: node\n    command: [npm, start]\n    ports: [\"3000:3000\"]\n").2, 0);
}

fn yaml(body: &str) -> String {
	format!("services:\n  web:\n    image: node\n{body}")
}

#[test]
fn runner_flags_and_package_options_do_not_hide_the_server() {
	for (command, expected) in [
		("[npx, --yes, next, dev]", 1),
		("[npx, -p, vite, vite]", 1),
		("[npx, --, vite]", 1),
		("[pnpm, exec, vite]", 1),
		("[bun, x, vite]", 1),
		("[exec, vite]", 1),
		("[yarn, vite]", 1),
		("[npx, --yes, next, build]", 0),
	] {
		assert_eq!(
			run(&yaml(&format!(
				"    command: {command}\n    ports: [\"3000:3000\"]\n"
			)))
			.0,
			expected,
			"{command}"
		);
	}
}

#[test]
fn node_running_a_server_script_is_tested_both_ways() {
	let published = |command: &str| {
		run(&yaml(&format!(
			"    command: {command}\n    ports: [\"3000:3000\"]\n"
		)))
		.0
	};
	assert_eq!(published("[node, ./node_modules/vite/bin/vite.js]"), 1);
	assert_eq!(published("[node, node_modules/next/dist/bin/next, dev]"), 1);
	assert_eq!(published("[node, ./server.js]"), 0);
	assert_eq!(published("[node, ./dist/build.mjs]"), 0);
}

#[test]
fn a_server_word_inside_quotes_of_a_shell_string_is_not_a_server() {
	assert_eq!(
		run(&yaml(
			"    command: [sh, -c, \"echo 'next dev'\"]\n    ports: [\"3000:3000\"]\n"
		))
		.0,
		0
	);
	assert_eq!(
		run(&yaml(
			"    command: [sh, -c, \"echo vite && true\"]\n    ports: [\"3000:3000\"]\n"
		))
		.0,
		0
	);
}

#[test]
fn a_string_command_is_read_as_the_words_the_engine_runs() {
	// `command:` as a string is split the way Compose splits it: an unquoted
	// `&&` ends the words, so the engine runs `sleep 1` and never `vite`.
	assert_eq!(
		run(&yaml("    command: npx vite\n    ports: [\"3000:3000\"]\n")).0,
		1
	);
	assert_eq!(
		run(&yaml(
			"    command: sleep 1 && vite\n    ports: [\"3000:3000\"]\n"
		))
		.0,
		0
	);
}

#[test]
fn long_form_ports_read_host_ip_like_the_short_form() {
	let loopback_long = |ip: &str| {
		run(&yaml(&format!(
			"    command: [vite]\n    ports:\n      - target: 5173\n        published: \"5173\"\n        host_ip: \"{ip}\"\n"
		)))
	};
	assert_eq!(loopback_long("127.0.0.1"), (0, 1, 0));
	assert_eq!(loopback_long("::1"), (0, 1, 0));
	assert_eq!(loopback_long("[::1]"), (0, 1, 0));
	assert_eq!(loopback_long("[::]"), (1, 0, 0));
	assert_eq!(loopback_long("::"), (1, 0, 0));
	assert_eq!(loopback_long("0.0.0.0"), (1, 0, 0));
}

#[test]
fn unknown_script_stays_silent_when_the_server_is_recognised() {
	assert_eq!(
		run(&yaml("    command: [vite]\n    ports: [\"3000:3000\"]\n")).2,
		0
	);
	assert_eq!(
		run(&yaml(
			"    command: [npx, vite]\n    ports: [\"3000:3000\"]\n"
		))
		.2,
		0
	);
}

fn published_reasons(yaml: &str) -> Vec<String> {
	let file = parse_str(yaml).expect("valid compose");
	let service = file.services.get("web").expect("web service");
	check_dev_server_published("web", service, &file)
		.into_iter()
		.map(|f| f.reason)
		.collect()
}

#[test]
fn a_runner_option_with_no_value_left_does_not_panic() {
	for command in [
		"[npx, -p]",
		"[npx, --]",
		"[pnpm, --filter]",
		"[bun, --cwd]",
		"[yarn, --cwd]",
		"[pnpm, exec, --filter]",
		"[--]",
	] {
		assert_eq!(
			run(&yaml(&format!(
				"    command: {command}\n    ports: [\"3000:3000\"]\n"
			)))
			.0,
			0,
			"{command}"
		);
	}
}

#[test]
fn a_positional_argument_or_a_flag_value_does_not_hide_a_server() {
	assert_eq!(
		run(&service("[vite, ./app]", "    ports: [\"3000:3000\"]\n")).0,
		1
	);
	assert_eq!(
		run(&service(
			"[vite, --outDir, build]",
			"    ports: [\"3000:3000\"]\n"
		))
		.0,
		1
	);
	// `build` counts only as the subcommand, the word right after `vite`.
	assert_eq!(
		run(&service(
			"[vite, build, ./app]",
			"    ports: [\"3000:3000\"]\n"
		))
		.0,
		0
	);
}

#[test]
fn a_package_option_value_is_skipped_before_the_server() {
	assert_eq!(
		run(&yaml(
			"    command: [npx, --package, next@latest, next, dev]\n    ports: [\"3000:3000\"]\n"
		))
		.0,
		1
	);
	assert_eq!(
		run(&yaml(
			"    command: [yarn, --cwd, app, vite]\n    ports: [\"3000:3000\"]\n"
		))
		.0,
		1
	);
}

#[test]
fn package_scripts_named_like_a_server_are_unknown_in_every_form() {
	for command in [
		"[npm, run-script, dev]",
		"[npm, run, serve]",
		"[pnpm, dev]",
		"[yarn, dev]",
		"[bun, dev]",
	] {
		assert_eq!(
			run(&service(command, "    ports: [\"3000:3000\"]\n")).2,
			1,
			"{command}"
		);
	}
}

#[test]
fn a_bare_container_port_is_published_on_an_engine_assigned_host_port() {
	let reasons = published_reasons(&service("[vite]", "    ports: [\"5173\"]\n"));
	assert_eq!(reasons.len(), 1, "{reasons:?}");
	assert!(
		reasons[0].contains("a host port the engine assigns"),
		"{reasons:?}"
	);
	assert!(!reasons[0].contains("publishes port 5173"), "{reasons:?}");
}

#[test]
fn an_empty_host_port_on_loopback_is_the_loopback_finding() {
	let (published, loopback, _) = run(&service("[vite]", "    ports: [\"127.0.0.1::5173\"]\n"));
	assert_eq!((published, loopback), (0, 1));
}
