//! The end of a multi-stream wait: a container that exits gives its own phase,
//! unless a signal is already waiting on the claim, which gives `Interrupted`.

use futures_util::stream::FuturesUnordered;

use super::{first_exit, wait_for_phase, Phase, StreamEnd};
use crate::ui::progress::{Delegation, Stop};

/// A signal waiting at the exit of a container is the caller's to act on first:
/// the phase is `Interrupted`, so the caller stops the other containers too.
#[test]
fn a_signal_waiting_at_a_container_exit_gives_interrupted() {
	let (mut signals, deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	assert!(deliver(Stop::Terminate));
	let phase = first_exit(&mut signals, "web".to_string(), "proj-web-1".to_string());
	assert!(matches!(phase, Phase::Interrupted));
}

/// With no signal waiting, a container's exit is the first exit as before.
#[test]
fn a_container_exit_with_no_signal_waiting_gives_first_exited() {
	let (mut signals, _deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	let phase = first_exit(&mut signals, "web".to_string(), "proj-web-1".to_string());
	assert!(matches!(
		phase,
		Phase::FirstExited { ref trigger_container, .. } if trigger_container == "proj-web-1"
	));
}

/// The claim on the signals outlives the wait: a signal that arrives after a
/// container's exit ended the wait is still held for the caller's teardown.
#[tokio::test]
async fn the_claim_outlives_the_wait_so_a_signal_after_it_is_held() {
	let (mut signals, deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	let streams = FuturesUnordered::new();
	streams.push(futures_util::future::ready((
		"web".to_string(),
		"proj-web-1".to_string(),
		StreamEnd::ContainerStopped,
	)));
	let phase = wait_for_phase(&mut signals, streams, true, false).await;
	assert!(
		matches!(phase, Phase::FirstExited { .. }),
		"the wait did not end with the exit"
	);
	assert!(
		deliver(Stop::Interrupt),
		"the claim was dropped with the wait"
	);
	assert!(signals.pending().is_some());
}

/// The phase a wait ends in when its one stream of `web` ends with `ends`, the
/// container `proj-web-1`.
async fn phase_when_the_stream_ends(
	ends: Vec<super::StreamEnd>,
	abort_on_exit: bool,
	abort_on_failure: bool,
) -> Phase {
	let streams: FuturesUnordered<_> = ends
		.into_iter()
		.map(|end| async move { ("web".to_string(), "proj-web-1".to_string(), end) })
		.collect();
	let (mut signals, _deliver) = Delegation::local(&[Stop::Interrupt, Stop::Terminate]);
	wait_for_phase(&mut signals, streams, abort_on_exit, abort_on_failure).await
}

/// A stream that ends with its container stopped, with no abort asked for, ends the
/// wait as all ended and not broken; a stream that breaks while its container runs
/// also ends it, as broken; a failed stream with the failure abort asked for is the
/// first exit of its service and container.
#[tokio::test]
async fn a_wait_ends_by_the_phase_its_streams_end_in() {
	let phase =
		phase_when_the_stream_ends(vec![super::StreamEnd::ContainerStopped], false, false).await;
	assert!(
		matches!(phase, Phase::AllEnded { saw_break: false }),
		"a stopped container with no abort ends the wait as all ended"
	);
	let phase = phase_when_the_stream_ends(vec![super::StreamEnd::Broke], false, false).await;
	assert!(
		matches!(phase, Phase::AllEnded { saw_break: true }),
		"a broken stream still ends the wait, marked as broken"
	);
	let phase = phase_when_the_stream_ends(vec![super::StreamEnd::Failed], false, true).await;
	assert!(
		matches!(
			phase,
			Phase::FirstExited { ref trigger_service, ref trigger_container }
				if trigger_service == "web" && trigger_container == "proj-web-1"
		),
		"a failed container with the failure abort is the first exit"
	);
}
