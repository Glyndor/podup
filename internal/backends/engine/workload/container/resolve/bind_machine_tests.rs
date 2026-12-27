//! Only bind mounts are translated: a named volume keeps its source on every
//! platform, and a bind with no source is left as it is.
use super::*;

fn mount(mount_type: &str, source: Option<&str>) -> Mount {
	Mount {
		mount_type: mount_type.to_string(),
		source: source.map(str::to_string),
		destination: "/data".to_string(),
		..Default::default()
	}
}

#[test]
fn a_volume_keeps_its_source_on_every_platform() {
	let mut mounts = vec![mount("volume", Some("data"))];
	translate_bind_sources(&mut mounts, "web", &std::env::temp_dir()).unwrap();
	assert_eq!(mounts[0].source.as_deref(), Some("data"));
}

#[test]
fn a_bind_without_a_source_stays_without_one() {
	let mut mounts = vec![mount("bind", None)];
	translate_bind_sources(&mut mounts, "web", &std::env::temp_dir()).unwrap();
	assert_eq!(mounts[0].source, None);
}

#[test]
fn a_home_bind_is_refused_on_windows_when_the_home_folder_is_unknown() {
	let why = unknown_home_refusal("~/x", PathStyle::Windows).unwrap();
	assert!(why.contains("home folder is not known"));
	assert_eq!(unknown_home_refusal(r"C:\work\x", PathStyle::Windows), None);
	assert_eq!(unknown_home_refusal("~/x", PathStyle::Posix), None);
}
