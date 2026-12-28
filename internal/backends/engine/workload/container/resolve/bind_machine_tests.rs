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

const DRIVE_MISSING: &str =
	"podman API error (HTTP 500): statfs /mnt/c/work/app/html: no such file or directory";

fn sources(list: &[&str]) -> Vec<String> {
	list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn a_missing_drive_folder_names_the_windows_and_machine_paths() {
	let got = missing_bind_sentence(
		DRIVE_MISSING,
		&sources(&["/mnt/c/work/app/html"]),
		PathStyle::Windows,
	)
	.unwrap();
	assert!(got.contains(r"C:\work\app\html"), "{got}");
	assert!(got.contains("/mnt/c/work/app/html"), "{got}");
	assert!(
		got.contains("the drive may not be mounted in the Podman machine"),
		"{got}"
	);
	assert!(got.contains("podman machine inspect"), "{got}");
}

#[test]
fn a_missing_machine_folder_says_it_was_looked_for_inside_the_machine() {
	let msg = "podman API error (HTTP 500): statfs /var/lib/app: no such file or directory";
	let got = missing_bind_sentence(msg, &sources(&["/var/lib/app"]), PathStyle::Windows).unwrap();
	assert!(got.contains("/var/lib/app"), "{got}");
	assert!(
		got.contains("inside the Podman machine, not on the Windows disk"),
		"{got}"
	);
}

#[test]
fn nothing_is_added_on_linux() {
	assert_eq!(
		missing_bind_sentence(
			DRIVE_MISSING,
			&sources(&["/mnt/c/work/app/html"]),
			PathStyle::Posix
		),
		None
	);
}

#[test]
fn a_path_that_is_not_one_of_this_services_sources_adds_nothing() {
	assert_eq!(
		missing_bind_sentence(DRIVE_MISSING, &sources(&["/other"]), PathStyle::Windows),
		None
	);
}

#[test]
fn an_error_of_another_kind_is_not_explained() {
	let msg = "podman API error (HTTP 409): volume already exists";
	assert_eq!(
		missing_bind_sentence(msg, &sources(&["/mnt/c/work"]), PathStyle::Windows),
		None
	);
	let err = PodmanError::Api {
		status: 409,
		message: msg.to_string(),
	};
	match explain_create_error(err, &sources(&["/mnt/c/work"]), PathStyle::Windows) {
		ComposeError::Podman(PodmanError::Api { status, message }) => {
			assert_eq!(status, 409);
			assert_eq!(message, msg);
		}
		other => panic!("unexpected {other:?}"),
	}
}

#[test]
fn a_missing_drive_keeps_the_status_and_adds_the_sentence() {
	let err = PodmanError::Api {
		status: 500,
		message: DRIVE_MISSING.to_string(),
	};
	match explain_create_error(err, &sources(&["/mnt/c/work/app/html"]), PathStyle::Windows) {
		ComposeError::Podman(PodmanError::Api { status, message }) => {
			assert_eq!(status, 500);
			assert!(message.starts_with(DRIVE_MISSING), "{message}");
			assert!(message.contains("drive may not be mounted"), "{message}");
		}
		other => panic!("unexpected {other:?}"),
	}
}

#[test]
fn a_missing_folder_above_the_source_is_not_explained() {
	let msg = "podman API error (HTTP 500): statfs /mnt/c/work/app: no such file or directory";
	assert_eq!(
		missing_bind_sentence(msg, &sources(&["/mnt/c/work/app/html"]), PathStyle::Windows),
		None
	);
}

#[test]
fn a_permission_error_is_not_explained() {
	let msg = "podman API error (HTTP 500): statfs /mnt/c/work/app/html: permission denied";
	assert_eq!(
		missing_bind_sentence(msg, &sources(&["/mnt/c/work/app/html"]), PathStyle::Windows),
		None
	);
}

#[test]
fn a_relative_source_is_not_explained() {
	let msg = "podman API error (HTTP 500): statfs html: no such file or directory";
	assert_eq!(
		missing_bind_sentence(msg, &sources(&["html"]), PathStyle::Windows),
		None
	);
}
