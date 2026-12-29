//! Tests of the pure state of the end of input, which run on every platform:
//! which shutdown sends the empty message, that the message waits until the other
//! end has read the data, and that no other write is empty.
use super::{
	advance, end_step_for, may_write, session_is_over, shutdown_action, start_phase,
	write_after_end, EndPhase, EndStep, Shutdown,
};
use std::io::ErrorKind;

/// Nothing written since the pipe was opened or the last drain: the end is sent
/// at once, with no wait for the other end.
#[test]
fn a_shutdown_with_nothing_written_sends_the_end_without_a_drain() {
	assert_eq!(start_phase(false), EndPhase::SendingEnd);
}

/// Data accepted by the pipe since the last drain: the shutdown waits for the
/// pipe to take writes again, then drains.
#[test]
fn a_shutdown_after_writes_waits_before_it_drains() {
	assert_eq!(start_phase(true), EndPhase::AwaitingWritable);
}

/// Every error code of a failed step ends the shutdown in `Sent`, from every
/// phase, so `poll_shutdown` is never pending after a cancelled or failed flush.
/// The session-over codes are the ones that send nothing; the others are
/// returned to the caller.
#[test]
fn every_failed_flush_ends_the_shutdown_from_every_phase() {
	let phases = [
		EndPhase::Idle,
		EndPhase::AwaitingWritable,
		EndPhase::Draining,
		EndPhase::SendingEnd,
		EndPhase::Sent,
	];
	for code in [
		Some(109),
		Some(232),
		Some(233),
		Some(995),
		Some(5),
		Some(87),
		Some(1460),
		None,
	] {
		let step = end_step_for(code);
		assert_eq!(
			step == EndStep::SessionOver,
			session_is_over(code),
			"code {code:?}"
		);
		for phase in phases {
			assert_eq!(advance(phase, step), EndPhase::Sent, "code {code:?}");
		}
	}
	assert_eq!(end_step_for(Some(5)), EndStep::Failed);
	assert_eq!(end_step_for(None), EndStep::Failed);
}

/// A message-mode pipe that has not been shut down sends the end of input.
#[test]
fn a_message_pipe_sends_the_end_once() {
	assert_eq!(shutdown_action(true, EndPhase::Idle), Shutdown::SendEnd);
}

/// A byte-mode pipe cannot carry the end of input, so none is sent.
#[test]
fn a_byte_pipe_sends_no_end() {
	assert_eq!(
		shutdown_action(false, EndPhase::Idle),
		Shutdown::NotSignalable
	);
}

/// Once the end was sent, a second shutdown sends nothing, in either mode.
#[test]
fn a_second_shutdown_sends_nothing() {
	assert_eq!(shutdown_action(true, EndPhase::Sent), Shutdown::AlreadySent);
	assert_eq!(
		shutdown_action(false, EndPhase::Sent),
		Shutdown::AlreadySent
	);
}

/// A shutdown that is still draining goes on; a second call does not start over.
#[test]
fn a_shutdown_in_progress_goes_on() {
	for phase in [
		EndPhase::AwaitingWritable,
		EndPhase::Draining,
		EndPhase::SendingEnd,
	] {
		assert_eq!(shutdown_action(true, phase), Shutdown::SendEnd);
	}
}

/// The phases follow the order: wait for writable, drain, send the end, done.
#[test]
fn the_end_of_input_goes_through_every_phase_in_order() {
	let steps = [EndStep::Writable, EndStep::Drained, EndStep::EndWritten];
	let mut phase = start_phase(true);
	let mut seen = vec![EndPhase::Idle, phase];
	for step in steps {
		phase = advance(phase, step);
		seen.push(phase);
	}
	assert_eq!(
		seen,
		[
			EndPhase::Idle,
			EndPhase::AwaitingWritable,
			EndPhase::Draining,
			EndPhase::SendingEnd,
			EndPhase::Sent,
		]
	);
}

/// A step that comes before its phase, or is repeated, changes nothing: the
/// drain is never skipped and never started twice.
#[test]
fn a_step_out_of_order_changes_nothing() {
	assert_eq!(advance(EndPhase::Idle, EndStep::Drained), EndPhase::Idle);
	assert_eq!(advance(EndPhase::Idle, EndStep::EndWritten), EndPhase::Idle);
	assert_eq!(
		advance(EndPhase::AwaitingWritable, EndStep::Drained),
		EndPhase::AwaitingWritable
	);
	assert_eq!(
		advance(EndPhase::Draining, EndStep::Writable),
		EndPhase::Draining
	);
	assert_eq!(advance(EndPhase::Sent, EndStep::Drained), EndPhase::Sent);
}

/// When the other end is gone, the session is over from any phase, and the end
/// is marked as sent so that nothing is written after it.
#[test]
fn the_session_ending_from_any_phase_marks_the_end_sent() {
	for phase in [
		EndPhase::Idle,
		EndPhase::AwaitingWritable,
		EndPhase::Draining,
		EndPhase::SendingEnd,
	] {
		assert_eq!(advance(phase, EndStep::SessionOver), EndPhase::Sent);
	}
}

/// The Windows codes that mean the session is over: a broken pipe, no data, a
/// pipe that is not connected, and a flush that a drop cancelled. Any other
/// code is a failure to report.
#[test]
fn the_codes_that_mean_the_session_is_over() {
	for code in [109, 232, 233, 995] {
		assert!(session_is_over(Some(code)), "code {code}");
	}
	for code in [5, 6, 87, 1460] {
		assert!(!session_is_over(Some(code)), "code {code}");
	}
	assert!(!session_is_over(None));
}

/// An empty buffer is never written, because an empty message ends the input.
#[test]
fn an_empty_write_is_refused() {
	assert!(!may_write(0));
	assert!(may_write(1));
	assert!(may_write(8 * 1024));
}

/// A write of data once the drain has started is a broken pipe: the other end
/// is about to end its input, so the bytes would be lost. An empty write and a
/// write before the drain are not refused.
#[test]
fn a_write_of_data_after_the_end_of_input_is_a_broken_pipe() {
	assert_eq!(write_after_end(true, 3), Some(ErrorKind::BrokenPipe));
	assert_eq!(write_after_end(true, 0), None);
	assert_eq!(write_after_end(false, 3), None);
}
