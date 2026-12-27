//! Archive entry names a Windows host cannot hold.
//!
//! A Linux container may hold `f.txt:notes`, `One` next to `one`, or `CON`.
//! NTFS reads `f.txt:notes` as the stream `notes` of `f.txt`, so the bytes are
//! written and the file looks empty. Names that differ only in case land on
//! one file, and a reserved device name is not a file at all. Such entries are
//! refused before anything is written under them.

use std::collections::HashMap;
use std::path::Path;

use crate::error::{ComposeError, Result};

/// Checks the entries of one archive, in the order they come.
pub(super) struct NameCheck {
	windows: bool,
	/// Lower-cased path of every part seen so far, with the spelling first used.
	seen: HashMap<String, String>,
}

impl NameCheck {
	/// `windows` selects the Windows rules. Without them every name passes.
	pub(super) fn new(windows: bool) -> Self {
		Self {
			windows,
			seen: HashMap::new(),
		}
	}

	/// Refuse `name`, the path of an entry as the container wrote it, when the
	/// host cannot write it under that name. The message names the entry and
	/// says that nothing was written for it.
	pub(super) fn check(&mut self, name: &Path) -> std::result::Result<(), String> {
		if !self.windows {
			return Ok(());
		}
		let shown = name.display();
		let Some(text) = name.to_str() else {
			return Err(format!(
				"cp: archive entry {shown} cannot be written on Windows: its name is not valid UTF-8; nothing hidden was written"
			));
		};
		let reason = |why: String| {
			format!(
				"cp: archive entry {shown} cannot be written on Windows: {why}; nothing hidden was written"
			)
		};
		let parts: Vec<&str> = text
			.split('/')
			.filter(|part| !matches!(*part, "" | "." | ".."))
			.collect();
		let mut prefix = String::new();
		for (index, part) in parts.iter().enumerate() {
			if let Some(why) = part_refusal(part) {
				return Err(reason(format!("{part:?} {why}")));
			}
			if index > 0 {
				prefix.push('/');
			}
			prefix.push_str(part);
			let key = prefix.to_lowercase();
			match self.seen.get(&key) {
				Some(first) if *first != prefix => {
					return Err(reason(format!(
						"{prefix:?} and {first:?} are the same file on Windows, which ignores case"
					)));
				}
				Some(_) => {}
				None => {
					self.seen.insert(key, prefix.clone());
				}
			}
		}
		Ok(())
	}
}

/// Check every entry of an archive before any of them is written, so a copy
/// with a refused name leaves nothing behind. Only a source that can be read
/// again, such as a byte slice, is checked this way before extraction.
pub(super) fn check_archive<R: std::io::Read>(src: R, windows: bool) -> Result<()> {
	let mut archive = tar::Archive::new(src);
	let mut check = NameCheck::new(windows);
	for entry in archive.entries().map_err(ComposeError::Io)? {
		let entry = entry.map_err(ComposeError::Io)?;
		let path = entry.path().map_err(ComposeError::Io)?;
		check.check(&path).map_err(ComposeError::Copy)?;
	}
	Ok(())
}

/// Why one part of a name cannot be a Windows file name, if it cannot.
fn part_refusal(part: &str) -> Option<&'static str> {
	if part
		.chars()
		.any(|c| (c as u32) < 0x20 || "<>\"|?*:\\".contains(c))
	{
		return Some("contains a character Windows does not allow");
	}
	if part.ends_with('.') || part.ends_with(' ') {
		return Some("ends in a dot or a space");
	}
	let stem = part.split('.').next().unwrap_or_default();
	if crate::host_path::is_device_name(stem) {
		return Some("is a reserved device name");
	}
	None
}

#[cfg(test)]
#[path = "windows_names_tests.rs"]
mod tests;
