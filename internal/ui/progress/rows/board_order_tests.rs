use super::tests::{seeded, t0};
use super::*;

/// A closing verb after a printed row is a second ending: it gets a row of its
/// own, is shown, and the printed row keeps its first verb.
#[test]
fn a_second_ending_after_a_flush_keeps_the_printed_row_and_is_shown() {
	let mut b = Board::new([(Kind::Container, "proj-web-1".to_string())]);
	let now = t0();
	b.finish(Kind::Container, "proj-web-1", "Created", now);
	let printed = b.take_completed_prefix();
	assert_eq!(printed.len(), 1);
	assert_eq!(printed[0].state, State::Done("Created".to_string()));

	b.finish(Kind::Container, "proj-web-1", "Restarted (dependency)", now);
	let shown = b.take_completed_prefix();
	assert_eq!(shown.len(), 1, "the second ending is shown: {shown:?}");
	assert_eq!(
		shown[0].state,
		State::Done("Restarted (dependency)".to_string())
	);
}

/// The anchor has a printed row and a live row: the new row goes in front of the
/// LIVE one, not at the printed boundary.
#[test]
fn start_before_uses_the_anchors_live_row_when_it_also_has_a_printed_one() {
	let mut b = Board::new([
		(Kind::Container, "a".to_string()),
		(Kind::Container, "x".to_string()),
		(Kind::Container, "y".to_string()),
	]);
	let now = t0();
	b.finish(Kind::Container, "a", "Created", now);
	assert_eq!(b.take_completed_prefix().len(), 1);
	b.start(Kind::Container, "a", "Restarting", now);

	b.start_before(Kind::Container, "a", Kind::Container, "b", "Starting", now);
	let live: Vec<&str> = b.live_rows().iter().map(|r| r.name.as_str()).collect();
	assert_eq!(live, ["x", "y", "b", "a"]);
}

/// A new row whose anchor was already flushed lands at the flushed boundary,
/// where it is drawn, not inside the printed range.
#[test]
fn start_before_with_a_flushed_anchor_inserts_at_the_boundary() {
	let mut b = seeded();
	let now = t0();
	b.finish(Kind::Network, "proj_default", "Created", now);
	b.finish(Kind::Container, "proj-web-1", "Running", now);
	assert_eq!(b.take_completed_prefix().len(), 2);

	b.start_before(
		Kind::Container,
		"proj-web-1",
		Kind::Container,
		"proj-x-1",
		"Creating",
		now,
	);
	let live: Vec<&str> = b.live_rows().iter().map(|r| r.name.as_str()).collect();
	assert_eq!(live, ["proj-x-1", "proj-db-1"]);
	assert!(b
		.take_completed_prefix()
		.iter()
		.all(|r| r.name != "proj-x-1"));
}

/// A restart after a printed closing verb: the restart's start and its closing
/// verb share one live row, and once that row is flushed it is shown once.
#[test]
fn a_restart_closes_one_live_row_that_is_then_flushed_once() {
	let mut b = Board::new([(Kind::Container, "proj-web-1".to_string())]);
	let now = t0();
	b.finish(Kind::Container, "proj-web-1", "Created", now);
	assert_eq!(b.take_completed_prefix().len(), 1);

	b.start(Kind::Container, "proj-web-1", "Restarting", now);
	b.finish(Kind::Container, "proj-web-1", "Restarted (dependency)", now);
	assert_eq!(b.live_rows().len(), 1, "one live row for the restart");
	assert_eq!(
		b.live_rows()[0].state,
		State::Done("Restarted (dependency)".to_string())
	);
	let shown = b.take_completed_prefix();
	assert_eq!(shown.len(), 1);
	assert_eq!(
		shown[0].state,
		State::Done("Restarted (dependency)".to_string())
	);
	assert!(b.take_completed_prefix().is_empty());
}

/// A live row for a resource whose printed row is before its anchor is lifted to
/// the boundary behind the printed row, while the printed row stays where it was.
#[test]
fn a_live_row_lifted_in_front_of_a_flushed_row_keeps_the_printed_one() {
	let mut b = Board::new([
		(Kind::Container, "a".to_string()),
		(Kind::Container, "x".to_string()),
		(Kind::Container, "y".to_string()),
	]);
	let now = t0();
	b.finish(Kind::Container, "a", "Created", now);
	assert_eq!(b.take_completed_prefix().len(), 1);
	b.start(Kind::Container, "a", "Restarting", now);

	let at = b.start_before(Kind::Container, "x", Kind::Container, "a", "Starting", now);
	assert_eq!(at, InsertedAt::Existing(1));
	let live: Vec<&str> = b.live_rows().iter().map(|r| r.name.as_str()).collect();
	assert_eq!(live, ["a", "x", "y"]);
	assert_eq!(b.tally(), (0, 3), "a is being worked on again");
	assert!(b.take_completed_prefix().is_empty());
}

/// A dependency whose row was printed and whose dependent is lifted behind the
/// printed row: the printed row is kept and each resource is counted once.
#[test]
fn a_lifted_live_row_behind_a_printed_anchor_counts_each_resource_once() {
	let mut b = Board::new([
		(Kind::Container, "proj-web-1".to_string()),
		(Kind::Container, "proj-db-1".to_string()),
	]);
	let now = t0();
	b.finish(Kind::Container, "proj-web-1", "Created", now);
	assert_eq!(b.take_completed_prefix().len(), 1);

	let at = b.start_before(
		Kind::Container,
		"proj-web-1",
		Kind::Container,
		"proj-db-1",
		"Starting",
		now,
	);
	assert_eq!(at, InsertedAt::Existing(1));
	let live: Vec<&str> = b.live_rows().iter().map(|r| r.name.as_str()).collect();
	assert_eq!(live, ["proj-db-1"]);
	assert_eq!(b.tally(), (1, 2), "web is finished, db is being worked on");
}
