use super::*;

pub(super) fn t0() -> Instant {
	Instant::now()
}

pub(super) fn seeded() -> Board {
	Board::new([
		(Kind::Network, "proj_default".to_string()),
		(Kind::Container, "proj-web-1".to_string()),
		(Kind::Container, "proj-db-1".to_string()),
	])
}

/// The whole point of seeding is that the board shows what is still to come, so
/// a fresh board already knows its total.
#[test]
fn a_seeded_board_knows_its_total_before_anything_happens() {
	assert_eq!(seeded().tally(), (0, 3));
}

/// Finishing every seeded row is what the progress line reports as done.
#[test]
fn a_board_with_every_row_finished_tallies_all_of_them() {
	let mut b = seeded();
	let now = t0();
	for (kind, name) in [
		(Kind::Network, "proj_default"),
		(Kind::Container, "proj-web-1"),
		(Kind::Container, "proj-db-1"),
	] {
		b.finish(kind, name, "Created", now);
	}
	assert_eq!(b.tally(), (3, 3));
}

/// The counter tracks finished rows, not started ones. A row being worked on is
/// not progress the user can rely on.
/// A row that already left the live region is never shown again, so a second
/// piece of work on the same resource needs a row of its own. The `up` cascade
/// restarting a container the up walk had already closed and flushed is that
/// case.
#[test]
fn a_flushed_row_is_never_shown_again() {
	let mut b = seeded();
	let now = t0();
	for (kind, name) in [
		(Kind::Network, "proj_default"),
		(Kind::Container, "proj-web-1"),
		(Kind::Container, "proj-db-1"),
	] {
		b.finish(kind, name, "Created", now);
	}
	assert_eq!(b.take_completed_prefix().len(), 3);
	assert!(b.live_rows().is_empty());

	b.start(Kind::Container, "proj-web-1", "Restarting", now);
	assert_eq!(b.live_rows().len(), 1, "the restart gets a row of its own");
	assert_eq!(
		b.live_rows()[0].state,
		State::Working("Restarting".to_string())
	);
	b.finish(Kind::Container, "proj-web-1", "Restarted (dependency)", now);
	let flushed = b.take_completed_prefix();
	assert_eq!(flushed.len(), 1);
	assert_eq!(flushed[0].name, "proj-web-1");
	assert_eq!(
		flushed[0].state,
		State::Done("Restarted (dependency)".to_string())
	);
}

/// A fresh row for a resource restarted after its first row was flushed goes in
/// front of its anchor, after the flushed history; the flushed row is untouched.
#[test]
fn start_before_puts_a_restarted_row_after_the_flushed_history() {
	let mut b = seeded();
	let now = t0();
	b.finish(Kind::Network, "proj_default", "Created", now);
	b.finish(Kind::Container, "proj-web-1", "Running", now);
	assert_eq!(b.take_completed_prefix().len(), 2);

	let at = b.start_before(
		Kind::Container,
		"proj-db-1",
		Kind::Container,
		"proj-web-1",
		"Restarting",
		now,
	);
	assert_eq!(at, InsertedAt::Appended(2));
	let live: Vec<&str> = b.live_rows().iter().map(|r| r.name.as_str()).collect();
	assert_eq!(live, ["proj-web-1", "proj-db-1"]);
	assert_eq!(b.tally(), (1, 3));
	assert!(b.take_completed_prefix().is_empty());
}

/// A restart started after everything was flushed is a live row until it closes.
#[test]
fn a_restart_after_a_full_flush_is_a_live_working_row() {
	let mut b = seeded();
	let now = t0();
	for (kind, name) in [
		(Kind::Network, "proj_default"),
		(Kind::Container, "proj-web-1"),
		(Kind::Container, "proj-db-1"),
	] {
		b.finish(kind, name, "Created", now);
	}
	assert_eq!(b.take_completed_prefix().len(), 3);

	b.start(Kind::Container, "proj-web-1", "Restarting", now);
	assert_eq!(b.live_rows().len(), 1);
	assert_eq!(b.tally(), (2, 3));
}

/// A closing verb with no `start` after a full flush appends a shown row, not a
/// rewrite of the history.
#[test]
fn a_finish_without_a_start_after_a_flush_is_shown() {
	let mut b = seeded();
	let now = t0();
	for (kind, name) in [
		(Kind::Network, "proj_default"),
		(Kind::Container, "proj-web-1"),
		(Kind::Container, "proj-db-1"),
	] {
		b.finish(kind, name, "Created", now);
	}
	assert_eq!(b.take_completed_prefix().len(), 3);

	b.finish(Kind::Container, "proj-web-1", "Restarted (dependency)", now);
	let shown = b.take_completed_prefix();
	assert_eq!(shown.len(), 1, "the closing verb is shown: {shown:?}");
	assert_eq!(shown[0].name, "proj-web-1");
	assert_eq!(
		shown[0].state,
		State::Done("Restarted (dependency)".to_string())
	);
	assert_eq!(b.tally(), (3, 3));
}

/// `start_before` never lifts or inserts a row into the flushed history: a
/// flushed row is not moved back into the live region, and the fresh row lands
/// at the first live position.
#[test]
fn start_before_does_not_reopen_a_flushed_row() {
	let mut b = seeded();
	let now = t0();
	b.finish(Kind::Network, "proj_default", "Created", now);
	assert_eq!(b.take_completed_prefix().len(), 1);

	b.start_before(
		Kind::Container,
		"proj-web-1",
		Kind::Network,
		"proj_default",
		"Building",
		now,
	);
	assert_eq!(b.live_rows().len(), 3, "a fresh row, not the flushed one");
	assert_eq!(b.live_rows()[0].name, "proj_default");
	assert_eq!(
		b.live_rows()[0].state,
		State::Working("Building".to_string())
	);
	assert_eq!(
		b.tally(),
		(0, 3),
		"the resource is being worked on again, so it is not finished yet"
	);
}

#[test]
fn only_finished_rows_count_towards_the_tally() {
	let mut b = seeded();
	let now = t0();
	b.start(Kind::Container, "proj-web-1", "Creating", now);
	assert_eq!(b.tally(), (0, 3));
	b.finish(Kind::Container, "proj-web-1", "Created", now);
	assert_eq!(b.tally(), (1, 3));
}

/// Most of the existing call sites report only an ending. The board has to
/// accept that rather than requiring a matching start it will never get.
#[test]
fn a_finish_without_a_start_still_lands() {
	let mut b = seeded();
	b.finish(Kind::Network, "proj_default", "Created", t0());
	assert_eq!(b.tally(), (1, 3));
}

/// A resource the seed did not predict (an implicit network, a `--scale`
/// override) is appended rather than dropped. Losing the row is worse than a
/// board that grows by one.
#[test]
fn an_unseeded_resource_is_appended_not_dropped() {
	let mut b = seeded();
	b.finish(Kind::Volume, "proj_data", "Created", t0());
	assert_eq!(b.tally(), (1, 4));
}

/// Kind and name together identify a row: a network and a container may share a
/// name without sharing a row.
#[test]
fn a_row_is_identified_by_kind_and_name_together() {
	let mut b = Board::new([
		(Kind::Network, "same".to_string()),
		(Kind::Container, "same".to_string()),
	]);
	b.finish(Kind::Network, "same", "Created", t0());
	assert_eq!(b.tally(), (1, 2));
}

/// Completed rows leave the live region in order, so the permanent history
/// reads in the order the work happened.
#[test]
fn completed_rows_flush_from_the_front_in_order() {
	let mut b = seeded();
	let now = t0();
	b.finish(Kind::Network, "proj_default", "Created", now);
	let flushed = b.take_completed_prefix();
	assert_eq!(flushed.len(), 1);
	assert_eq!(flushed[0].name, "proj_default");
	assert_eq!(b.live_rows().len(), 2);
}

/// A finished row behind an unfinished one stays put. Flushing it would print
/// the permanent history out of order, and that record is what `up` leaves
/// behind.
#[test]
fn a_finished_row_behind_an_unfinished_one_does_not_flush() {
	let mut b = seeded();
	let now = t0();
	b.finish(Kind::Container, "proj-db-1", "Created", now);
	assert!(b.take_completed_prefix().is_empty());
	assert_eq!(b.live_rows().len(), 3);

	// Once the rows ahead of it finish, the whole run leaves together.
	b.finish(Kind::Network, "proj_default", "Created", now);
	b.finish(Kind::Container, "proj-web-1", "Created", now);
	let flushed = b.take_completed_prefix();
	assert_eq!(flushed.len(), 3);
	assert!(b.live_rows().is_empty());
}

/// A row is never flushed twice, however often the renderer asks.
#[test]
fn flushing_is_not_repeatable() {
	let mut b = seeded();
	b.finish(Kind::Network, "proj_default", "Created", t0());
	assert_eq!(b.take_completed_prefix().len(), 1);
	assert!(b.take_completed_prefix().is_empty());
}

/// A finished row stops counting up. Without freezing the elapsed time, a
/// completed row would keep ticking for as long as the command runs.
#[test]
fn a_finished_row_freezes_its_elapsed_time() {
	let mut b = seeded();
	let start = t0();
	b.start(Kind::Container, "proj-web-1", "Creating", start);
	let end = start + Duration::from_millis(250);
	b.finish(Kind::Container, "proj-web-1", "Created", end);
	let row = b
		.live_rows()
		.iter()
		.find(|r| r.name == "proj-web-1")
		.unwrap()
		.clone();
	let much_later = start + Duration::from_secs(30);
	assert_eq!(row.duration(much_later), Some(Duration::from_millis(250)));
}

/// A working row counts up from when it started, not from when the board did.
#[test]
fn a_working_row_counts_from_its_own_start() {
	let mut b = seeded();
	let t = t0();
	b.start(
		Kind::Container,
		"proj-web-1",
		"Creating",
		t + Duration::from_secs(2),
	);
	let row = b.live_rows()[1].clone();
	assert_eq!(
		row.duration(t + Duration::from_secs(5)),
		Some(Duration::from_secs(3))
	);
}

/// A pending row shows no time, because nothing has taken any.
#[test]
fn a_pending_row_has_no_duration() {
	let b = seeded();
	assert_eq!(b.live_rows()[0].duration(t0()), None);
}

/// Re-starting a row that is already working keeps its original start, so a
/// retry does not reset the clock and hide how long it really took.
#[test]
fn restarting_a_working_row_keeps_the_original_start() {
	let mut b = seeded();
	let t = t0();
	b.start(Kind::Container, "proj-web-1", "Creating", t);
	b.start(
		Kind::Container,
		"proj-web-1",
		"Starting",
		t + Duration::from_secs(4),
	);
	let row = b.live_rows()[1].clone();
	assert_eq!(
		row.duration(t + Duration::from_secs(6)),
		Some(Duration::from_secs(6))
	);
}

/// The noun round-trips, because `progress_line`'s callers pass a `&str` and the
/// board has to map it back without those 21 sites changing shape.
#[test]
fn every_kind_round_trips_through_its_noun() {
	for kind in [
		Kind::Network,
		Kind::Volume,
		Kind::Secret,
		Kind::Image,
		Kind::Container,
	] {
		assert_eq!(Kind::from_noun(kind.noun()), Some(kind));
	}
	assert_eq!(Kind::from_noun("Sandwich"), None);
}

/// Two starts after a flush reuse the one live row the first start appended,
/// so the second piece of work on the resource is one row, not two.
#[test]
fn a_second_start_after_a_flush_reuses_the_live_row() {
	let mut b = seeded();
	let now = t0();
	for (kind, name) in [
		(Kind::Network, "proj_default"),
		(Kind::Container, "proj-web-1"),
		(Kind::Container, "proj-db-1"),
	] {
		b.finish(kind, name, "Created", now);
	}
	assert_eq!(b.take_completed_prefix().len(), 3);

	let first = b.start(Kind::Container, "proj-web-1", "Restarting", now);
	let second = b.start(
		Kind::Container,
		"proj-web-1",
		"Restarting (dependency)",
		now,
	);
	assert_eq!(first, InsertedAt::Appended(3));
	assert_eq!(second, InsertedAt::Existing(3));
	assert_eq!(b.live_rows().len(), 1, "one live row for one resource");
	assert_eq!(
		b.live_rows()[0].state,
		State::Working("Restarting (dependency)".to_string())
	);
}

/// A restarted container is one resource: the summary counts it once.
#[test]
fn a_restarted_flushed_row_is_counted_once_in_the_tally() {
	let mut b = seeded();
	let now = t0();
	for (kind, name) in [
		(Kind::Network, "proj_default"),
		(Kind::Container, "proj-web-1"),
		(Kind::Container, "proj-db-1"),
	] {
		b.finish(kind, name, "Created", now);
	}
	assert_eq!(b.take_completed_prefix().len(), 3);
	b.start(Kind::Container, "proj-web-1", "Restarting", now);
	b.finish(Kind::Container, "proj-web-1", "Restarted (dependency)", now);
	assert_eq!(b.tally(), (3, 3));
}

/// The flushed anchor is history, so a live row behind it is lifted to the
/// first live position, just after the flushed boundary.
#[test]
fn start_before_lifts_a_live_row_behind_a_flushed_anchor_to_the_boundary() {
	let mut b = seeded();
	let now = t0();
	b.finish(Kind::Network, "proj_default", "Created", now);
	assert_eq!(b.take_completed_prefix().len(), 1);
	b.start(Kind::Container, "proj-db-1", "Starting", now);

	let at = b.start_before(
		Kind::Network,
		"proj_default",
		Kind::Container,
		"proj-db-1",
		"Starting",
		now,
	);
	assert_eq!(at, InsertedAt::Existing(1));
	let names: Vec<&str> = b.live_rows().iter().map(|r| r.name.as_str()).collect();
	assert_eq!(names, ["proj-db-1", "proj-web-1"]);
	assert!(
		b.take_completed_prefix().is_empty(),
		"the flushed prefix is untouched"
	);
}

/// With nothing flushed, a row behind its anchor moves in front of it.
#[test]
fn start_before_moves_a_row_in_front_of_its_anchor_when_nothing_is_flushed() {
	let mut b = seeded();
	let at = b.start_before(
		Kind::Container,
		"proj-web-1",
		Kind::Container,
		"proj-db-1",
		"Starting",
		t0(),
	);
	assert_eq!(at, InsertedAt::Existing(1));
	let names: Vec<&str> = b.live_rows().iter().map(|r| r.name.as_str()).collect();
	assert_eq!(names, ["proj_default", "proj-db-1", "proj-web-1"]);
}

/// An anchor that is not on the board appends the row.
#[test]
fn start_before_appends_when_the_anchor_is_not_on_the_board() {
	let mut b = seeded();
	let at = b.start_before(
		Kind::Container,
		"proj-missing-1",
		Kind::Container,
		"proj-x-1",
		"Creating",
		t0(),
	);
	assert_eq!(at, InsertedAt::Appended(3));
	assert_eq!(
		b.live_rows().last().map(|r| r.name.as_str()),
		Some("proj-x-1")
	);
}

/// A row already in front of its anchor is only re-stated, never moved.
#[test]
fn start_before_leaves_a_row_already_before_its_anchor_alone() {
	let mut b = seeded();
	let at = b.start_before(
		Kind::Container,
		"proj-db-1",
		Kind::Network,
		"proj_default",
		"Building",
		t0(),
	);
	assert_eq!(at, InsertedAt::Existing(0));
	let names: Vec<&str> = b.live_rows().iter().map(|r| r.name.as_str()).collect();
	assert_eq!(names, ["proj_default", "proj-web-1", "proj-db-1"]);
}
