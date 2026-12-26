use crate::parse_str;
use crate::quadlet::generate_at;
use crate::quadlet::tests::unit_named;

/// #1656: the `x-podman-autoupdate` extension reaches the Quadlet unit as
/// `AutoUpdate=<value>`, so `generate quadlet` and `autostart --mode quadlet`
/// carry it too, not just the live `up` path. Quadlet derives the
/// `io.containers.autoupdate` label itself from that key, so the
/// `Label=io.containers.autoupdate=...` line is intentionally not emitted
/// (duplicating it would mask a real override on the Quadlet side).
#[test]
fn quadlet_emits_autoupdate_and_no_duplicate_label() {
	let yaml = r#"
services:
  app:
    image: x
    x-podman-autoupdate: registry
"#;
	let file = parse_str(yaml).unwrap();
	let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
	let c = &unit_named(&out, "p-app.container").contents;
	assert!(c.contains("AutoUpdate=registry"), "{c}");
	assert!(
		!c.contains("Label=io.containers.autoupdate"),
		"Quadlet sets the label itself from AutoUpdate=, so the Label= line \
		 must not be duplicated: {c}"
	);
}

/// #1656: `local` is a distinct allowed value and must reach the unit verbatim.
#[test]
fn quadlet_emits_autoupdate_local() {
	let yaml = r#"
services:
  app:
    image: x
    x-podman-autoupdate: local
"#;
	let file = parse_str(yaml).unwrap();
	let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
	let c = &unit_named(&out, "p-app.container").contents;
	assert!(c.contains("AutoUpdate=local"), "{c}");
}

/// #1656: invalid values warn rather than emitting, the way
/// `x-podman-on-failure` does, generation has no error channel, and a bad
/// `AutoUpdate=` would make Quadlet drop the whole unit at daemon-reload.
#[test]
fn quadlet_warns_on_an_invalid_autoupdate_value() {
	let yaml = r#"
services:
  app:
    image: x
    x-podman-autoupdate: always
"#;
	let file = parse_str(yaml).unwrap();
	let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
	let c = &unit_named(&out, "p-app.container").contents;
	assert!(!c.contains("AutoUpdate="), "must not emit a bad value: {c}");
	assert!(
		out.warnings.iter().any(|w| w.contains("always")),
		"expected a warning naming the bad value: {:?}",
		out.warnings
	);
}

#[test]
fn restart_policies_map_to_systemd() {
	let cases = [
		("no", "Restart=no"),
		("always", "Restart=always"),
		("unless-stopped", "Restart=always"),
		("on-failure", "Restart=on-failure"),
	];
	for (policy, expected) in cases {
		let yaml = format!("services:\n  s:\n    image: x\n    restart: {policy}\n");
		let file = parse_str(&yaml).unwrap();
		let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
		assert!(
			unit_named(&out, "p-s.container")
				.contents
				.contains(expected),
			"{policy} -> {expected}"
		);
	}
}

#[test]
fn optional_dependency_uses_wants_not_requires() {
	let yaml = r#"
services:
  web:
    image: nginx
    depends_on:
      cache:
        condition: service_started
        required: false
  cache:
    image: redis
"#;
	let file = parse_str(yaml).unwrap();
	let out = generate_at(&file, "proj", std::path::Path::new("/srv/app"));
	let c = &unit_named(&out, "proj-web.container").contents;
	assert!(c.contains("After=proj-cache.service"));
	assert!(c.contains("Wants=proj-cache.service"));
	assert!(!c.contains("Requires=proj-cache.service"));
}

/// A grace period written as more than one number and unit, the way the
/// compose specification writes it, reaches the unit as seconds.
#[test]
fn a_compound_stop_grace_period_reaches_the_unit() {
	let yaml = r#"
services:
  app:
    image: x
    stop_grace_period: 1m30s
"#;
	let file = parse_str(yaml).unwrap();
	let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
	let c = &unit_named(&out, "p-app.container").contents;
	assert!(c.contains("StopTimeout=90"), "{c}");
}

/// A grace period of half a second is half a second, not an instant kill: the
/// timeout is rounded up, never down to nothing.
#[test]
fn a_fractional_stop_grace_period_is_rounded_up() {
	let yaml = r#"
services:
  app:
    image: x
    stop_grace_period: 500ms
"#;
	let file = parse_str(yaml).unwrap();
	let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
	let c = &unit_named(&out, "p-app.container").contents;
	assert!(c.contains("StopTimeout=1"), "{c}");
	assert!(!c.contains("StopTimeout=0"), "{c}");
}

/// systemd gives a unit 90s to start and to stop, and Quadlet sets neither from
/// the container keys. A long `stop_grace_period` was cut short by SIGKILL, and
/// a `Notify=healthy` unit was marked failed while its healthcheck still had
/// time to pass.
#[test]
fn long_grace_and_health_budgets_reach_the_service_section() {
	let yaml = "services:\n  s:\n    image: x\n    stop_grace_period: 5m\n    \
	            healthcheck: {test: [\"CMD\", \"true\"], start_period: 3m}\n";
	let file = parse_str(yaml).unwrap();
	let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
	let c = &unit_named(&out, "p-s.container").contents;
	// 180s start period + 3 retries x (30s interval + 30s timeout) + 30s margin.
	assert!(c.contains("TimeoutStartSec=390\n"), "{c}");
	assert!(c.contains("TimeoutStopSec=330\n"), "{c}");
}

/// Within the default nothing is written, so a short grace period stays as it was.
#[test]
fn short_budgets_keep_the_systemd_default() {
	let yaml = "services:\n  s:\n    image: x\n    stop_grace_period: 10s\n";
	let file = parse_str(yaml).unwrap();
	let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
	let c = &unit_named(&out, "p-s.container").contents;
	assert!(!c.contains("TimeoutStopSec"), "{c}");
	assert!(!c.contains("TimeoutStartSec"), "{c}");
}

/// A restart policy with no maximum keeps restarting, so systemd's start rate
/// limit (five starts in ten seconds) is turned off in `[Unit]`, and a second
/// is left between restarts.
#[test]
fn an_unbounded_restart_policy_turns_the_start_limit_off() {
	for (fragment, expected) in [
		("restart: always", "always"),
		("restart: unless-stopped", "always"),
		("restart: on-failure", "on-failure"),
		(
			"deploy:\n      restart_policy:\n        condition: any\n",
			"always",
		),
	] {
		let yaml = format!("services:\n  s:\n    image: x\n    {fragment}\n");
		let file = parse_str(&yaml).unwrap();
		let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
		let c = &unit_named(&out, "p-s.container").contents;
		let unit = c.find("[Unit]").expect("a [Unit] section");
		let container = c.find("[Container]").expect("a [Container] section");
		let at = c
			.find("StartLimitIntervalSec=0\n")
			.unwrap_or_else(|| panic!("{fragment}: no start limit in:\n{c}"));
		assert!(
			unit < at && at < container,
			"{fragment}: outside [Unit] in:\n{c}"
		);
		assert!(c.contains("RestartSec=1\n"), "{fragment}: {c}");
		assert!(
			c.contains(&format!("Restart={expected}\n")),
			"{fragment}: {c}"
		);
	}
}

/// `on-failure:3` allows three restarts over the life of the unit. systemd
/// counts the first start too, and without a window nothing resets the count,
/// so the burst is one more than the maximum and the interval is infinite.
#[test]
fn a_restart_maximum_without_a_window_is_counted_over_the_life_of_the_unit() {
	for fragment in [
		"restart: on-failure:3",
		"deploy:\n      restart_policy:\n        condition: on-failure\n        max_attempts: 3\n",
	] {
		let yaml = format!("services:\n  s:\n    image: x\n    {fragment}\n");
		let file = parse_str(&yaml).unwrap();
		let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
		let c = &unit_named(&out, "p-s.container").contents;
		assert!(c.contains("StartLimitBurst=4\n"), "{fragment}: {c}");
		assert!(
			c.contains("StartLimitIntervalSec=infinity\n"),
			"{fragment}: {c}"
		);
		assert!(!c.contains("StartLimitIntervalSec=0\n"), "{fragment}: {c}");
	}
}

/// `restart: no` restarts nothing, so no start limit is written for it.
#[test]
fn a_policy_that_never_restarts_writes_no_start_limit() {
	let yaml = "services:\n  s:\n    image: x\n    restart: \"no\"\n";
	let file = parse_str(yaml).unwrap();
	let out = generate_at(&file, "p", std::path::Path::new("/srv/app"));
	let c = &unit_named(&out, "p-s.container").contents;
	assert!(c.contains("Restart=no\n"), "{c}");
	assert!(!c.contains("StartLimit"), "{c}");
}
