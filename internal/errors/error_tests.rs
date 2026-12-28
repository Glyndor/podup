use super::ComposeError;

#[test]
fn display_covers_all_variants() {
	let cases: &[(&str, ComposeError)] = &[
		(
			"failed to parse compose file",
			ComposeError::Parse(serde_yaml::from_str::<serde_yaml::Value>(":\0").unwrap_err()),
		),
		(
			"compose file not found: f",
			ComposeError::FileNotFound("f".into()),
		),
		("io error:", ComposeError::Io(std::io::Error::other("x"))),
		(
			"service 's' not found",
			ComposeError::ServiceNotFound("s".into()),
		),
		("c", ComposeError::CircularDependency("c".into())),
		(
			"service 'svc' has no image or build config",
			ComposeError::NoImageOrBuild("svc".into()),
		),
		(
			"required variable 'V' is not set: reason",
			ComposeError::RequiredVarNotSet {
				var: "V".into(),
				msg: "reason".into(),
			},
		),
		(
			"health check timeout for container 'c'",
			ComposeError::HealthCheckTimeout("c".into()),
		),
		(
			"invalid port mapping: p",
			ComposeError::InvalidPort("p".into()),
		),
		(
			"podman error:",
			ComposeError::Podman(crate::libpod::PodmanError::Api {
				status: 500,
				message: "boom".into(),
			}),
		),
		(
			"invalid variable substitution: bad",
			ComposeError::InvalidSubstitution("bad".into()),
		),
		("build error: b", ComposeError::Build("b".into())),
		(
			"failed to pull image img:1: refused",
			ComposeError::ImagePull("img:1: refused".into()),
		),
		("cp error: c", ComposeError::Copy("c".into())),
		("extends error: e", ComposeError::Extends("e".into())),
		("include error: i", ComposeError::Include("i".into())),
		("watch error: w", ComposeError::Watch("w".into())),
		("watch error: x", ComposeError::WatchExit("x".into())),
		(
			"unsupported feature: u",
			ComposeError::Unsupported("u".into()),
		),
		(
			"run container exited with code 1",
			ComposeError::RunExited(1),
		),
		("update error: u", ComposeError::Update("u".into())),
		(
			"external resource not found: external volume \"v\" does not exist",
			ComposeError::ExternalNotFound("external volume \"v\" does not exist".into()),
		),
		(
			"service 'web' publishes fixed host port(s) [8080] but is scaled to 3 replicas",
			ComposeError::ScalePortConflict {
				service: "web".into(),
				replicas: 3,
				ports: vec![8080],
			},
		),
		(
			"container 'web' exited with code 7 while waiting for it to be ready",
			ComposeError::WaitServiceExited {
				container: "web".into(),
				code: 7,
			},
		),
		(
			"container 'web' exited with code 137 (killed by SIGKILL, cause unknown) while waiting for it to be ready",
			ComposeError::WaitServiceExited {
				container: "web".into(),
				code: 137,
			},
		),
		(
			"service 'web' requests 100000 replicas, which exceeds the limit of 256",
			ComposeError::ReplicaLimitExceeded {
				service: "web".into(),
				replicas: 100_000,
				max: 256,
			},
		),
		(
			"timed out after 30s waiting for services to become healthy",
			ComposeError::WaitTimeout { secs: 30 },
		),
		(
			"service 'web' has no replica 99 (replica indexes are 1-based)",
			ComposeError::ReplicaIndex {
				service: "web".into(),
				index: 99,
			},
		),
		(
			"io error: /out/x.tar:",
			ComposeError::IoPath {
				path: "/out/x.tar".into(),
				source: std::io::Error::other("boom"),
			},
		),
		(
			"build context './ctx' for service 'web':",
			ComposeError::BuildContext {
				service: "web".into(),
				path: "./ctx".into(),
				source: std::io::Error::other("boom"),
			},
		),
		(
			"service 'web' is not running",
			ComposeError::NotRunning("web".into()),
		),
		(
			"exec failed: the exec session did not start within 20s",
			ComposeError::ExecFailed("the exec session did not start within 20s".into()),
		),
		(
			"invalid --timeout -5: use -1 to wait indefinitely or a non-negative number of seconds",
			ComposeError::InvalidTimeout(-5),
		),
		(
			"env file not found: app.env",
			ComposeError::EnvFile("env file not found: app.env".into()),
		),
		(
			"linger is not enabled",
			ComposeError::Autostart("linger is not enabled".into()),
		),
	];
	for (expected_prefix, err) in cases {
		let msg = err.to_string();
		assert!(
			msg.starts_with(expected_prefix),
			"Display for {:?}: got {msg:?}, expected prefix {expected_prefix:?}",
			std::mem::discriminant(err),
		);
	}
	let code_7 = ComposeError::WaitServiceExited {
		container: "web".into(),
		code: 7,
	}
	.to_string();
	assert_eq!(
		code_7,
		"container 'web' exited with code 7 while waiting for it to be ready"
	);
	let code_137 = ComposeError::WaitServiceExited {
		container: "web".into(),
		code: 137,
	}
	.to_string();
	assert_eq!(
		code_137,
		"container 'web' exited with code 137 (killed by SIGKILL, cause unknown) while waiting for it to be ready"
	);
	assert!(!code_137.contains("OOM"));
	assert!(!code_137.contains("memory"));
	let error = ComposeError::WaitServiceOutOfMemory {
		container: "proj-web-1\u{1b}[2J".into(),
		code: 137,
		limit: None,
	};
	let msg = error.to_string();
	assert!(!msg.as_bytes().contains(&0x1b), "raw ESC in {msg:?}");
	assert!(
		msg.contains("proj-web-1\\u{1b}[2J"),
		"escaped ESC in {msg:?}"
	);
}

#[test]
fn wait_service_out_of_memory_display_formats_limit() {
	let cases = [
		(Some(536_870_912), "at its limit of 512 MiB"),
		(Some(33_554_433), "at its limit of 33554433 bytes"),
		(Some(0), "ran out of memory and the kernel killed it"),
		(Some(-1), "ran out of memory and the kernel killed it"),
		(None, "ran out of memory and the kernel killed it"),
	];
	for (limit, expected) in cases {
		let msg = ComposeError::WaitServiceOutOfMemory {
			container: "proj-web-1".into(),
			code: 137,
			limit,
		}
		.to_string();
		assert!(msg.contains("container 'proj-web-1'"), "{msg:?}");
		assert!(msg.contains(expected), "{msg:?}");
		assert!(msg.contains("exit code 137"), "{msg:?}");
		if limit.is_none() || limit.is_some_and(|value| value <= 0) {
			assert!(!msg.contains("limit of"), "{msg:?}");
		}
	}
}

#[test]
fn parse_display_does_not_echo_offending_scalar() {
	// A type error embeds the offending scalar in the raw serde_yaml message
	// (`invalid type: string "s3cr3t-token", ...`). The Display must not surface
	// that content; it points at the location instead, so a non-compose file
	// pointed at with `-f` cannot leak its bytes onto stderr.
	#[derive(Debug, serde::Deserialize)]
	struct OnlyMap {
		#[allow(dead_code)]
		services: std::collections::BTreeMap<String, String>,
	}
	let err = serde_yaml::from_str::<OnlyMap>("services: s3cr3t-token\n").unwrap_err();
	let msg = ComposeError::Parse(err).to_string();
	assert!(
		!msg.contains("s3cr3t-token"),
		"parse error must not echo file content, got {msg:?}"
	);
	assert!(msg.starts_with("failed to parse compose file"));
}

#[test]
fn source_provided_for_wrapped_variants() {
	use std::error::Error;
	let io = ComposeError::Io(std::io::Error::other("x"));
	assert!(io.source().is_some());
	// Parse and Podman also wrap a lower-level error and expose it.
	let parse = ComposeError::Parse(serde_yaml::from_str::<serde_yaml::Value>(":\0").unwrap_err());
	assert!(parse.source().is_some());
	let podman = ComposeError::Podman(crate::libpod::PodmanError::Api {
		status: 500,
		message: "boom".into(),
	});
	assert!(podman.source().is_some());
	let svc = ComposeError::ServiceNotFound("s".into());
	assert!(svc.source().is_none());
}

#[test]
fn service_name_control_chars_are_escaped_in_display() {
	// A crafted name carrying an ESC sequence and newline must not reach the
	// terminal raw: the control bytes are escaped, the quotes preserved.
	let err = ComposeError::ServiceNotFound("we\x1b[31mb\n".into());
	let msg = err.to_string();
	assert!(!msg.contains('\x1b'), "ESC must be escaped: {msg:?}");
	assert!(!msg.contains('\n'), "newline must be escaped: {msg:?}");
	assert!(
		msg.contains("\\u{1b}") && msg.contains("\\n"),
		"got {msg:?}"
	);
}

#[test]
fn replica_index_hint_is_outside_the_quoted_name() {
	// The hint must render after the closing quote, not inside the service name.
	let err = ComposeError::ReplicaIndex {
		service: "web".into(),
		index: 0,
	};
	let msg = err.to_string();
	assert!(msg.contains("'web'"), "service name stays clean: {msg:?}");
	assert!(!msg.contains("'web "), "hint leaked into the name: {msg:?}");
	assert!(msg.contains("1-based"));
}

#[test]
fn from_impls_convert_correctly() {
	let io_err = std::io::Error::other("x");
	let e: ComposeError = io_err.into();
	assert!(matches!(e, ComposeError::Io(_)));

	let yaml_err = serde_yaml::from_str::<serde_yaml::Value>(":\0").unwrap_err();
	let e: ComposeError = yaml_err.into();
	assert!(matches!(e, ComposeError::Parse(_)));

	let podman_err = crate::libpod::PodmanError::Api {
		status: 404,
		message: "not found".into(),
	};
	let e: ComposeError = podman_err.into();
	assert!(matches!(e, ComposeError::Podman(_)));
}

#[test]
fn sanitize_name_escapes_cr_nul_del_and_c1_controls() {
	let out = super::sanitize_name("a\rb\u{0}c\u{7f}d\u{9b}e\u{85}f\u{1b}g");
	assert_eq!(out, "a\\rb\\u{0}c\\u{7f}d\\u{9b}e\\u{85}f\\u{1b}g");
	assert!(matches!(
		super::sanitize_name("plain é"),
		std::borrow::Cow::Borrowed(_)
	));
}

/// The weekly fuzz run found `"\u{61c};"` (the Arabic letter mark) while its
/// oracle still believed only control characters are escaped. The escaper also
/// hides the marks that reorder text and the zero-width characters, and each of
/// them has to come out as an escape, never as the character itself.
#[test]
fn sanitize_name_escapes_the_bidirectional_and_zero_width_characters() {
	for c in [
		'\u{61c}', '\u{200b}', '\u{200f}', '\u{202e}', '\u{2066}', '\u{feff}',
	] {
		let text = format!("web{c}evil");
		let out = super::sanitize_name(&text);
		assert!(
			!out.contains(c),
			"U+{:04X} survived sanitize_name: {out:?}",
			c as u32
		);
		assert!(
			matches!(out, std::borrow::Cow::Owned(_)),
			"{text:?} was borrowed"
		);
	}
}

#[test]
fn invalid_prints_without_the_unsupported_feature_label() {
	// `Unsupported` is for compose features podup lacks and says so; what the
	// user wrote wrongly is `Invalid`, printed as it is.
	assert_eq!(
		ComposeError::Invalid("project name \"X\" is bad".into()).to_string(),
		"project name \"X\" is bad"
	);
	assert!(ComposeError::Unsupported("u".into())
		.to_string()
		.starts_with("unsupported feature: "));
}

#[test]
fn sidecar_not_started_shows_the_tail_escaped_on_one_line_and_the_hint_on_its_own() {
	let err = ComposeError::SidecarNotStarted {
		container: "proj-web-ingress".into(),
		reason: "it is exited (exit code 2)".into(),
		tail: vec!["boom\nfake check".into()],
		hint: "the policy file named by x-podup-ingress".into(),
	};
	assert_eq!(
		err.to_string(),
		"proj-web-ingress did not start: it is exited (exit code 2)\n  | boom\\nfake check\n  check the policy file named by x-podup-ingress"
	);
}

#[test]
fn sidecar_not_ready_pins_the_bound_in_seconds() {
	let err = ComposeError::SidecarNotReady {
		container: "proj-web-egress".into(),
		seconds: 10,
	};
	assert_eq!(
		err.to_string(),
		"proj-web-egress did not become ready in 10 s"
	);
}

#[test]
fn a_top_level_scalar_where_a_mapping_is_expected_is_named_without_a_leading_colon() {
	let message = crate::compose::parse_str("hello")
		.expect_err("a scalar is not a compose file")
		.to_string();
	// A root scalar has no key path, so the message names no place.
	assert_eq!(message, "failed to parse compose file: expected a mapping");
	assert!(!message.starts_with(": "), "{message:?}");
	assert!(!message.contains(": : "), "{message:?}");
}
