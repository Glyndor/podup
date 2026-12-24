//! Tests of [`stopped`]. A signal is process-wide, so all the cases run one after another inside one test, and every
//! wait has a timeout.
#![cfg(unix)]

use std::process::Command;
use std::time::Duration;

use tokio::time::timeout;

use super::stopped;

/// Sends `signal` (a name such as `TERM`) to this process with `kill`. Neither std nor tokio can send a signal to a
/// process, and `libc` is not a dependency of this crate. The caller must have called [`stopped`] first: that is what
/// installs the handler, and a TERM or INT that nothing handles ends the test binary.
fn raise(signal: &str) {
	let status = Command::new("kill")
		.arg(format!("-{signal}"))
		.arg(std::process::id().to_string())
		.status()
		.expect("kill can be run");
	assert!(status.success(), "kill -{signal} failed");
}

#[test]
fn stopped_resolves_on_terminate_and_interrupt_and_only_once_one_is_raised() {
	let runtime = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.expect("a runtime starts");
	runtime.block_on(async {
		let quiet = stopped().expect("the signals can be registered");
		assert!(
			timeout(Duration::from_millis(200), quiet).await.is_err(),
			"resolved with no signal raised"
		);

		let terminate = stopped().expect("the signals can be registered");
		raise("TERM");
		timeout(Duration::from_secs(5), terminate)
			.await
			.expect("resolves after SIGTERM");

		let interrupt = stopped().expect("the signals can be registered");
		raise("INT");
		timeout(Duration::from_secs(5), interrupt)
			.await
			.expect("resolves after SIGINT");

		// The signal is raised before the future is first polled: the handler was installed when it was created.
		let early = stopped().expect("the signals can be registered");
		raise("TERM");
		tokio::task::yield_now().await;
		timeout(Duration::from_secs(5), early)
			.await
			.expect("resolves when SIGTERM was raised before the first poll");

		// A listener created after a signal was consumed does not replay that signal.
		let replayed = stopped().expect("the signals can be registered");
		assert!(
			timeout(Duration::from_millis(200), replayed).await.is_err(),
			"a new listener resolved from a signal that was already consumed"
		);
	});
}
