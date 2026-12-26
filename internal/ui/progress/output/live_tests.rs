use super::*;

/// The four sequences are what the repaint arithmetic is built on, so they
/// are pinned rather than left to a typo. `\x1b[3A` moves up three; `\x1b[J`
/// erases from the cursor down.
#[test]
fn the_cursor_moves_are_what_they_claim() {
	assert_eq!(cursor_up(3), "\u{1b}[3A");
	assert_eq!(CLEAR_BELOW, "\u{1b}[J");
	assert_eq!(HIDE_CURSOR, "\u{1b}[?25l");
	assert_eq!(SHOW_CURSOR, "\u{1b}[?25h");
}

/// The wiring: a `Region` asks for the process-wide signal listener. `up` closes
/// its board and then waits for Ctrl-C in attach or `--wait`, and nothing but the
/// listener answers the signal in between.
#[tokio::test]
async fn a_region_starts_the_listener() {
	let before = super::super::interrupt::region_starts();
	let region = Region::new(Target::Stderr);
	assert_eq!(super::super::interrupt::region_starts(), before + 1);
	drop(region);
}

/// The inner region is the one ending, so the outer one's stream stays on the
/// list of streams the cursor is restored on.
#[test]
fn an_inner_region_ending_keeps_the_outer_streams_cursor_restorable() {
	let mut hidden = vec![Target::Stdout, Target::Stderr];
	release_one(&mut hidden, Target::Stderr);
	assert!(
		streams_to_restore(&hidden) == [Target::Stdout],
		"the outer region's cursor is no longer restored"
	);
}

/// Two regions on the same stream: ending one leaves the cursor hidden and still
/// to be restored, and ending both shows it and leaves nothing to restore.
#[test]
fn regions_on_one_stream_each_keep_their_hidden_cursor_until_they_end() {
	let mut hidden = vec![Target::Stderr, Target::Stderr];
	assert!(
		!release_one(&mut hidden, Target::Stderr),
		"the cursor is shown while the outer region is alive"
	);
	assert!(streams_to_restore(&hidden) == [Target::Stderr]);
	assert!(release_one(&mut hidden, Target::Stderr));
	assert!(streams_to_restore(&hidden).is_empty());
}

/// Regions on both streams restore both, each once.
#[test]
fn regions_on_both_streams_restore_both_streams_once() {
	let hidden = vec![Target::Stdout, Target::Stderr, Target::Stdout];
	assert!(streams_to_restore(&hidden) == [Target::Stdout, Target::Stderr]);
}
