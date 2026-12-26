//! The tail-region renderer.
//!
//! Completed rows are printed once, as ordinary scrollback, and never touched
//! again. Only the rows still in flight live in the region below them, and only
//! that region is erased and repainted. A tail region rather than an alternate
//! screen, decided by the owner for every command including `stats`: `up` is a
//! command that *finishes*, and taking the screen and handing it back blank
//! destroys the record of what happened.
//!
//! Four escape sequences, no dependency.

use std::io::Write;

use super::interrupt;

/// Hide the cursor. Without it the caret sits at the end of whichever row was
/// painted last and jumps around on every repaint.
const HIDE_CURSOR: &str = "\x1b[?25l";

/// Restore the cursor. Emitted when the last region on a stream is dropped,
/// including the drop that runs while the process is unwinding, so a panic
/// mid-`up` cannot leave the terminal without a caret.
const SHOW_CURSOR: &str = "\x1b[?25h";

/// Erase from the cursor to the end of the screen.
const CLEAR_BELOW: &str = "\x1b[J";

/// Move the cursor up `n` rows.
fn cursor_up(n: usize) -> String {
	format!("\x1b[{n}A")
}

/// Which stream a region draws on.
///
/// Not always stderr. The lifecycle board goes there so stdout stays a clean
/// pipe, but `stats` *is* its output (its table is the thing a user redirects)
/// so its region belongs on stdout. Getting this wrong would put cursor moves in
/// one stream and the content in the other.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Target {
	/// For a region whose content *is* the command's output, so a redirect
	/// captures it. `stats` is the case this exists for.
	Stdout,
	/// For a region that decorates another stream's output. The lifecycle board
	/// goes here so stdout stays a clean pipe.
	Stderr,
}

impl Target {
	fn write(self, text: &str) {
		let mut out: Box<dyn Write> = match self {
			Target::Stdout => Box::new(std::io::stdout()),
			Target::Stderr => Box::new(std::io::stderr()),
		};
		let _ = out.write_all(text.as_bytes());
		let _ = out.flush();
	}
}

/// A tail region being repainted on a real terminal.
///
/// Owns the count of rows it last painted, which is the only state the repaint
/// arithmetic needs, and the reason every line handed to it must already be
/// truncated to the terminal width. A line that wraps makes the terminal count
/// two rows where this counted one, and from then on every repaint erases the
/// wrong lines.
///
/// Deliberately knows nothing about what it is drawing. It takes two blocks of
/// finished text: lines that become permanent scrollback, and lines that are
/// erased on the next call. That is what lets the board and `stats` share it:
/// they disagree about everything except needing a block of text repainted in
/// place.
pub struct Region {
	/// Rows painted by the previous repaint, to be walked back over.
	painted: usize,
	target: Target,
}

/// The streams the cursor is hidden on by the live regions still alive, one entry
/// per region, so the interrupt listener can give each of them back before it ends
/// the process. Two regions open together keep their own entries: a region ending
/// releases only its own.
static HIDDEN_ON: std::sync::Mutex<Vec<Target>> = std::sync::Mutex::new(Vec::new());

/// Set when the process is ending: a region that starts after that must not hide the cursor again.
static ENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Record that a region has hidden the cursor on `target`.
fn hide_on(target: Target) {
	HIDDEN_ON
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
		.push(target);
}

/// Release the entry of a region on `target` that is ending. `true` when no
/// other region hides the cursor there, so it is to be shown.
fn show_on(target: Target) -> bool {
	release_one(
		&mut HIDDEN_ON
			.lock()
			.unwrap_or_else(std::sync::PoisonError::into_inner),
		target,
	)
}

/// Remove one entry for `target` from `hidden`, if there is one, and report
/// whether none is left.
fn release_one(hidden: &mut Vec<Target>, target: Target) -> bool {
	if let Some(at) = hidden.iter().position(|t| *t == target) {
		hidden.remove(at);
	}
	!hidden.contains(&target)
}

/// The streams that still hide the cursor, each once, in the order they are
/// given back.
fn streams_to_restore(hidden: &[Target]) -> Vec<Target> {
	[Target::Stdout, Target::Stderr]
		.into_iter()
		.filter(|target| hidden.contains(target))
		.collect()
}

/// Give the cursor back on every stream that a live region still hides it on.
pub(super) fn restore_cursor() {
	ENDING.store(true, std::sync::atomic::Ordering::SeqCst);
	let hidden = HIDDEN_ON
		.lock()
		.unwrap_or_else(std::sync::PoisonError::into_inner)
		.clone();
	for target in streams_to_restore(&hidden) {
		target.write(SHOW_CURSOR);
	}
}

impl Region {
	/// Start a region on `target`, hiding the cursor. A region starts the
	/// process-wide signal listener unless it is running, and the listener
	/// outlives the region.
	pub fn new(target: Target) -> Self {
		// Recorded before the cursor is hidden: an interrupt between the two
		// would otherwise find nothing to restore and leave the terminal
		// without a caret.
		hide_on(target);
		target.write(HIDE_CURSOR);
		// The signal ended the process between the record and the hide: the
		// restore has already run, so give the cursor back or the terminal is
		// left without a caret.
		if ENDING.load(std::sync::atomic::Ordering::SeqCst) {
			target.write(SHOW_CURSOR);
		}
		interrupt::ensure_started();
		Self { painted: 0, target }
	}

	/// Walk the cursor back over the live region and clear below, without
	/// re-writing any rows.
	///
	/// Used by `progress::end` to leave the rows that were in the live region
	/// on screen as the permanent record (the cursor ends below them) without
	/// emitting a second copy of each row. Re-painting via `show(&rows, &[])`
	/// would walk the cursor up, clear, and write the same bytes again, and a
	/// `script -qfc` capture would show each row twice: once from the live
	/// repaint that landed them, once from this final paint that erases and
	/// rewrites them. Erasing without rewriting keeps the rows on screen
	/// exactly once (#1675).
	pub fn close_out(&self) {
		let mut out = String::new();
		if self.painted > 0 {
			out.push_str(&cursor_up(self.painted));
		}
		out.push_str(CLEAR_BELOW);
		self.target.write(&out);
	}

	/// Walk back over the previous region, emit `scrollback` as permanent
	/// history, then paint `live` as the new region.
	///
	/// Both are already-rendered lines: fitting them to the terminal width is
	/// the caller's job, because the caller is the one that knows which cell may
	/// be truncated without losing the point of the row.
	pub fn show(&mut self, scrollback: &[String], live: &[String]) {
		let mut out = String::new();
		if self.painted > 0 {
			out.push_str(&cursor_up(self.painted));
		}
		out.push_str(CLEAR_BELOW);
		for line in scrollback {
			out.push_str(line);
			out.push('\n');
		}
		for line in live {
			out.push_str(line);
			out.push('\n');
		}
		self.painted = live.len();
		self.target.write(&out);
	}
}

impl Drop for Region {
	fn drop(&mut self) {
		if show_on(self.target) {
			self.target.write(SHOW_CURSOR);
		}
	}
}

#[cfg(test)]
#[path = "live_tests.rs"]
mod tests;
