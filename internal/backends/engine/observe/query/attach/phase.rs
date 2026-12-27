use futures_util::stream::FuturesUnordered;
use futures_util::StreamExt;

use crate::ui::progress::{delegate, Delegation, Stop};

/// How one stream of `attach_logs_with_options` ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StreamEnd {
	/// The stream's transport died while its container was still running: a
	/// truncated live read, not a finished one (#1104).
	Broke,
	/// The container is stopped (clean end or transport died *because* the
	/// container stopped). The abort path treats this as the trigger.
	ContainerStopped,
	/// The container stopped with a non-zero exit status. Only produced when
	/// failures are being watched for (`--abort-on-container-failure`).
	Failed,
}

/// What the multi-stream wait returned before the outer code acts on it.
pub(super) enum Phase {
	/// SIGINT/SIGTERM arrived.
	Interrupted,
	/// Every stream finished. `saw_break` is true if any one of them ended
	/// with a truncated read, which makes the outcome `StreamBroke` rather
	/// than `StreamsEnded`.
	AllEnded { saw_break: bool },
	/// `abort_on_container_exit` is set and the named stream finished while
	/// its container was stopped, the first container to exit. The outer
	/// code stops the rest and reports the exit code.
	FirstExited {
		trigger_service: String,
		trigger_container: String,
	},
}

/// The phase a container's exit gives. A signal that arrived while the wait was
/// returning is read first and gives `Interrupted`: the caller then stops the
/// other containers as it does for any interrupt, and the claim is not dropped
/// with that signal unread.
fn first_exit(
	signals: &mut Delegation,
	trigger_service: String,
	trigger_container: String,
) -> Phase {
	if signals.pending().is_some() {
		return Phase::Interrupted;
	}
	Phase::FirstExited {
		trigger_service,
		trigger_container,
	}
}

/// Wait for the phase of the attach. The signals are held by the claim this
/// returns with the phase, and the caller keeps it until its teardown has ended:
/// a signal during the teardown is then held, not answered by the process.
pub(super) async fn wait_for_phase(
	streams: FuturesUnordered<impl futures_util::Future<Output = (String, String, StreamEnd)>>,
	abort_on_container_exit: bool,
	abort_on_container_failure: bool,
) -> (Phase, Delegation) {
	let mut signals =
		delegate(&[Stop::Interrupt, Stop::Terminate]).expect("SIGINT and SIGTERM handlers");
	let phase = wait_phase(
		&mut signals,
		streams,
		abort_on_container_exit,
		abort_on_container_failure,
	)
	.await;
	(phase, signals)
}

/// The wait of [`wait_for_phase`], on the claim the caller holds.
async fn wait_phase(
	signals: &mut Delegation,
	mut streams: FuturesUnordered<impl futures_util::Future<Output = (String, String, StreamEnd)>>,
	abort_on_container_exit: bool,
	abort_on_container_failure: bool,
) -> Phase {
	let mut saw_break = false;
	loop {
		tokio::select! {
			biased;
			_ = signals.recv() => return Phase::Interrupted,
			next = streams.next() => match next {
				None => return Phase::AllEnded { saw_break },
				Some((svc, cname, end)) => match end {
					StreamEnd::Broke => saw_break = true,
					StreamEnd::ContainerStopped if abort_on_container_exit => {
						return first_exit(signals, svc, cname);
					}
					StreamEnd::Failed if abort_on_container_exit || abort_on_container_failure => {
						return first_exit(signals, svc, cname);
					}
					// Without `--abort-on-container-exit` a container stopping
					// mid-stream is not an event: we keep waiting for the
					// others, and the loop terminates with `AllEnded` when
					// they all finish on their own.
					StreamEnd::ContainerStopped | StreamEnd::Failed => {}
				},
			},
		}
	}
}

#[cfg(all(test, unix))]
#[path = "phase_tests.rs"]
mod tests;
