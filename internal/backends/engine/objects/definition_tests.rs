//! A volume or network that `up` reuses is compared with the compose file: each
//! setting that differs is named in a warning, and the object is kept as it is.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use crate::engine::fake_podman;
use crate::engine::Engine;

/// The log lines of whatever runs on this thread until the guard is dropped.
struct Logs {
	bytes: Arc<Mutex<Vec<u8>>>,
	_guard: tracing::subscriber::DefaultGuard,
}

impl Logs {
	fn start() -> Self {
		let bytes = Arc::new(Mutex::new(Vec::new()));
		let subscriber = crate::ui::log::capture(bytes.clone());
		Self {
			bytes,
			_guard: tracing::subscriber::set_default(subscriber),
		}
	}

	fn text(&self) -> String {
		String::from_utf8(self.bytes.lock().unwrap().clone()).unwrap()
	}
}

fn engine(fake: &fake_podman::FakePodman) -> Engine {
	Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
}

/// The volume `shared` as the engine holds it: owned by this project, with
/// the NFS-style options it was created with.
const VOLUME_LIVE: &str = r#"{"Name":"shared","Driver":"local","Labels":{"podup.project":"proj"},"Options":{"type":"none","o":"bind","device":"/srv/old"}}"#;

/// A daemon where `shared` already exists and is answered with `live`.
fn reused_volume_daemon(live: &'static str) -> fake_podman::FakePodman {
	fake_podman::start(move |method, target| {
		if method == "POST" && target.ends_with("/volumes/create") {
			(500, r#"{"message":"volume already exists"}"#.to_string())
		} else if method == "GET" && target.ends_with("/volumes/shared/json") {
			(200, live.to_string())
		} else {
			(404, r#"{"message":"not used"}"#.to_string())
		}
	})
}

/// A compose file whose volume `data` is named `shared` and bind-mounts `device`.
fn volume_file(device: &str) -> crate::compose::types::ComposeFile {
	crate::parse_str(&format!(
		"services: {{}}\nvolumes:\n  data:\n    name: shared\n    driver_opts:\n      type: none\n      o: bind\n      device: {device}\n"
	))
	.unwrap()
}

#[tokio::test]
async fn a_reused_volume_reports_a_changed_driver_option_and_is_kept() {
	let fake = reused_volume_daemon(VOLUME_LIVE);
	let logs = Logs::start();
	engine(&fake)
		.create_volumes(&volume_file("/srv/new"))
		.await
		.expect("a reused volume is kept, not refused");
	let text = logs.text();
	assert!(
		text.contains("driver_opts.device differs between the compose file and the engine"),
		"{text}"
	);
	assert!(!text.contains("/srv/new"), "{text}");
	assert!(!text.contains("/srv/old"), "{text}");
	assert!(text.contains("podman volume rm shared"), "{text}");
	let seen = fake.requests.lock().unwrap();
	assert!(!seen.iter().any(|r| r.starts_with("DELETE")), "{seen:?}");
}

/// The volume `shared` as the engine holds it: a CIFS mount whose `o` option
/// carries a password, and whose `uid` differs from the file's.
const CIFS_LIVE: &str = r#"{"Name":"shared","Driver":"local","Labels":{"podup.project":"proj"},"Options":{"type":"cifs","o":"username=alice,password=REDACTED_PLACEHOLDER,uid=1001","device":"//files/share"}}"#;

#[tokio::test]
async fn a_reused_cifs_volume_names_a_differing_option_without_its_value() {
	let fake = reused_volume_daemon(CIFS_LIVE);
	let logs = Logs::start();
	let file = crate::parse_str(
		"services: {}\nvolumes:\n  data:\n    name: shared\n    driver_opts:\n      type: cifs\n      o: \"username=alice,password=REDACTED_PLACEHOLDER,uid=1000\"\n      device: //files/share\n",
	)
	.unwrap();
	engine(&fake)
		.create_volumes(&file)
		.await
		.expect("a reused volume is kept, not refused");
	let text = logs.text();
	assert!(
		text.contains("driver_opts.o differs between the compose file and the engine"),
		"{text}"
	);
	assert!(!text.contains("REDACTED_PLACEHOLDER"), "{text}");
	assert!(!text.contains("password"), "{text}");
	assert!(!text.contains("uid="), "{text}");
	let seen = fake.requests.lock().unwrap();
	assert!(!seen.iter().any(|r| r.starts_with("DELETE")), "{seen:?}");
}

#[tokio::test]
async fn a_reused_volume_label_that_differs_is_named_by_its_key_only() {
	let fake = reused_volume_daemon(
		r#"{"Name":"shared","Driver":"local","Labels":{"podup.project":"proj","team":"dev-value"},"Options":{}}"#,
	);
	let logs = Logs::start();
	let file = crate::parse_str(
		"services: {}\nvolumes:\n  data:\n    name: shared\n    labels:\n      team: ops-value\n",
	)
	.unwrap();
	engine(&fake)
		.create_volumes(&file)
		.await
		.expect("a reused volume is kept, not refused");
	let text = logs.text();
	assert!(
		text.contains("labels.team differs between the compose file and the engine"),
		"{text}"
	);
	assert!(!text.contains("ops-value"), "{text}");
	assert!(!text.contains("dev-value"), "{text}");
}

#[tokio::test]
async fn a_reused_volume_driver_that_differs_still_names_both_values() {
	let fake = reused_volume_daemon(VOLUME_LIVE);
	let logs = Logs::start();
	let file =
		crate::parse_str("services: {}\nvolumes:\n  data:\n    name: shared\n    driver: nfs\n")
			.unwrap();
	engine(&fake)
		.create_volumes(&file)
		.await
		.expect("a reused volume is kept, not refused");
	let text = logs.text();
	assert!(
		text.contains("driver is \"nfs\" in the compose file and \"local\" in the engine"),
		"{text}"
	);
}

#[tokio::test]
async fn a_reused_volume_with_the_declared_options_says_nothing() {
	let fake = reused_volume_daemon(VOLUME_LIVE);
	let logs = Logs::start();
	engine(&fake)
		.create_volumes(&volume_file("/srv/old"))
		.await
		.expect("a reused volume with the same options is kept");
	let text = logs.text();
	assert!(!text.contains("differ from the compose file"), "{text}");
}

/// The network `shared-def` as the file declares it: internal false, IPv6 on,
/// an MTU and a subnet.
fn network_file(internal: bool) -> crate::compose::types::ComposeFile {
	crate::parse_str(&format!(
		"services: {{}}\nnetworks:\n  n1:\n    name: shared-def\n    internal: {internal}\n    enable_ipv6: true\n    driver_opts:\n      mtu: \"1500\"\n    ipam:\n      config:\n        - subnet: 172.28.0.0/16\n"
	))
	.unwrap()
}

/// A daemon where `shared-def` already exists and is answered with `live`.
fn reused_network_daemon(live: &'static str) -> fake_podman::FakePodman {
	fake_podman::start(move |method, target| {
		if method == "POST" && target.ends_with("/networks/create") {
			(409, r#"{"message":"network already exists"}"#.to_string())
		} else if method == "GET" && target.ends_with("/networks/shared-def/json") {
			(200, live.to_string())
		} else {
			(404, r#"{"message":"not used"}"#.to_string())
		}
	})
}

#[tokio::test]
async fn a_reused_network_reports_each_changed_setting_and_is_kept() {
	let fake = reused_network_daemon(
		r#"{"name":"shared-def","driver":"bridge","internal":true,"ipv6_enabled":false,"labels":{"podup.project":"proj"},"options":{"mtu":"1400"},"subnets":[{"subnet":"10.89.0.0/24","gateway":"10.89.0.1"}]}"#,
	);
	let logs = Logs::start();
	engine(&fake)
		.create_networks(&network_file(false))
		.await
		.expect("a reused network is kept, not refused");
	let text = logs.text();
	for expected in [
		"driver_opts.mtu differs between the compose file and the engine",
		"enable_ipv6 is true in the compose file and false in the engine",
		"subnet \"172.28.0.0/16\" is in the compose file and not in the engine",
		"internal is false in the compose file and true in the engine",
		"podup down",
	] {
		assert!(text.contains(expected), "missing {expected:?} in: {text}");
	}
	let seen = fake.requests.lock().unwrap();
	assert!(!seen.iter().any(|r| r.starts_with("DELETE")), "{seen:?}");
}

#[tokio::test]
async fn a_reused_network_with_the_declared_settings_says_nothing() {
	// The isolate option is not in the file, so the engine's own is not compared.
	let fake = reused_network_daemon(
		r#"{"name":"shared-def","driver":"bridge","internal":false,"ipv6_enabled":true,"labels":{"podup.project":"proj"},"options":{"mtu":"1500","isolate":"true"},"subnets":[{"subnet":"172.28.0.0/16","gateway":"172.28.0.1"}]}"#,
	);
	let logs = Logs::start();
	engine(&fake)
		.create_networks(&network_file(false))
		.await
		.expect("a reused network with the declared settings is kept");
	let text = logs.text();
	assert!(!text.contains("differ from the compose file"), "{text}");
}

#[tokio::test]
async fn a_setting_the_engine_does_not_report_is_not_compared() {
	let file = crate::parse_str(
		"services: {}\nnetworks:\n  n1:\n    name: shared-def\n    enable_ipv6: true\n",
	)
	.unwrap();
	let fake = reused_network_daemon(r#"{"name":"shared-def","labels":{"podup.project":"proj"}}"#);
	let logs = Logs::start();
	engine(&fake)
		.create_networks(&file)
		.await
		.expect("a reused network the engine describes sparsely is kept");
	let text = logs.text();
	assert!(!text.contains("differ from the compose file"), "{text}");
}

/// A daemon where the object at `read` already exists and is created again
/// with `create_status`. The first read answers `live`, the owner check; every
/// later read fails with a server error, as the comparison's read would.
fn daemon_failing_after_first_read(
	create: &'static str,
	read: &'static str,
	create_status: u16,
	live: &'static str,
) -> fake_podman::FakePodman {
	let reads = AtomicUsize::new(0);
	fake_podman::start(move |method, target| {
		if method == "POST" && target.ends_with(create) {
			(create_status, r#"{"message":"already exists"}"#.to_string())
		} else if method == "GET" && target.ends_with(read) {
			if reads.fetch_add(1, Ordering::SeqCst) == 0 {
				(200, live.to_string())
			} else {
				(500, r#"{"message":"unavailable"}"#.to_string())
			}
		} else {
			(404, r#"{"message":"not used"}"#.to_string())
		}
	})
}

#[tokio::test]
async fn a_reused_volume_whose_settings_cannot_be_read_is_kept() {
	let fake = daemon_failing_after_first_read(
		"/volumes/create",
		"/volumes/shared/json",
		500,
		VOLUME_LIVE,
	);
	let logs = Logs::start();
	engine(&fake)
		.create_volumes(&volume_file("/srv/old"))
		.await
		.expect("a reused volume whose record cannot be read is still kept");
	let text = logs.text();
	assert!(
		text.contains("volume 'shared' already exists, but its settings could not be read"),
		"{text}"
	);
	let seen = fake.requests.lock().unwrap();
	assert!(!seen.iter().any(|r| r.starts_with("DELETE")), "{seen:?}");
}

#[tokio::test]
async fn a_reused_network_whose_settings_cannot_be_read_is_kept() {
	let fake = daemon_failing_after_first_read(
		"/networks/create",
		"/networks/shared-def/json",
		409,
		r#"{"name":"shared-def","labels":{"podup.project":"proj"}}"#,
	);
	let logs = Logs::start();
	engine(&fake)
		.create_networks(&network_file(false))
		.await
		.expect("a reused network whose record cannot be read is still kept");
	let text = logs.text();
	assert!(
		text.contains("network 'shared-def' already exists, but its settings could not be read"),
		"{text}"
	);
}

#[tokio::test]
async fn a_reused_network_declared_in_another_spelling_of_its_subnets_says_nothing() {
	// The engine reports the subnets in canonical form: lowercase IPv6, and the
	// network address with its host bits cleared.
	let file = crate::parse_str(
		"services: {}\nnetworks:\n  n1:\n    name: shared-def\n    ipam:\n      config:\n        - subnet: fd00:DB8::/64\n          gateway: FD00:DB8::1\n        - subnet: 172.28.0.5/16\n          gateway: 172.28.0.5\n",
	)
	.unwrap();
	let fake = reused_network_daemon(
		r#"{"name":"shared-def","labels":{"podup.project":"proj"},"subnets":[{"subnet":"fd00:db8::/64","gateway":"fd00:db8::1"},{"subnet":"172.28.0.0/16","gateway":"172.28.0.5"}]}"#,
	);
	let logs = Logs::start();
	engine(&fake)
		.create_networks(&file)
		.await
		.expect("a reused network with the same subnets in another spelling is kept");
	let text = logs.text();
	assert!(!text.contains("differ from the compose file"), "{text}");
}

#[tokio::test]
async fn a_reused_network_reports_a_gateway_that_differs() {
	let file = crate::parse_str(
		"services: {}\nnetworks:\n  n1:\n    name: shared-def\n    ipam:\n      config:\n        - subnet: 172.28.0.0/16\n          gateway: 172.28.0.1\n",
	)
	.unwrap();
	let fake = reused_network_daemon(
		r#"{"name":"shared-def","labels":{"podup.project":"proj"},"subnets":[{"subnet":"172.28.0.0/16","gateway":"172.28.0.254"}]}"#,
	);
	let logs = Logs::start();
	engine(&fake)
		.create_networks(&file)
		.await
		.expect("a reused network with a different gateway is kept");
	let text = logs.text();
	assert!(
		text.contains(
			"gateway of subnet \"172.28.0.0/16\" is \"172.28.0.1\" in the compose file and \"172.28.0.254\" in the engine"
		),
		"{text}"
	);
}

#[tokio::test]
async fn a_reused_volume_label_the_engine_holds_as_a_number_differs() {
	let fake = reused_volume_daemon(
		r#"{"Name":"shared","Driver":"local","Labels":{"podup.project":"proj","team":1},"Options":{}}"#,
	);
	let logs = Logs::start();
	let file = crate::parse_str(
		"services: {}\nvolumes:\n  data:\n    name: shared\n    labels:\n      team: ops-value\n",
	)
	.unwrap();
	engine(&fake)
		.create_volumes(&file)
		.await
		.expect("a reused volume is kept, not refused");
	let text = logs.text();
	assert!(
		text.contains("labels.team differs between the compose file and the engine"),
		"{text}"
	);
	assert!(!text.contains("not in the engine"), "{text}");
}

/// `enable_ipv6: false` and `internal: false` against an engine that reports true
/// for both: each setting is named with both values, and the network is kept.
#[tokio::test]
async fn a_declared_false_that_the_engine_reports_true_is_named_with_both_values() {
	let file = crate::parse_str(
		"services: {}\nnetworks:\n  n1:\n    name: shared-def\n    enable_ipv6: false\n    internal: false\n",
	)
	.unwrap();
	let fake = reused_network_daemon(
		r#"{"name":"shared-def","internal":true,"ipv6_enabled":true,"labels":{"podup.project":"proj"}}"#,
	);
	let logs = Logs::start();
	engine(&fake)
		.create_networks(&file)
		.await
		.expect("a reused network is kept, not refused");
	let text = logs.text();
	for expected in [
		"enable_ipv6 is false in the compose file and true in the engine",
		"internal is false in the compose file and true in the engine",
	] {
		assert!(text.contains(expected), "missing {expected:?} in: {text}");
	}
	let seen = fake.requests.lock().unwrap();
	assert!(!seen.iter().any(|r| r.starts_with("DELETE")), "{seen:?}");
}

/// The volume `shared` as the engine holds it when it was created with no options.
const VOLUME_NO_OPTIONS: &str =
	r#"{"Name":"shared","Driver":"local","Labels":{"podup.project":"proj"}}"#;

/// The volume `shared` as the engine holds it: the options of a bind, without a device.
const VOLUME_OPTIONS_WITHOUT_DEVICE: &str = r#"{"Name":"shared","Driver":"local","Labels":{"podup.project":"proj"},"Options":{"type":"none","o":"bind"}}"#;

/// A reused volume the engine holds with no `Options` at all is compared key by key:
/// a declared option the engine does not hold is named as absent, without its value.
#[tokio::test]
async fn a_reused_volume_without_options_names_the_declared_option_as_absent() {
	let fake = reused_volume_daemon(VOLUME_NO_OPTIONS);
	let logs = Logs::start();
	engine(&fake)
		.create_volumes(&volume_file("/srv/new"))
		.await
		.expect("a reused volume is kept, not refused");
	let text = logs.text();
	assert!(
		text.contains("driver_opts.device is in the compose file and not in the engine"),
		"{text}"
	);
	assert!(!text.contains("/srv/new"), "{text}");
}

/// A declared option that the engine's options do not carry is named as absent, the
/// options it does carry are not, and nothing is named as differing.
#[tokio::test]
async fn a_declared_option_the_engine_options_lack_is_named_as_absent() {
	let fake = reused_volume_daemon(VOLUME_OPTIONS_WITHOUT_DEVICE);
	let logs = Logs::start();
	engine(&fake)
		.create_volumes(&volume_file("/srv/old"))
		.await
		.expect("a reused volume is kept, not refused");
	let text = logs.text();
	assert!(
		text.contains("driver_opts.device is in the compose file and not in the engine"),
		"{text}"
	);
	assert!(!text.contains("driver_opts.o differs"), "{text}");
	assert!(!text.contains("driver_opts.type differs"), "{text}");
}

/// A subnet declared with a gateway that the engine reports without one is not a
/// difference: there is no gateway to compare.
#[tokio::test]
async fn a_subnet_the_engine_reports_without_a_gateway_is_not_a_difference() {
	let file = crate::parse_str(
		"services: {}\nnetworks:\n  n1:\n    name: shared-def\n    ipam:\n      config:\n        - subnet: 172.28.0.0/16\n          gateway: 172.28.0.1\n",
	)
	.unwrap();
	let fake = reused_network_daemon(
		r#"{"name":"shared-def","labels":{"podup.project":"proj"},"subnets":[{"subnet":"172.28.0.0/16"}]}"#,
	);
	let logs = Logs::start();
	engine(&fake)
		.create_networks(&file)
		.await
		.expect("a reused network is kept, not refused");
	let text = logs.text();
	assert!(!text.contains("gateway"), "{text}");
	assert!(!text.contains("subnet"), "{text}");
}

/// A declared subnet whose prefix length differs from the engine's is not the same
/// subnet: it is named as absent from the engine.
#[tokio::test]
async fn a_subnet_with_another_prefix_length_is_named_as_absent_from_the_engine() {
	let file = crate::parse_str(
		"services: {}\nnetworks:\n  n1:\n    name: shared-def\n    ipam:\n      config:\n        - subnet: 172.28.0.0/16\n",
	)
	.unwrap();
	let fake = reused_network_daemon(
		r#"{"name":"shared-def","labels":{"podup.project":"proj"},"subnets":[{"subnet":"172.28.0.0/24"}]}"#,
	);
	let logs = Logs::start();
	engine(&fake)
		.create_networks(&file)
		.await
		.expect("a reused network is kept, not refused");
	let text = logs.text();
	assert!(
		text.contains("subnet \"172.28.0.0/16\" is in the compose file and not in the engine"),
		"{text}"
	);
}

/// A label key that holds an escape character is named escaped: the raw character
/// never reaches the warning.
#[tokio::test]
async fn a_label_key_with_an_escape_character_is_named_escaped() {
	let file = crate::parse_str(
		"services: {}\nvolumes:\n  data:\n    name: shared\n    labels:\n      \"team\\e[31m\": a\n",
	)
	.unwrap();
	let fake = reused_volume_daemon(
		r#"{"Name":"shared","Driver":"local","Labels":{"podup.project":"proj","team\u001b[31m":"other"}}"#,
	);
	let logs = Logs::start();
	engine(&fake)
		.create_volumes(&file)
		.await
		.expect("a reused volume is kept, not refused");
	let text = logs.text();
	let key = crate::error::sanitize_name("team\u{1b}[31m");
	assert!(text.contains(&*format!("labels.{key} differs")), "{text}");
	assert!(!text.contains('\u{1b}'), "{text:?}");
}
