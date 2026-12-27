//! The ignore file of a build context: the names it is read under, and the
//! text the build reads it from.

use std::io;
use std::path::Path;

use crate::engine::context::ignore_patterns::read_linked_within;

/// The names a build context's ignore file is read under, most specific first.
///
/// `dockerfile` is the Dockerfile as the build sends it, relative to the
/// context, or `None` for a context that builds no Dockerfile of its own. The
/// Dockerfile's own files come first, `<dockerfile>.containerignore` and then
/// `<dockerfile>.dockerignore`, followed by the context's `.containerignore` and
/// `.dockerignore`. A Dockerfile that is absolute or leaves the context has no
/// file of its own inside the context.
pub(super) fn ignore_file_names(dockerfile: Option<&str>) -> Vec<String> {
	let mut names = Vec::new();
	if let Some(dockerfile) = dockerfile {
		let inside = !dockerfile.is_empty()
			&& !Path::new(dockerfile).is_absolute()
			&& dockerfile != ".."
			&& !dockerfile.starts_with("../");
		if inside {
			names.push(format!("{dockerfile}.containerignore"));
			names.push(format!("{dockerfile}.dockerignore"));
		}
	}
	names.push(".containerignore".to_string());
	names.push(".dockerignore".to_string());
	names
}

/// Read the ignore file the engine will use from `context`: the first of
/// `names` that exists. Returns its name, its text, and whether it is a link.
/// When none exists, the name is `.containerignore`, the text is empty and the
/// file is not a link.
///
/// A link is followed only when it resolves to a file inside the context. A
/// link that leaves the context, cannot be resolved, or resolves to something
/// that cannot be read is an error, and so is an ignore file that exists but
/// cannot be read as text: carrying on without its rules would ship the files
/// they exclude.
pub(super) fn read_ignore(context: &Path, names: &[String]) -> io::Result<(String, String, bool)> {
	for name in names {
		let path = context.join(name);
		let (content, linked) = match std::fs::symlink_metadata(&path) {
			Ok(meta) if meta.file_type().is_symlink() => {
				(read_linked_within(context, &path)?, true)
			}
			Ok(_) => match crate::filesystem::read_to_string_capped(path) {
				Ok(content) => (content, false),
				// An entry that is not a regular file, such as a directory, is
				// not an ignore file, as it has never been.
				Err(e)
					if matches!(
						e.kind(),
						io::ErrorKind::NotFound | io::ErrorKind::InvalidInput
					) =>
				{
					continue;
				}
				Err(e) => return Err(e),
			},
			Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
			Err(e) => return Err(e),
		};
		return Ok((name.clone(), content, linked));
	}
	Ok((".containerignore".to_string(), String::new(), false))
}
