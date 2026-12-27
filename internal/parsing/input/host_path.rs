//! Path text for what podup shows, stores and sends, and the drive-letter rule
//! of short-form volume entries.
//!
//! Every rule here is a pure function over text. The platform is a parameter:
//! [`PathStyle::Windows`] runs the Windows rules on any host, so their tests run
//! on Linux too. Only the callers that read the real host pick a style with
//! [`PathStyle::host`].

/// The path rules a text is read by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathStyle {
	/// Drive letters, `\` and `/` as separators, and the `\\?\` verbatim prefix.
	Windows,
	/// Linux and macOS: `/` separates, and every other character is ordinary.
	Posix,
}

impl PathStyle {
	/// The style of the platform podup runs on.
	pub(crate) fn host() -> Self {
		if cfg!(windows) {
			Self::Windows
		} else {
			Self::Posix
		}
	}
}

/// Length, in UTF-16 units, from which a Windows path needs the `\\?\` prefix:
/// a plain path holds at most 259 units before its terminator.
const PLAIN_PATH_LIMIT: usize = 260;

/// Whether `text` starts with a drive letter and a separator (`C:\`, `c:/`).
///
/// A Linux path cannot start like this, so the answer is the same on every
/// platform.
pub(crate) fn is_drive_path(text: &str) -> bool {
	let b = text.as_bytes();
	b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'\\' | b'/')
}

/// Whether `text` starts with a drive letter and its colon (`C:`), with or
/// without a separator after it. Used on the source of a volume entry that
/// the drive rule of [`volume_drive_len`] has already split.
pub(crate) fn has_drive_letter(text: &str) -> bool {
	let b = text.as_bytes();
	b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

/// Whether `text` is a UNC path, `\\server\share` or `//server/share`.
fn is_unc(text: &str) -> bool {
	text.starts_with(r"\\") || text.starts_with("//")
}

/// Whether a plain Windows path names a reserved device in one of its parts.
fn has_reserved_name(plain: &str) -> bool {
	plain
		.split(['\\', '/'])
		.any(|part| is_device_name(part.split('.').next().unwrap_or(part)))
}

/// `CON`, `PRN`, `AUX`, `NUL`, `COM0`-`COM9` and `LPT0`-`LPT9`, in any case: the
/// device names Windows reserves in every folder. `stem` is a name without its
/// extension. The one rule both the path text and the archive name check use.
pub(crate) fn is_device_name(stem: &str) -> bool {
	let upper = stem.to_uppercase();
	match upper.as_str() {
		"CON" | "PRN" | "AUX" | "NUL" => true,
		_ => {
			let digits = upper
				.strip_prefix("COM")
				.or_else(|| upper.strip_prefix("LPT"));
			matches!(digits, Some(d) if is_one_device_digit(d))
		}
	}
}

/// Whether `text` is one digit a device name takes: `0` to `9`, or the
/// superscript `¹`, `²` or `³` that Windows also reserves.
fn is_one_device_digit(text: &str) -> bool {
	let mut chars = text.chars();
	matches!(
		(chars.next(), chars.next()),
		(Some(c), None) if c.is_ascii_digit() || matches!(c, '\u{b9}' | '\u{b2}' | '\u{b3}')
	)
}

/// The plain form of a path that `std::fs::canonicalize` returned.
///
/// On Windows `\\?\C:\work` becomes `C:\work`, and `\\?\UNC\server\share\x`
/// becomes `\\server\share\x`. The verbatim form stays when the plain one would
/// be [`PLAIN_PATH_LIMIT`] units or longer, or names a reserved device: only the
/// prefixed form reaches such a path. Any other text, and every path on Posix,
/// is returned unchanged.
pub(crate) fn plain_form(path: &str, style: PathStyle) -> String {
	if style == PathStyle::Posix {
		return path.to_string();
	}
	let plain = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
		format!(r"\\{unc}")
	} else if let Some(drive) = path.strip_prefix(r"\\?\") {
		if !is_drive_path(drive) {
			return path.to_string();
		}
		drive.to_string()
	} else {
		return path.to_string();
	};
	if plain.encode_utf16().count() >= PLAIN_PATH_LIMIT || has_reserved_name(&plain) {
		path.to_string()
	} else {
		plain
	}
}

/// The length of the drive prefix that opens a short-form volume entry (`C:` or
/// `\\?\C:`), or 0 when the entry starts with no drive.
///
/// The answer is the same on every platform, so `c:/data` is volume `c` on
/// Linux too. A letter and a colon are a drive only when the rest of the entry
/// reads as one:
/// - a backslash after the colon always means a drive: `C:\work:/data`;
/// - otherwise the letter is a drive only when a second colon follows and the
///   destination after it is absolute: `C:/work:/data` is a drive, while
///   `v:/data` and `v:/data:ro` are volume `v`.
pub(crate) fn volume_drive_len(entry: &str) -> usize {
	let (verbatim, body) = match entry.strip_prefix(r"\\?\") {
		Some(rest) => (4, rest),
		None => (0, entry),
	};
	if !has_drive_letter(body) {
		return 0;
	}
	let drive = verbatim + 2;
	let after = &body[2..];
	if after.starts_with('\\') {
		return drive;
	}
	let Some(sep) = after.find(':') else {
		return 0;
	};
	let destination = after[sep + 1..].split(':').next().unwrap_or("");
	if destination.starts_with('/') {
		drive
	} else {
		0
	}
}

/// `src` joined to the folder `dir` of an included or extended file. On Windows
/// the separator is `\\` and the `.` segments are dropped, so `./data` in
/// `C:\app\sub` is `C:\app\sub\data`. On Posix the text is joined as it
/// always was, `./` kept.
pub(crate) fn join_anchor(dir: &str, src: &str, style: PathStyle) -> String {
	match style {
		PathStyle::Posix => format!("{}/{src}", dir.trim_end_matches('/')),
		PathStyle::Windows if is_drive_path(src) || src.starts_with(['\\', '/']) => {
			// An absolute source is not anchored: joining it would glue a drive or a
			// share onto the folder.
			fold_absolute(src)
		}
		// `C:folder` is relative to the current folder of drive C:, not to `dir`:
		// it is kept as written, so `machine_path` can refuse it.
		PathStyle::Windows if has_drive_letter(src) => src.to_string(),
		PathStyle::Windows => glue_windows(dir, src),
	}
}

/// An absolute Windows source folded to its plain form. The `\\?\` prefix
/// is only kept when the folded path is still [`PLAIN_PATH_LIMIT`] units or
/// longer, or names a reserved device, so `\\?\C:\{260 a}\..\data` folds to
/// `C:\data` and a long verbatim share keeps its prefix.
fn fold_absolute(src: &str) -> String {
	let plain = plain_form(src, PathStyle::Windows);
	let (verbatim, text) = if let Some(unc) = plain.strip_prefix(r"\\?\UNC\") {
		(true, format!(r"\\{unc}"))
	} else if let Some(rest) = plain.strip_prefix(r"\\?\") {
		(true, rest.to_string())
	} else {
		(false, plain.clone())
	};
	if !(is_drive_path(&text) || is_unc(&text) || text.starts_with(['\\', '/'])) {
		return src.to_string();
	}
	let folded = fold_windows(&text);
	if !verbatim
		|| (folded.encode_utf16().count() < PLAIN_PATH_LIMIT && !has_reserved_name(&folded))
	{
		return folded;
	}
	if is_unc(&folded) {
		format!(r"\\?\UNC\{}", &folded[2..])
	} else if is_drive_path(&folded) {
		format!(r"\\?\{folded}")
	} else {
		folded
	}
}

/// Normalise a Windows path text: the drive or root kept, `\` and `/` as the
/// separator, `.` dropped and `..` folded away. Expects a plain path.
fn fold_windows(path: &str) -> String {
	// A verbatim path is kept as it is: its `\\?\` prefix is not a share.
	if path.starts_with(r"\\?\") {
		return path.to_string();
	}
	let unc = is_unc(path);
	let (root, rest) = if unc {
		match unc_root(path) {
			Some(split) => split,
			None => return path.to_string(),
		}
	} else if is_drive_path(path) {
		(format!("{}:\\", &path[..1]), &path[3..])
	} else if let Some(rest) = path.strip_prefix(['\\', '/']) {
		("\\".to_string(), rest)
	} else {
		(String::new(), path)
	};
	let mut parts: Vec<&str> = Vec::new();
	for segment in rest.split(['\\', '/']) {
		match segment {
			"" | "." => {}
			".." => {
				parts.pop();
			}
			other => parts.push(other),
		}
	}
	let folded = parts.join("\\");
	if unc && !folded.is_empty() {
		format!("{root}\\{folded}")
	} else {
		format!("{root}{folded}")
	}
}

/// The `\\server\share` root of a UNC path, and the text after it. `None` when
/// the path names no share.
fn unc_root(path: &str) -> Option<(String, &str)> {
	let mut parts = path[2..].splitn(3, ['\\', '/']);
	let server = parts.next().filter(|s| !s.is_empty())?;
	let share = parts.next().filter(|s| !s.is_empty())?;
	Some((format!(r"\\{server}\{share}"), parts.next().unwrap_or("")))
}

/// The Windows path a path inside the Podman machine names, when it names a
/// drive: `/mnt/c/work` is `C:\work`. `None` for any other path.
pub(crate) fn host_of_machine_path(path: &str) -> Option<String> {
	let rest = path.strip_prefix("/mnt/")?;
	let letter = rest
		.as_bytes()
		.first()
		.copied()
		.filter(u8::is_ascii_alphabetic)?;
	let tail = match &rest[1..] {
		"" => "",
		t if t.starts_with('/') => &t[1..],
		_ => return None,
	};
	let mut out = format!("{}:\\", char::from(letter).to_ascii_uppercase());
	out.push_str(&tail.replace('/', "\\"));
	Some(out)
}

/// The path inside the Podman machine for a host path. On Windows
/// `C:\work\app\html` becomes `/mnt/c/work/app/html`: the drive letter lower
/// case, `/` between the parts, the rest of the text kept as it is. A path that
/// is already inside the machine (`/...`) is returned as it is.
///
/// Refused, with the reason: a network share, a path relative to the current
/// folder of a drive (`C:folder`), and a path with no drive letter. On Posix
/// every path is returned as it is.
pub(crate) fn machine_path(host: &str, style: PathStyle) -> Result<String, String> {
	if style == PathStyle::Posix {
		return Ok(host.to_string());
	}
	let text = host.strip_prefix(r"\\?\").unwrap_or(host);
	if is_unc(text) || text.starts_with(r"UNC\") {
		return Err(format!(
			"{host} is a network share, which the Podman machine cannot mount; \
			 copy the folder to a drive of this computer"
		));
	}
	if text.starts_with('/') {
		return Ok(host.to_string());
	}
	if is_drive_path(text) {
		let folded = fold_windows(text);
		let letter = char::from(folded.as_bytes()[0].to_ascii_lowercase());
		let rest = &folded[3..];
		let mut out = format!("/mnt/{letter}");
		if !rest.is_empty() {
			out.push('/');
			out.push_str(&rest.replace('\\', "/"));
		}
		return Ok(out);
	}
	if has_drive_letter(text) {
		let letter = char::from(text.as_bytes()[0]);
		return Err(format!(
			"{host} is relative to the current folder of drive {letter}:, not to the \
			 project; write it as {letter}:\\ followed by the path"
		));
	}
	Err(format!(
		"{host} has no drive letter, so the Podman machine cannot find it"
	))
}

/// The Windows path a bind source names, before it is translated: `~` expanded
/// to `home`, a relative path joined to `base`, `.` and `..` folded away, and
/// `/mnt/<drive>/...` read as the drive's folder.
///
/// Paths that are inside the machine (`/var/lib/x`), network shares and paths
/// relative to a drive (`C:folder`) come back as written, for [`machine_path`]
/// to pass or refuse.
pub(crate) fn windows_bind_source(src: &str, base: &str, home: Option<&str>) -> String {
	if src.is_empty() {
		return String::new();
	}
	let expanded = match (src, home) {
		("~", Some(home)) => home.to_string(),
		(s, Some(home)) if s.starts_with("~/") || s.starts_with(r"~\") => {
			format!("{home}\\{}", &s[2..])
		}
		// The home folder is not known: the `~` path is kept as written, for the
		// caller to refuse.
		(s, None) if is_home_path(s) => return s.to_string(),
		_ => src.to_string(),
	};
	let plain = plain_form(&expanded, PathStyle::Windows);
	let text = plain.strip_prefix(r"\\?\").unwrap_or(&plain);
	if is_drive_path(text) {
		return fold_windows(text);
	}
	// A verbatim path that is neither a drive nor a share (`\\?\Volume{...}`) is
	// kept as written, so `machine_path` refuses it by name.
	if plain.starts_with(r"\\?\") {
		return plain;
	}
	if text.starts_with(['/', '\\']) || is_unc(text) {
		return match host_of_machine_path(text) {
			// A `/mnt/<drive>` path that climbs above its drive is kept as written:
			// folding it would silently move it to another folder of the drive.
			Some(host) if !climbs_out_of_root(&host) => fold_windows(&host),
			_ => text.to_string(),
		};
	}
	if has_drive_letter(text) {
		return text.to_string();
	}
	glue_windows(base, text)
}

/// `rel` (relative, no drive, no root) glued to the folder `base`. A plain
/// base gives a plain result, folded as usual, even when it is long: Windows
/// accepts long plain paths. Only a verbatim base (`\\?\`) stays verbatim, and
/// so does a joined path that names a reserved device. Then the segments are
/// resolved by hand under the root of `base` (`\\?\C:\` or
/// `\\?\UNC\server\share\`), so no `/`, `.` or `..` of `rel` survives and `..`
/// never climbs above the root.
fn glue_windows(base: &str, rel: &str) -> String {
	let plain_base = plain_form(base, PathStyle::Windows);
	let folder = plain_base.trim_end_matches(['\\', '/']);
	let plain = plain_form(&format!("{folder}\\{rel}"), PathStyle::Windows);
	if !plain.starts_with(r"\\?\") {
		return fold_windows(&plain);
	}
	let verbatim = if folder.starts_with(r"\\?\") {
		folder.to_string()
	} else if is_unc(folder) {
		format!(r"\\?\UNC\{}", &folder[2..])
	} else if is_drive_path(folder) {
		format!(r"\\?\{folder}")
	} else {
		return plain;
	};
	let body = &verbatim[4..];
	let (root, inside) = match body.strip_prefix(r"UNC\") {
		Some(share) => {
			let mut parts = share.splitn(3, '\\');
			let server = parts.next().unwrap_or("");
			let name = parts.next().unwrap_or("");
			(
				format!(r"\\?\UNC\{server}\{name}\"),
				parts.next().unwrap_or(""),
			)
		}
		None => {
			let mut parts = body.splitn(2, '\\');
			let drive = parts.next().unwrap_or("");
			(format!(r"\\?\{drive}\"), parts.next().unwrap_or(""))
		}
	};
	let mut kept: Vec<&str> = Vec::new();
	for segment in inside.split(['\\', '/']).chain(rel.split(['\\', '/'])) {
		match segment {
			"" | "." => {}
			".." => {
				kept.pop();
			}
			other => kept.push(other),
		}
	}
	format!("{root}{}", kept.join("\\"))
}

/// Whether a resolved bind source names a folder of this machine's disk, the
/// one podup may create. On Posix every resolved path does. On Windows only a
/// drive path does: `/...` is inside the Podman machine, and a share is not
/// on this computer.
pub(crate) fn is_host_path(resolved: &str, style: PathStyle) -> bool {
	match style {
		PathStyle::Posix => true,
		PathStyle::Windows => {
			let plain = plain_form(resolved, style);
			is_drive_path(plain.strip_prefix(r"\\?\").unwrap_or(&plain))
		}
	}
}

/// The name a Dockerfile is sent under, relative to its build context, with `/`
/// between the parts, for a Windows context. `None` when the Dockerfile lies
/// outside the context.
///
/// A relative name is read from the context, an absolute one must start with
/// it. Comparison of the context text ignores case, as Windows does.
pub(crate) fn dockerfile_name_in_context(context: &str, dockerfile: &str) -> Option<String> {
	let context = plain_form(context, PathStyle::Windows);
	let context = fold_windows(context.strip_prefix(r"\\?\").unwrap_or(&context));
	if !is_drive_path(&context) && !is_unc(&context) {
		return None;
	}
	let df = plain_form(dockerfile, PathStyle::Windows);
	let df = df.strip_prefix(r"\\?\").unwrap_or(&df);
	let full = if is_drive_path(df) || df.starts_with(['\\', '/']) {
		fold_windows(df)
	} else {
		fold_windows(&format!("{context}\\{df}"))
	};
	let base_parts: Vec<&str> = context.trim_end_matches('\\').split('\\').collect();
	let full_parts: Vec<&str> = full.split('\\').collect();
	if full_parts.len() <= base_parts.len()
		|| !base_parts
			.iter()
			.zip(&full_parts)
			.all(|(b, f)| b.to_lowercase() == f.to_lowercase())
	{
		return None;
	}
	Some(full_parts[base_parts.len()..].join("/"))
}

/// Whether a bind source starts with the home folder, `~` or `~/` or `~\`.
fn is_home_path(src: &str) -> bool {
	src == "~" || src.starts_with("~/") || src.starts_with(r"~\")
}

/// Whether the folders after the drive of `drive_path` (`C:\..\x`) climb above
/// its root. `drive_path` is a drive path, so it is at least three bytes long.
fn climbs_out_of_root(drive_path: &str) -> bool {
	let mut depth: usize = 0;
	for segment in drive_path[3..].split(['\\', '/']) {
		match segment {
			"" | "." => {}
			".." => match depth.checked_sub(1) {
				Some(rest) => depth = rest,
				None => return true,
			},
			_ => depth += 1,
		}
	}
	false
}

/// The canonical path of `path`, in the plain form podup shows and stores.
///
/// A thin wrapper over [`std::fs::canonicalize`] and [`plain_form`]: the error
/// of the canonicalization is returned as it is.
pub(crate) fn shown_canonical(path: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
	let canonical = path.canonicalize()?;
	let plain = canonical
		.to_str()
		.map(|text| plain_form(text, PathStyle::host()));
	Ok(match plain {
		Some(text) => std::path::PathBuf::from(text),
		None => canonical,
	})
}

/// [`shown_canonical`], and the path as given when it cannot be canonicalized.
pub(crate) fn shown_path(path: &std::path::Path) -> std::path::PathBuf {
	shown_canonical(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
#[path = "host_path_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "host_path_bind_tests.rs"]
mod bind_tests;
