use super::*;

#[test]
fn a_climbing_machine_path_is_kept_as_written_and_refused_or_folded_by_its_drive() {
	let kept = windows_bind_source("/mnt/c/../x", r"C:\base", None);
	assert_eq!(kept, "/mnt/c/../x");
	assert_eq!(
		machine_path(&kept, PathStyle::Windows),
		Ok("/mnt/c/../x".to_string())
	);
	assert_eq!(
		windows_bind_source("/mnt/c/work/../x", r"C:\base", None),
		r"C:\x"
	);
}

#[test]
fn a_volume_or_globalroot_verbatim_path_is_kept_and_refused_by_name() {
	let volume = r"\\?\Volume{6f1d}\x";
	assert_eq!(windows_bind_source(volume, r"C:\work", None), volume);
	let refused = machine_path(volume, PathStyle::Windows);
	assert!(refused.unwrap_err().contains(volume));
	let global = r"\\?\GLOBALROOT\Device\HarddiskVolume1\x";
	assert_eq!(windows_bind_source(global, r"C:\work", None), global);
	assert!(machine_path(global, PathStyle::Windows)
		.unwrap_err()
		.contains(global));
}

#[test]
fn a_home_path_without_a_known_home_is_returned_as_written() {
	assert_eq!(windows_bind_source("~/x", r"C:\work", None), "~/x");
	assert_eq!(windows_bind_source("~", r"C:\work", None), "~");
}

#[test]
fn a_dockerfile_matches_its_context_ignoring_case_by_parts() {
	let context = r"C:\Año\ctx";
	let dockerfile = r"c:\AÑO\ctx\Dockerfile";
	assert_eq!(
		dockerfile_name_in_context(context, dockerfile).as_deref(),
		Some("Dockerfile")
	);
	assert_eq!(
		dockerfile_name_in_context(context, r"C:\Año\other\Dockerfile"),
		None
	);
}

#[test]
fn a_verbatim_path_of_260_units_keeps_its_prefix() {
	// 128 astral characters (2 units each) and 4 BMP characters: 260 units, 132 chars.
	let plain = format!(r"C:\{}a", "😀".repeat(128));
	assert_eq!(plain.encode_utf16().count(), 260);
	assert_eq!(plain.chars().count(), 132);
	let verbatim = format!(r"\\?\{plain}");
	assert_eq!(plain_form(&verbatim, PathStyle::Windows), verbatim);
}

/// No `/`, `.` or `..` segment comes from the source.
fn assert_no_source_segments(path: &str) {
	assert!(!path.contains('/'), "{path}");
	assert!(!path.split('\\').any(|s| s == "." || s == ".."), "{path}");
}

#[test]
fn a_relative_bind_under_a_short_verbatim_base_is_glued_plainly() {
	let base = r"\\?\C:\app";
	assert_eq!(windows_bind_source("./own", base, None), r"C:\app\own");
	assert_eq!(
		windows_bind_source("own/sub", base, None),
		r"C:\app\own\sub"
	);
	assert_eq!(windows_bind_source("../x", base, None), r"C:\x");
	assert_eq!(windows_bind_source("../../x", base, None), r"C:\x");
}

#[test]
fn a_relative_bind_under_a_verbatim_base_that_stays_verbatim_is_resolved_by_hand() {
	let long = format!(r"\\?\C:\{}", "a".repeat(260));
	let own = windows_bind_source("./own", &long, None);
	assert_eq!(own, format!(r"{long}\own"));
	assert_no_source_segments(&own);
	let up = windows_bind_source("../x", &long, None);
	assert_eq!(up, r"\\?\C:\x");
	assert_no_source_segments(&up);
	let reserved = windows_bind_source("./own", r"\\?\C:\aux", None);
	assert_eq!(reserved, r"\\?\C:\aux\own");
	assert_no_source_segments(&reserved);
	let reserved_up = windows_bind_source("../x", r"\\?\C:\aux", None);
	assert_eq!(reserved_up, r"\\?\C:\x");
	assert_no_source_segments(&reserved_up);
}

#[test]
fn join_anchor_glues_a_relative_source_the_same_way_under_a_verbatim_base() {
	let win = PathStyle::Windows;
	assert_eq!(join_anchor(r"\\?\C:\app", "./own", win), r"C:\app\own");
	assert_eq!(join_anchor(r"\\?\C:\app", "../../x", win), r"C:\x");
	let long = format!(r"\\?\C:\{}", "a".repeat(260));
	let own = join_anchor(&long, "./own", win);
	assert_eq!(own, format!(r"{long}\own"));
	assert_no_source_segments(&own);
	let up = join_anchor(&long, "../x", win);
	assert_eq!(up, r"\\?\C:\x");
	assert_no_source_segments(&up);
}

#[test]
fn an_absolute_verbatim_drive_source_that_is_long_before_its_dots_is_folded_to_its_plain_form() {
	let src = format!(r"\\?\C:\{}\..\data", "a".repeat(260));
	assert_eq!(
		join_anchor(r"C:\base", &src, PathStyle::Windows),
		r"C:\data"
	);
	let plain = format!(r"C:\{}\..\data", "a".repeat(260));
	assert_eq!(
		join_anchor(r"C:\base", &plain, PathStyle::Windows),
		r"C:\data"
	);
}

#[test]
fn an_absolute_long_unc_source_is_folded_and_keeps_its_share() {
	let src = format!(r"\\server\share\{}\..\x", "a".repeat(260));
	assert_eq!(
		join_anchor(r"C:\base", &src, PathStyle::Windows),
		r"\\server\share\x"
	);
	let verbatim = format!(r"\\?\UNC\server\share\{}\..\x", "a".repeat(260));
	assert_eq!(
		join_anchor(r"C:\base", &verbatim, PathStyle::Windows),
		r"\\server\share\x"
	);
}

#[test]
fn an_absolute_verbatim_unc_source_that_stays_long_keeps_its_share_verbatim() {
	let src = format!(
		r"\\?\UNC\server\share\{}\..\{}",
		"a".repeat(260),
		"b".repeat(260)
	);
	assert_eq!(
		join_anchor(r"C:\base", &src, PathStyle::Windows),
		format!(r"\\?\UNC\server\share\{}", "b".repeat(260))
	);
}

#[test]
fn a_relative_bind_climbing_out_of_a_long_verbatim_unc_base_stops_at_its_share() {
	let base = format!(r"\\?\UNC\server\share\{}", "a".repeat(260));
	let up = windows_bind_source("../../../x", &base, None);
	assert_eq!(up, r"\\?\UNC\server\share\x");
	assert_no_source_segments(&up);
}

#[test]
fn a_verbatim_path_naming_a_reserved_device_stays_verbatim() {
	assert_eq!(
		plain_form(r"\\?\C:\work\COM0", PathStyle::Windows),
		r"\\?\C:\work\COM0"
	);
	assert_eq!(
		plain_form(r"\\?\C:\work\LPT0", PathStyle::Windows),
		r"\\?\C:\work\LPT0"
	);
}

#[test]
fn a_volume_or_globalroot_verbatim_path_is_not_a_host_path() {
	assert!(!is_host_path(r"\\?\Volume{6f1d}\x", PathStyle::Windows));
	assert!(!is_host_path(
		r"\\?\GLOBALROOT\Device\HarddiskVolume1\x",
		PathStyle::Windows
	));
}

#[test]
fn a_volume_verbatim_source_is_kept_as_written_when_joined_to_a_drive_directory() {
	assert_eq!(
		join_anchor(r"C:\app", r"\\?\Volume{1}\x", PathStyle::Windows),
		r"\\?\Volume{1}\x"
	);
}

#[test]
fn a_drive_relative_entry_has_a_two_unit_drive_prefix() {
	assert_eq!(volume_drive_len("C:work:/data"), 2);
}

#[test]
fn a_path_that_does_not_exist_is_shown_as_it_was_given() {
	let dir = tempfile::tempdir().unwrap();
	let missing = dir.path().join("no-such-entry");
	assert_eq!(shown_path(&missing), missing);
}

#[test]
fn a_drive_root_context_finds_a_dockerfile_at_its_root_only() {
	assert_eq!(
		dockerfile_name_in_context(r"C:\", "Dockerfile").as_deref(),
		Some("Dockerfile")
	);
	assert_eq!(dockerfile_name_in_context(r"C:\ctx", r"C:\ctx"), None);
}

#[test]
fn a_machine_mount_without_a_drive_letter_is_not_a_host_path() {
	assert_eq!(host_of_machine_path("/mnt/"), None);
	assert_eq!(host_of_machine_path("/mnt"), None);
}
