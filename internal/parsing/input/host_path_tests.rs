use super::*;

const WIN: PathStyle = PathStyle::Windows;
const POSIX: PathStyle = PathStyle::Posix;

#[test]
fn plain_form_drops_the_verbatim_prefix_of_a_drive_path() {
	assert_eq!(plain_form(r"\\?\C:\work\app", WIN), r"C:\work\app");
	assert_eq!(plain_form(r"\\?\C:\work\app", POSIX), r"\\?\C:\work\app");
}

#[test]
fn plain_form_turns_a_verbatim_unc_path_into_a_share() {
	assert_eq!(
		plain_form(r"\\?\UNC\server\share\x", WIN),
		r"\\server\share\x"
	);
}

#[test]
fn plain_form_keeps_the_prefix_when_the_plain_path_would_be_too_long() {
	// 3 units of `C:\` and 130 folders of 2 units: 263 units, past the limit.
	let long = format!(r"C:\{}", "a\\".repeat(130));
	let verbatim = format!(r"\\?\{long}");
	assert_eq!(plain_form(&verbatim, WIN), verbatim);
	let short = format!(r"\\?\C:\{}", "a\\".repeat(20));
	assert_eq!(
		plain_form(&short, WIN),
		short.strip_prefix(r"\\?\").unwrap()
	);
}

#[test]
fn plain_form_keeps_the_prefix_for_a_reserved_device_name() {
	assert_eq!(plain_form(r"\\?\C:\work\CON", WIN), r"\\?\C:\work\CON");
	assert_eq!(
		plain_form(r"\\?\C:\work\nul.txt", WIN),
		r"\\?\C:\work\nul.txt"
	);
	assert_eq!(plain_form(r"\\?\C:\work\CONSOLE", WIN), r"C:\work\CONSOLE");
}

#[test]
fn plain_form_keeps_other_verbatim_forms_and_plain_text() {
	assert_eq!(
		plain_form(r"\\?\Volume{6f1d}\x", WIN),
		r"\\?\Volume{6f1d}\x"
	);
	assert_eq!(plain_form(r"C:\work", WIN), r"C:\work");
	assert_eq!(plain_form("/srv/app", POSIX), "/srv/app");
}

#[test]
fn is_drive_path_needs_a_letter_a_colon_and_a_separator() {
	assert!(is_drive_path(r"C:\work"));
	assert!(is_drive_path("c:/work"));
	assert!(!is_drive_path("C:"));
	assert!(!is_drive_path("C:work"));
	assert!(!is_drive_path(r"\\server\share"));
	assert!(!is_drive_path("/mnt/c"));
}

#[test]
fn volume_drive_len_reads_the_rows_of_the_table() {
	// Volume `v` on `/data`, and the drive-letter reading when it is absolute.
	assert_eq!(volume_drive_len("v:/data"), 0);
	assert_eq!(volume_drive_len("v:/data:ro"), 0);
	assert_eq!(volume_drive_len(r"C:\work:/data"), 2);
	assert_eq!(volume_drive_len("C:/work:/data"), 2);
	assert_eq!(volume_drive_len(r"C:\work:/data:ro"), 2);
	assert_eq!(volume_drive_len(r"C:\work"), 2);
}

#[test]
fn volume_drive_len_takes_a_one_letter_name_for_a_volume_on_every_platform() {
	// `c:/data` has one colon, so `c` is a volume, as on Linux.
	assert_eq!(volume_drive_len("c:/data"), 0);
	assert_eq!(
		volume_drive_len("c:/x:/y"),
		2,
		"an absolute destination makes it a drive"
	);
	assert_eq!(volume_drive_len("vol:/data"), 0);
}

#[test]
fn volume_drive_len_reads_the_verbatim_prefix() {
	assert_eq!(volume_drive_len(r"\\?\C:\work:/data"), 6);
	assert_eq!(volume_drive_len(r"\\?\Volume{1}:/data"), 0);
}

#[test]
fn machine_path_lowers_the_drive_and_turns_the_separators() {
	assert_eq!(
		machine_path(r"C:\work\app\html", WIN).unwrap(),
		"/mnt/c/work/app/html"
	);
	assert_eq!(machine_path("c:/work/app", WIN).unwrap(), "/mnt/c/work/app");
}

#[test]
fn machine_path_keeps_case_spaces_and_non_ascii() {
	assert_eq!(
		machine_path(r"D:\My Files\Año\x", WIN).unwrap(),
		"/mnt/d/My Files/Año/x"
	);
}

#[test]
fn machine_path_handles_the_drive_root_and_a_trailing_separator() {
	assert_eq!(machine_path(r"C:\", WIN).unwrap(), "/mnt/c");
	assert_eq!(
		machine_path(r"C:\work\app\", WIN).unwrap(),
		"/mnt/c/work/app"
	);
}

#[test]
fn machine_path_folds_dot_segments_and_strips_the_verbatim_prefix() {
	assert_eq!(
		machine_path(r"\\?\C:\work\.\a\..\b", WIN).unwrap(),
		"/mnt/c/work/b"
	);
}

#[test]
fn machine_path_passes_a_path_already_inside_the_machine() {
	assert_eq!(machine_path("/var/lib/x", WIN).unwrap(), "/var/lib/x");
	assert_eq!(machine_path("/var/lib/x", POSIX).unwrap(), "/var/lib/x");
}

#[test]
fn machine_path_refuses_a_network_share_with_the_reason() {
	let err = machine_path(r"\\server\share\x", WIN).unwrap_err();
	assert!(err.contains("network share"), "{err}");
	let err = machine_path(r"\\?\UNC\server\share", WIN).unwrap_err();
	assert!(err.contains("network share"), "{err}");
	assert!(machine_path("//server/share", WIN).is_err());
}

#[test]
fn machine_path_refuses_a_drive_relative_path_with_the_reason() {
	let err = machine_path("C:folder", WIN).unwrap_err();
	assert!(
		err.contains("relative to the current folder of drive C:"),
		"{err}"
	);
}

#[test]
fn machine_path_refuses_a_path_with_no_drive() {
	let err = machine_path(r"work\app", WIN).unwrap_err();
	assert!(err.contains("no drive letter"), "{err}");
}

#[test]
fn machine_path_is_the_identity_on_posix() {
	assert_eq!(machine_path("/mnt/c/x", POSIX).unwrap(), "/mnt/c/x");
	assert_eq!(machine_path(r"C:\x", POSIX).unwrap(), r"C:\x");
}

#[test]
fn host_of_machine_path_reads_the_drive_folders() {
	assert_eq!(
		host_of_machine_path("/mnt/c/work").as_deref(),
		Some(r"C:\work")
	);
	assert_eq!(host_of_machine_path("/mnt/C/x").as_deref(), Some(r"C:\x"));
	assert_eq!(host_of_machine_path("/mnt/c").as_deref(), Some(r"C:\"));
	assert_eq!(host_of_machine_path("/mnt/cd/x"), None);
	assert_eq!(host_of_machine_path("/var/lib"), None);
}

#[test]
fn windows_bind_source_joins_a_relative_path_to_the_base() {
	let base = r"C:\work\app";
	assert_eq!(
		windows_bind_source("./html", base, None),
		r"C:\work\app\html"
	);
	assert_eq!(
		windows_bind_source(r".\html", base, None),
		r"C:\work\app\html"
	);
	assert_eq!(
		windows_bind_source("../shared", base, None),
		r"C:\work\shared"
	);
	assert_eq!(windows_bind_source("data", base, None), r"C:\work\app\data");
}

#[test]
fn windows_bind_source_expands_home_and_keeps_drive_paths() {
	let home = Some(r"C:\Users\u");
	assert_eq!(
		windows_bind_source("~/x", r"C:\work", home),
		r"C:\Users\u\x"
	);
	assert_eq!(windows_bind_source("~", r"C:\work", home), r"C:\Users\u");
	assert_eq!(
		windows_bind_source(r"D:\data", r"C:\work", None),
		r"D:\data"
	);
}

#[test]
fn windows_bind_source_reads_a_mnt_path_as_the_drive_folder() {
	assert_eq!(
		windows_bind_source("/mnt/c/work/app/html", r"C:\other", None),
		r"C:\work\app\html"
	);
}

#[test]
fn windows_bind_source_leaves_machine_shares_and_drive_relative_paths_as_written() {
	assert_eq!(
		windows_bind_source("/var/lib/x", r"C:\work", None),
		"/var/lib/x"
	);
	assert_eq!(
		windows_bind_source("//server/share", r"C:\work", None),
		"//server/share"
	);
	assert_eq!(
		windows_bind_source(r"\\server\share", r"C:\work", None),
		r"\\server\share"
	);
	assert_eq!(
		windows_bind_source("C:folder", r"C:\work", None),
		"C:folder"
	);
}

#[test]
fn windows_bind_source_strips_the_verbatim_prefix_before_joining() {
	assert_eq!(
		windows_bind_source(r"\\?\C:\work\.\data", r"D:\other", None),
		r"C:\work\data"
	);
}

#[test]
fn is_host_path_is_every_resolved_path_on_posix_and_a_drive_path_on_windows() {
	assert!(is_host_path("/srv/app/data", POSIX));
	assert!(is_host_path(r"C:\work\app", WIN));
	assert!(is_host_path(r"\\?\C:\work\app", WIN));
	assert!(!is_host_path("/var/lib/x", WIN));
	assert!(!is_host_path(r"\\server\share", WIN));
}

#[test]
fn dockerfile_name_in_context_is_relative_with_forward_slashes() {
	let ctx = r"C:\work\app\ctx";
	assert_eq!(
		dockerfile_name_in_context(ctx, r"docker\Dockerfile").as_deref(),
		Some("docker/Dockerfile")
	);
	assert_eq!(
		dockerfile_name_in_context(ctx, r".\docker\Dockerfile").as_deref(),
		Some("docker/Dockerfile")
	);
	assert_eq!(
		dockerfile_name_in_context(ctx, r"docker\..\Dockerfile").as_deref(),
		Some("Dockerfile")
	);
	assert_eq!(
		dockerfile_name_in_context(ctx, r"C:\work\app\ctx\docker\Dockerfile").as_deref(),
		Some("docker/Dockerfile")
	);
	assert_eq!(
		dockerfile_name_in_context(ctx, r"c:\WORK\app\CTX\Dockerfile").as_deref(),
		Some("Dockerfile")
	);
}

#[test]
fn dockerfile_name_in_context_reports_a_dockerfile_outside_the_context() {
	let ctx = r"C:\work\app\ctx";
	assert_eq!(dockerfile_name_in_context(ctx, r"..\Dockerfile"), None);
	assert_eq!(
		dockerfile_name_in_context(ctx, r"C:\work\app\other\Dockerfile"),
		None
	);
	assert_eq!(
		dockerfile_name_in_context(ctx, r"C:\work\app\ctx2\Dockerfile"),
		None
	);
}

#[test]
fn shown_path_is_the_canonical_path_in_plain_form() {
	let dir = std::env::temp_dir();
	let canonical = dir.canonicalize().unwrap();
	let plain = plain_form(canonical.to_str().unwrap(), PathStyle::host());
	assert_eq!(shown_path(&dir), std::path::PathBuf::from(plain));
}

/// Production files that keep a direct `canonicalize` on purpose. Each one reads
/// or compares a path on disk, or keys a cache, and never shows or stores the
/// result; a path that is shown, stored or sent goes through `shown_path`.
const DIRECT_CANONICALIZE: [&str; 16] = [
	"backends/engine/host_files/copy/extract/destination.rs",
	"backends/engine/host_files/copy/pack/archive.rs",
	"backends/engine/host_files/copy/pack/linked_dir.rs",
	"backends/engine/host_files/watch/filtering/ignore_filter.rs",
	"backends/engine/host_files/watch/filtering/writeback.rs",
	"backends/engine/images/context/ignore_patterns.rs",
	"backends/engine/images/context/walk/opened/windows.rs",
	"backends/engine/objects/volume_mounts/mod.rs",
	"backends/quadlet/secrets_unit/real_link.rs",
	"command_line/audit/check_fns/host_escape/bind_scope.rs",
	"command_line/audit/check_fns/host_escape/host_paths.rs",
	"parsing/compose/merging/extends/resolution.rs",
	"parsing/compose/merging/include.rs",
	"parsing/compose/project_name.rs",
	"parsing/substitute/file_values.rs",
	// Replaces the running binary through its real path, which is never shown.
	// The error that names it goes through shown_text.
	"update/install/mod.rs",
];

#[test]
fn direct_canonicalize_stays_in_the_listed_files() {
	let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("internal");
	let mut found = Vec::new();
	collect_direct_canonicalize(&root, &root, &mut found);
	found.sort();
	let mut expected: Vec<String> = DIRECT_CANONICALIZE.iter().map(|f| f.to_string()).collect();
	expected.sort();
	assert_eq!(
		found, expected,
		"a new direct canonicalize call: use shown_path, or list the file in DIRECT_CANONICALIZE with its reason"
	);
}

/// Collect the production files under `dir` that call `canonicalize(` outside
/// a comment. Test files and test folders are skipped.
fn collect_direct_canonicalize(
	root: &std::path::Path,
	dir: &std::path::Path,
	found: &mut Vec<String>,
) {
	let Ok(entries) = std::fs::read_dir(dir) else {
		return;
	};
	for entry in entries.flatten() {
		let path = entry.path();
		let name = entry.file_name().to_string_lossy().into_owned();
		if path.is_dir() {
			if !name.ends_with("tests") {
				collect_direct_canonicalize(root, &path, found);
			}
			continue;
		}
		let is_production = path.extension().is_some_and(|e| e == "rs")
			&& !name.ends_with("_tests.rs")
			&& name != "tests.rs"
			&& name != "host_path.rs";
		if !is_production {
			continue;
		}
		let Ok(text) = std::fs::read_to_string(&path) else {
			continue;
		};
		let calls = text
			.lines()
			.any(|line| !line.trim_start().starts_with("//") && line.contains("canonicalize("));
		if calls {
			let relative = path.strip_prefix(root).unwrap_or(&path);
			found.push(relative.to_string_lossy().replace('\\', "/"));
		}
	}
}

#[test]
fn join_anchor_drops_the_dot_segments_on_windows_only() {
	assert_eq!(
		join_anchor(r"C:\work\app\sub", "./data", WIN),
		r"C:\work\app\sub\data"
	);
	assert_eq!(
		join_anchor(r"\\?\C:\work\app\sub", "./data", WIN),
		r"C:\work\app\sub\data"
	);
	assert_eq!(join_anchor(r"C:\a\b", "../x", WIN), r"C:\a\x");
	assert_eq!(join_anchor("/proj/sub", "./app", POSIX), "/proj/sub/./app");
	assert_eq!(join_anchor("/", "./app", POSIX), "/./app");
}

/// `C:folder` is relative to the current folder of drive C:, not to the included
/// file: it is kept as written and refused by `machine_path`, not glued on.
#[test]
fn join_anchor_keeps_a_drive_relative_source_as_written() {
	let joined = join_anchor(r"C:\app\sub", "C:folder", WIN);
	assert_eq!(joined, "C:folder");
	let err = machine_path(&joined, WIN).unwrap_err();
	assert!(err.contains(r"write it as C:\"), "got {err}");
}

#[test]
fn join_anchor_keeps_a_unc_base_as_it_is() {
	assert_eq!(
		join_anchor(r"\\server\share\sub", "./x", WIN),
		r"\\server\share\sub\x"
	);
}

/// A plain path of 259 UTF-16 units is written plain; one of 260 keeps the
/// verbatim prefix, since a plain path holds at most 259 before its terminator.
#[test]
fn plain_form_switches_at_the_259_and_260_unit_limit() {
	let plain259 = format!("C:\\{}", "a".repeat(256));
	assert_eq!(plain259.encode_utf16().count(), 259);
	assert_eq!(plain_form(&format!(r"\\?\{plain259}"), WIN), plain259);
	let plain260 = format!("C:\\{}", "a".repeat(257));
	assert_eq!(plain260.encode_utf16().count(), 260);
	assert_eq!(
		plain_form(&format!(r"\\?\{plain260}"), WIN),
		format!(r"\\?\{plain260}")
	);
}

/// A reserved device name with superscript digits (`COM¹`, `LPT²`) is reserved
/// as `COM1` is, so its verbatim form is kept.
#[test]
fn plain_form_keeps_the_prefix_for_a_superscript_device_name() {
	for name in ["COM\u{b9}", "lpt\u{b2}.txt", "COM\u{b3}"] {
		let verbatim = format!(r"\\?\C:\work\{name}");
		assert_eq!(plain_form(&verbatim, WIN), verbatim, "{name}");
	}
}

/// A source that is already absolute is returned as it is, so an anchor never
/// glues a drive or a share onto the folder it is joined to.
#[test]
fn join_anchor_keeps_an_absolute_source_as_it_is() {
	assert_eq!(join_anchor(r"C:\app", r"D:\data", WIN), r"D:\data");
	assert_eq!(
		join_anchor(r"C:\app", r"\\server\share\x", WIN),
		r"\\server\share\x"
	);
}

/// A relative source starting with `.` is read against the folder on Windows
/// and the drive folder comes first.
#[test]
fn windows_bind_source_joins_a_dot_relative_source_to_the_base() {
	assert_eq!(
		windows_bind_source(r".\data", r"C:\app", None),
		r"C:\app\data"
	);
	assert_eq!(
		windows_bind_source(r"~\data", r"C:\app", Some(r"C:\Users\u")),
		r"C:\Users\u\data"
	);
}

/// A UNC source is not a host path, so nothing is created for it.
#[test]
fn a_unc_source_is_not_a_host_path_so_nothing_is_created() {
	assert!(!is_host_path(r"\\server\share\x", WIN));
}

/// Issue #2818: the bind source a Windows user writes reaches the machine as
/// a `/mnt/<drive>` path, not as the Windows path itself. Pure on purpose, so
/// it runs on every platform with the style as a parameter.
#[test]
fn a_windows_bind_source_reaches_the_machine_as_a_mnt_path() {
	let base = r"C:\Users\me\app";
	let home = Some(r"C:\Users\me");
	let translate = |src: &str| machine_path(&windows_bind_source(src, base, home), WIN);
	assert_eq!(
		translate(r"C:\Users\me\app"),
		Ok("/mnt/c/Users/me/app".to_string())
	);
	assert_eq!(
		translate(r".\data"),
		Ok("/mnt/c/Users/me/app/data".to_string())
	);
	assert_eq!(translate(r"~\x"), Ok("/mnt/c/Users/me/x".to_string()));
	// A network share cannot be mounted by the machine: refused, with a reason,
	// before anything is sent to the engine.
	assert!(translate(r"\\server\share\x").is_err());
}

#[test]
fn dockerfile_name_in_context_reads_a_share_context() {
	assert_eq!(
		dockerfile_name_in_context(
			r"\\server\share\ctx",
			r"\\server\share\ctx\docker\Dockerfile"
		)
		.as_deref(),
		Some("docker/Dockerfile")
	);
	assert_eq!(
		dockerfile_name_in_context(r"\\server\share\ctx", r"\\server\share\ctx2\Dockerfile"),
		None
	);
}

#[test]
fn join_anchor_keeps_a_root_source_on_the_drive_as_written() {
	assert_eq!(join_anchor(r"C:\app", r"\data", WIN), r"\data");
}
