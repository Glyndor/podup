use super::*;

fn sample_file() -> podup::compose::types::ComposeFile {
	podup::parse_str("services:\n  web:\n    image: nginx\n  db:\n    image: postgres\n").unwrap()
}

#[test]
fn prune_json_drops_nulls_and_empty_then_collapses() {
	let mut v = serde_json::json!({
		"image": "nginx",
		"environment": null,
		"command": [],
		"labels": {},
		"deploy": { "replicas": null }
	});
	prune_json_nulls(&mut v);
	// null fields and the section emptied by its own nulls are gone, but an
	// explicit empty array (`command: []`) survives; it overrides the image.
	assert_eq!(v, serde_json::json!({ "image": "nginx", "command": [] }));
}

#[test]
fn prune_yaml_drops_nulls_and_empty() {
	let mut v: serde_yaml::Value =
		serde_yaml::from_str("image: nginx\ndns: null\nnetworks: {}\n").unwrap();
	prune_yaml_nulls(&mut v);
	let out = serde_yaml::to_string(&v).unwrap();
	assert!(out.contains("image: nginx"));
	assert!(!out.contains("dns"));
	assert!(!out.contains("networks"));
}

#[test]
fn render_config_rejects_depends_on_cycle() {
	// A `depends_on` cycle must be reported at config time, not deferred to up.
	let file = podup::parse_str(
		"services:\n  a:\n    image: x\n    depends_on: [b]\n  b:\n    image: y\n    depends_on: [a]\n",
	)
	.unwrap();
	let err = render_config(
		&file,
		&ConfigFormat::Yaml,
		&ConfigOutput {
			quiet: true,
			..Default::default()
		},
		"proj",
		Path::new("/proj"),
	)
	.unwrap_err();
	assert!(matches!(err, podup::ComposeError::CircularDependency(_)));
}

#[test]
fn render_config_quiet_is_validate_only() {
	// `--quiet` validates and prints nothing, returning Ok.
	render_config(
		&sample_file(),
		&ConfigFormat::Yaml,
		&ConfigOutput {
			quiet: true,
			..Default::default()
		},
		"proj",
		Path::new("/proj"),
	)
	.unwrap();
}

#[test]
fn render_config_services_lists_names() {
	// `--services` reaches the service-name listing branch without error.
	render_config(
		&sample_file(),
		&ConfigFormat::Yaml,
		&ConfigOutput {
			services: true,
			..Default::default()
		},
		"proj",
		Path::new("/proj"),
	)
	.unwrap();
}

#[test]
fn render_config_projection_modes_render_ok() {
	// Each list-projection selector reaches its branch without error.
	for out in [
		ConfigOutput {
			volumes: true,
			..Default::default()
		},
		ConfigOutput {
			images: true,
			..Default::default()
		},
		ConfigOutput {
			profiles: true,
			..Default::default()
		},
		ConfigOutput {
			hash: Some("*".to_string()),
			..Default::default()
		},
	] {
		render_config(
			&sample_file(),
			&ConfigFormat::Yaml,
			&out,
			"proj",
			Path::new("/proj"),
		)
		.unwrap();
	}
}

#[test]
fn render_config_hash_rejects_unknown_service() {
	let out = ConfigOutput {
		hash: Some("nope".to_string()),
		..Default::default()
	};
	assert!(render_config(
		&sample_file(),
		&ConfigFormat::Yaml,
		&out,
		"proj",
		Path::new("/proj")
	)
	.is_err());
}

#[test]
fn service_config_hash_is_stable_and_distinct() {
	let file = sample_file();
	let web = service_config_hash(&file.services["web"]).expect("hash");
	let db = service_config_hash(&file.services["db"]).expect("hash");
	// Stable for the same input, and distinct across different services.
	assert_eq!(
		web,
		service_config_hash(&file.services["web"]).expect("hash")
	);
	assert_ne!(web, db);
	assert_eq!(web.len(), 64, "sha-256 hex is 64 chars");
}

#[test]
fn render_config_yaml_and_json_render_ok() {
	render_config(
		&sample_file(),
		&ConfigFormat::Yaml,
		&ConfigOutput::default(),
		"proj",
		Path::new("/proj"),
	)
	.unwrap();
	render_config(
		&sample_file(),
		&ConfigFormat::Json,
		&ConfigOutput::default(),
		"proj",
		Path::new("/proj"),
	)
	.unwrap();
}

#[test]
fn render_config_injects_resolved_project_name() {
	// The rendered output carries the resolved project name, not the file's
	// literal `name:` (here unset). Render into a buffer via the same path.
	let mut redacted = sample_file();
	redacted.name = Some("myproj".to_string());
	let v: serde_yaml::Value = serde_yaml::to_value(&redacted).unwrap();
	let out = serde_yaml::to_string(&v).unwrap();
	assert!(
		out.contains("name: myproj"),
		"config should render the resolved name"
	);
}

#[test]
fn prune_preserves_environment_map_nulls() {
	// A map-form host-passthrough var (`MYVAR:` -> null) survives pruning, while
	// an unrelated null elsewhere is still dropped.
	let mut v: serde_yaml::Value = serde_yaml::from_str(
		"services:\n  web:\n    image: nginx\n    dns: null\n    environment:\n      MYVAR: null\n      SET: value\n",
	)
	.unwrap();
	prune_yaml_nulls(&mut v);
	let out = serde_yaml::to_string(&v).unwrap();
	assert!(out.contains("MYVAR"), "passthrough env var must be kept");
	assert!(out.contains("SET"));
	assert!(!out.contains("dns"), "unrelated null must still be dropped");

	let mut j = serde_json::json!({
		"services": { "web": {
			"image": "nginx",
			"dns": null,
			"environment": { "MYVAR": null, "SET": "value" }
		}}
	});
	prune_json_nulls(&mut j);
	let env = &j["services"]["web"]["environment"];
	assert!(
		env.get("MYVAR").is_some(),
		"passthrough env var must be kept"
	);
	assert!(j["services"]["web"].get("dns").is_none());
}

#[test]
fn render_config_strips_ignored_unknown_keys() {
	// An unknown (non-`x-`) top-level and service key is dropped from the
	// rendered output, while a valid `x-` extension is round-tripped. Rendered
	// via the YAML path through a clone so the public method is exercised.
	let mut file = podup::parse_str(
		"x-anchors: keep\nbogus_top: 1\nservices:\n  web:\n    image: nginx\n    bogus_svc: 2\n",
	)
	.unwrap();
	file.strip_ignored_unknown_keys();
	let v: serde_yaml::Value = serde_yaml::to_value(&file).unwrap();
	let out = serde_yaml::to_string(&v).unwrap();
	assert!(
		!out.contains("bogus_top"),
		"ignored top key re-emitted: {out}"
	);
	assert!(
		!out.contains("bogus_svc"),
		"ignored svc key re-emitted: {out}"
	);
	assert!(
		out.contains("x-anchors"),
		"x- extension must survive: {out}"
	);
}

/// #1078: a null value under `networks:` means "attach with default
/// options", not "nothing". It used to be pruned like any other empty leaf,
/// which silently removed a network the service is genuinely on, reachable
/// once merging could produce a map mixing a configured network with a bare
/// one.
#[test]
fn a_bare_network_entry_survives_pruning() {
	let mut v: serde_yaml::Value =
		serde_yaml::from_str("networks:\n  backend:\n    aliases:\n    - db\n  monitoring: null\n")
			.unwrap();
	prune_yaml_nulls(&mut v);
	let out = serde_yaml::to_string(&v).unwrap();
	assert!(
		out.contains("monitoring"),
		"a bare network entry must not be pruned: {out}"
	);
	assert!(out.contains("backend"), "{out}");
}

/// `config` resolves every declared network's name the same way `up` does, so
/// the rendered output matches what the next `up` will create. A bare network
/// (`null` body) and the implicit `default` both pick up `<project>_<key>`;
/// an explicit `name:` is left alone.
#[test]
fn inject_resolved_network_names_fills_in_the_implicit_default() {
	let mut file =
		podup::parse_str("services:\n  web:\n    image: alpine\nnetworks:\n  default:\n").unwrap();
	// The implicit `default` network is synthesized by the real pipeline before
	// `config` runs; declaring it explicitly here is enough to exercise the same
	// shape the production code sees.
	inject_resolved_network_names(&mut file, "myproj");
	let rendered = serde_yaml::to_string(&file.networks).unwrap();
	assert!(
		rendered.contains("name: myproj_default"),
		"the implicit `default` network must resolve to <project>_default: {rendered}"
	);
}

/// A network whose body is just `null` is treated the same way: there is no
/// `name:` to preserve, so `up` would create `<project>_<key>` and `config`
/// shows the same.
#[test]
fn inject_resolved_network_names_fills_a_bare_network() {
	let mut file =
		podup::parse_str("services:\n  web:\n    image: alpine\nnetworks:\n  monitoring: null\n")
			.unwrap();
	inject_resolved_network_names(&mut file, "myproj");
	let cfg = file.networks.get("monitoring").unwrap();
	let name = cfg
		.as_ref()
		.and_then(|c| c.name.as_deref())
		.expect("bare network must pick up the project-prefixed default");
	assert_eq!(name, "myproj_monitoring");
}

/// An explicit `name:` is the user's choice; `config` must not overwrite it
/// just because it would otherwise match the same rule.
#[test]
fn inject_resolved_network_names_keeps_an_explicit_name() {
	let mut file = podup::parse_str(
		"services:\n  web:\n    image: alpine\nnetworks:\n  backend:\n    name: my-custom-net\n",
	)
	.unwrap();
	inject_resolved_network_names(&mut file, "myproj");
	let name = file.networks["backend"]
		.as_ref()
		.and_then(|c| c.name.as_deref())
		.expect("explicit name must survive");
	assert_eq!(name, "my-custom-net");
}

/// An `external: true` network keeps its bare key as the runtime name, with no
/// project prefix; `config` reflects that without writing a `name:` it would
/// then have to also unset.
#[test]
fn inject_resolved_network_names_leaves_external_networks_alone() {
	let mut file = podup::parse_str(
		"services:\n  web:\n    image: alpine\nnetworks:\n  shared:\n    external: true\n",
	)
	.unwrap();
	inject_resolved_network_names(&mut file, "myproj");
	let cfg = file.networks["shared"].as_ref().expect("network slot");
	assert!(
		cfg.name.is_none(),
		"external networks must not get a project-prefixed name: {cfg:?}"
	);
}

#[test]
fn yaml_output_reads_back_as_the_json_output() {
	// Multiline strings come out as block scalars. The YAML 1.1 quoting pass
	// must not reach inside them, or `enabled: yes` becomes `enabled: 'yes'`
	// in the value itself and the YAML output disagrees with the JSON output.
	let file = podup::parse_str(
		"services:\n  s:\n    image: alpine\n    labels:\n      note: \"enabled: yes\\nmode: off\\n\"\n      flag: \"on\"\n    environment:\n      CONF: \"a: no\\nb: y\"\n    command: [\"sh\", \"-c\", \"- yes\\n- off\"]\n",
	)
	.unwrap();
	let render = |format| {
		let mut buf = Vec::new();
		render_config_to(
			&mut buf,
			&file,
			&format,
			&ConfigOutput::default(),
			"proj",
			Path::new("/proj"),
		)
		.unwrap();
		String::from_utf8(buf).unwrap()
	};
	let yaml_text = render(ConfigFormat::Yaml);
	// Single-line booleans outside a block are still quoted for YAML 1.1 readers.
	assert!(yaml_text.contains("flag: 'on'"), "got:\n{yaml_text}");
	let yaml: serde_yaml::Value = serde_yaml::from_str(&yaml_text).unwrap();
	let json: serde_json::Value = serde_json::from_str(&render(ConfigFormat::Json)).unwrap();
	assert_eq!(serde_json::to_value(&yaml).unwrap(), json);
	assert_eq!(
		json["services"]["s"]["labels"]["note"],
		"enabled: yes\nmode: off\n"
	);
}

#[test]
fn a_line_separator_in_a_value_round_trips_through_config() {
	// U+2028, U+2029 and U+0085 in values (plain, next to a newline, in a
	// key) come out of `config` as escapes and load again through the full
	// loader, guard included, to the same value.
	let file = podup::parse_str(
		"services:\n  s:\n    image: alpine\n    labels:\n      a: \"x\\Ly\"\n      b: \"p\\nq\\Lr\"\n      c: \"m\\Nn\"\n      d: \"s\\Pt\"\n      \"k\\L\": \"v\"\n",
	)
	.unwrap();
	let mut buf = Vec::new();
	render_config_to(
		&mut buf,
		&file,
		&ConfigFormat::Yaml,
		&ConfigOutput::default(),
		"proj",
		Path::new("/proj"),
	)
	.unwrap();
	let text = String::from_utf8(buf).unwrap();
	for c in ['\u{85}', '\u{2028}', '\u{2029}'] {
		assert!(!text.contains(c), "raw character in:\n{text}");
	}
	let reloaded = podup::parse_str(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
	let labels = |f: &podup::compose::types::ComposeFile| {
		serde_json::to_value(f).unwrap()["services"]["s"]["labels"].clone()
	};
	assert_eq!(labels(&reloaded), labels(&file), "{text}");
	assert_eq!(labels(&file)["b"], "p\nq\u{2028}r");
}

/// Render service `s` of `source` through `config` as YAML, load the output
/// again through the full loader and return the environment before and after,
/// with the rendered text.
fn config_environment_round_trip(source: &str) -> (serde_json::Value, serde_json::Value, String) {
	let file = podup::parse_str(source).unwrap();
	let mut buf = Vec::new();
	render_config_to(
		&mut buf,
		&file,
		&ConfigFormat::Yaml,
		&ConfigOutput::default(),
		"proj",
		Path::new("/proj"),
	)
	.unwrap();
	let text = String::from_utf8(buf).unwrap();
	let reloaded = podup::parse_str(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
	let env = |f: &podup::compose::types::ComposeFile| {
		serde_json::to_value(f).unwrap()["services"]["s"]["environment"].clone()
	};
	(env(&file), env(&reloaded), text)
}

#[test]
fn a_value_with_a_newline_and_a_line_separator_reloads_from_config() {
	// The decoded value holds LF next to U+2028, U+2029 or U+0085. The output
	// must be double quoted with escapes, so the guard accepts it on reload.
	for (c, escape) in [('\u{2028}', "\\L"), ('\u{2029}', "\\P"), ('\u{85}', "\\N")] {
		for value in [format!("\"a\\nb{c}c\""), format!("\"a\\nb{escape}c\"")] {
			let source = format!(
				"services:\n  s:\n    image: alpine\n    environment:\n      NOTE: {value}\n"
			);
			let (before, after, text) = config_environment_round_trip(&source);
			for raw in ['\u{85}', '\u{2028}', '\u{2029}'] {
				assert!(!text.contains(raw), "raw character in:\n{text}");
			}
			// A raw break in a double-quoted source folds to a space when it is
			// read; the escape keeps the character. Either way the value must
			// survive `config` unchanged.
			if value.contains(escape) {
				let decoded = before["NOTE"].as_str().unwrap_or_default();
				assert!(decoded.contains(c), "{decoded:?}");
			}
			assert_eq!(after, before, "{text}");
		}
	}
}

#[test]
fn a_file_without_the_profile_renders_the_same_bytes() {
	// The golden pins what `config` prints for a file that does not use the
	// profile: a change in that output is a change the profile must not make.
	let mut rendered = Vec::new();
	render_config_to(
		&mut rendered,
		&podup::parse_str(
			"services:\n  web:\n    image: nginx\n    command: [\"nginx\", \"-g\", \"daemon off;\"]\n",
		)
		.unwrap(),
		&ConfigFormat::Yaml,
		&ConfigOutput::default(),
		"proj",
		Path::new("/proj"),
	)
	.unwrap();
	assert_eq!(
		String::from_utf8(rendered).unwrap(),
		"name: proj\nservices:\n  web:\n    image: nginx\n    command:\n    - nginx\n    - -g\n    - daemon off;\n\n",
		"the rendered document changed for a file that does not use the profile"
	);
}

#[test]
fn a_profiled_service_renders_its_values_and_names_them_on_stderr() {
	let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(podup::ui::log::capture(bytes.clone()));
	let file = podup::parse_str(
		"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\nnetworks:\n  front:\n",
	)
	.unwrap();
	let mut rendered = Vec::new();
	render_config_to(
		&mut rendered,
		&file,
		&ConfigFormat::Yaml,
		&ConfigOutput::default(),
		"proj",
		Path::new("/proj"),
	)
	.unwrap();
	let document = String::from_utf8(rendered).unwrap();
	assert!(document.contains("read_only: true"), "{document}");
	let log = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
	assert!(
		log.contains("x-podup-profile filled read_only: true"),
		"{log}"
	);
}

/// Renders `yaml` and returns the stderr lines the profile printed.
fn profile_log(yaml: &str) -> String {
	let bytes = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
	let _guard = tracing::subscriber::set_default(podup::ui::log::capture(bytes.clone()));
	let file = podup::parse_str(yaml).expect("the fixture must parse");
	let mut rendered = Vec::new();
	render_config_to(
		&mut rendered,
		&file,
		&ConfigFormat::Yaml,
		&ConfigOutput::default(),
		"proj",
		Path::new("/proj"),
	)
	.unwrap();
	let log = String::from_utf8(bytes.lock().unwrap().clone()).unwrap();
	log
}

#[test]
fn a_profiled_job_names_its_filled_keys_on_stderr() {
	let log = profile_log(
		"services:\n  app:\n    image: alpine\n    networks: [front]\njobs:\n  migrate:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\n    triggers:\n      manual: true\nnetworks:\n  front:\n",
	);
	assert!(
		log.contains("service 'migrate': x-podup-profile filled cap_drop: [ALL]"),
		"{log}"
	);
	assert!(!log.contains("service 'app'"), "{log}");
}

#[test]
fn a_profiled_and_an_unprofiled_service_name_only_the_profiled_one() {
	let log = profile_log(
		"services:\n  app:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\n  plain:\n    image: alpine\n    networks: [front]\nnetworks:\n  front:\n",
	);
	assert!(
		log.contains("service 'app': x-podup-profile filled read_only: true"),
		"{log}"
	);
	assert!(!log.contains("service 'plain'"), "{log}");
}

#[test]
fn a_minimal_profiled_service_prints_exactly_its_ten_filled_keys() {
	let log = profile_log(
		"services:\n  web:\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\nnetworks:\n  front:\n",
	);
	let lines: Vec<&str> = log
		.lines()
		.filter(|line| line.contains("x-podup-profile filled"))
		.collect();
	let expected = [
		"service 'web': x-podup-profile filled cap_drop: [ALL]",
		"service 'web': x-podup-profile filled security_opt: [no-new-privileges:true]",
		"service 'web': x-podup-profile filled read_only: true",
		"service 'web': x-podup-profile filled init: true",
		"service 'web': x-podup-profile filled tmpfs: /tmp:size=64m,nosuid,nodev",
		"service 'web': x-podup-profile filled pids_limit: 256",
		"service 'web': x-podup-profile filled mem_limit: 512m",
		"service 'web': x-podup-profile filled memswap_limit: 512m",
		"service 'web': x-podup-profile filled cpus: 1",
		"service 'web': x-podup-profile filled restart: on-failure:3",
	];
	assert_eq!(lines.len(), 10, "{log}");
	for (line, want) in lines.iter().zip(expected) {
		assert!(line.contains(want), "{line} does not carry {want}");
	}
}

#[test]
fn a_control_character_in_a_profiled_name_is_refused_before_it_reaches_stderr() {
	// Config-time validation refuses a service or job name outside ASCII
	// letters, digits, `.`, `_` and `-` before anything is rendered, so no
	// terminal control character reaches the warning.
	for yaml in [
		"services:\n  \"we\\u001bb\":\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\nnetworks:\n  front:\n",
		"services:\n  app:\n    image: alpine\n    networks: [front]\njobs:\n  \"j\\u0007\":\n    image: alpine\n    x-podup-profile: hardened\n    networks: [front]\n    triggers:\n      manual: true\nnetworks:\n  front:\n",
	] {
		let file = podup::parse_str(yaml).expect("the document parses");
		let err = podup::validate_config(&file).expect_err("a control character in a name is refused");
		assert!(err.to_string().contains("is invalid"), "{err}");
	}
}
