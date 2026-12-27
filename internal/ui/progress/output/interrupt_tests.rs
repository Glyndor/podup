use std::cell::RefCell;

use tokio::sync::mpsc::error::TryRecvError;

use super::*;

thread_local! {
	static ANSWERED: RefCell<Vec<Stop>> = const { RefCell::new(Vec::new()) };
}

/// Stands for ending the process: it records the signal instead.
fn record(stop: Stop) {
	ANSWERED.with_borrow_mut(|answered| answered.push(stop));
}

fn answered() -> Vec<Stop> {
	ANSWERED.with_borrow(Clone::clone)
}

fn registry() -> &'static Mutex<Registry> {
	Box::leak(Box::new(Mutex::new(Registry::new(record))))
}

fn deliver(registry: &Mutex<Registry>, stop: Stop) -> bool {
	lock(registry).hand_over(stop)
}

#[test]
fn a_signal_goes_to_the_one_claim_that_holds_it() {
	let registry = registry();
	let mut interrupt = claim(registry, &[Stop::Interrupt]);
	let mut terminate = claim(registry, &[Stop::Terminate]);
	assert!(deliver(registry, Stop::Interrupt));
	assert_eq!(interrupt.signals.try_recv(), Ok(Stop::Interrupt));
	assert_eq!(terminate.signals.try_recv(), Err(TryRecvError::Empty));
}

#[test]
fn a_signal_goes_to_both_claims_that_hold_it() {
	let registry = registry();
	let mut first = claim(registry, &[Stop::Interrupt]);
	let mut second = claim(registry, &[Stop::Interrupt, Stop::Terminate]);
	assert!(deliver(registry, Stop::Interrupt));
	assert_eq!(first.signals.try_recv(), Ok(Stop::Interrupt));
	assert_eq!(second.signals.try_recv(), Ok(Stop::Interrupt));
}

#[test]
fn a_signal_nobody_holds_is_the_processs_to_answer() {
	let registry = registry();
	assert!(!deliver(registry, Stop::Interrupt));
	drop(claim(registry, &[Stop::Interrupt]));
	assert!(!deliver(registry, Stop::Interrupt));
}

#[test]
fn a_claim_on_interrupt_alone_leaves_terminate_to_the_process() {
	let registry = registry();
	let _claim = claim(registry, &[Stop::Interrupt]);
	assert!(!deliver(registry, Stop::Terminate));
}

#[test]
fn a_signal_that_was_read_is_not_answered_when_the_claim_is_dropped() {
	let registry = registry();
	let mut held = claim(registry, &[Stop::Interrupt]);
	assert!(deliver(registry, Stop::Interrupt));
	assert_eq!(held.signals.try_recv(), Ok(Stop::Interrupt));
	drop(held);
	assert!(answered().is_empty());
}

#[test]
fn an_unread_signal_is_answered_once_when_the_claim_is_dropped() {
	let registry = registry();
	let held = claim(registry, &[Stop::Interrupt, Stop::Terminate]);
	assert!(deliver(registry, Stop::Terminate));
	assert!(deliver(registry, Stop::Interrupt));
	assert!(answered().is_empty(), "answered while the claim was alive");
	drop(held);
	assert_eq!(answered(), [Stop::Terminate]);
}

#[test]
fn an_unread_signal_another_claim_holds_is_left_to_it() {
	let registry = registry();
	let first = claim(registry, &[Stop::Interrupt]);
	let mut second = claim(registry, &[Stop::Interrupt]);
	assert!(deliver(registry, Stop::Interrupt));
	drop(first);
	assert!(answered().is_empty());
	assert_eq!(second.signals.try_recv(), Ok(Stop::Interrupt));
	drop(second);
	assert!(answered().is_empty());
}

#[tokio::test]
async fn a_claim_receives_the_signal_that_arrived() {
	let registry = registry();
	let mut held = claim(registry, &[Stop::Interrupt, Stop::Terminate]);
	assert!(deliver(registry, Stop::Terminate));
	assert_eq!(held.recv().await, Stop::Terminate);
}

#[test]
fn each_signal_has_the_shells_status() {
	assert_eq!(Stop::Interrupt.status(), 130);
	assert_eq!(Stop::Terminate.status(), 143);
}

#[tokio::test]
async fn a_failed_registration_is_tried_again_by_the_next_call() {
	static STATE: ListenerState = ListenerState::new();
	let failed = STATE.ensure(|| Err::<std::future::Pending<()>, _>(io::Error::other("refused")));
	assert!(failed.is_err());
	assert!(!STATE.running.load(Ordering::SeqCst));
	STATE.ensure(|| Ok(std::future::pending())).unwrap();
	assert!(STATE.running.load(Ordering::SeqCst));
}

#[test]
fn a_listener_is_started_again_once_its_runtime_has_ended() {
	static STATE: ListenerState = ListenerState::new();
	let start = || {
		let runtime = tokio::runtime::Builder::new_current_thread()
			.build()
			.unwrap();
		let mut started = false;
		runtime.block_on(async {
			for _ in 0..2 {
				STATE
					.ensure(|| {
						assert!(!started, "a second listener beside the first");
						started = true;
						Ok(std::future::pending())
					})
					.unwrap();
			}
		});
		assert!(started, "no listener was started");
		assert!(STATE.running.load(Ordering::SeqCst));
		drop(runtime);
		assert!(!STATE.running.load(Ordering::SeqCst));
	};
	start();
	start();
}

#[test]
fn outside_a_runtime_the_listener_is_refused() {
	static STATE: ListenerState = ListenerState::new();
	assert!(STATE.ensure(|| Ok(std::future::pending())).is_err());
	assert!(!STATE.running.load(Ordering::SeqCst));
}

#[test]
fn a_claim_reads_a_waiting_signal_without_waiting_for_one() {
	let registry = registry();
	let mut interrupt = claim(registry, &[Stop::Interrupt]);
	assert_eq!(interrupt.pending(), None);
	assert!(deliver(registry, Stop::Interrupt));
	assert_eq!(interrupt.pending(), Some(Stop::Interrupt));
	assert_eq!(interrupt.pending(), None);
}

const DELEGATE_CHILD: &str = "PODUP_TEST_DELEGATE_CHILD";

/// Outside a runtime the signals cannot be registered, so `delegate` fails and
/// takes no claim: the claim made for the attempt is dropped with the error.
/// The listener is process-wide, so the check runs in a child test process in
/// which no other test has run yet.
#[test]
fn delegate_outside_a_runtime_is_refused() {
	let output = std::process::Command::new(std::env::current_exe().expect("the test binary"))
		.args([
			"ui::progress::output::interrupt::tests::delegate_outside_a_runtime_child",
			"--exact",
			"--test-threads=1",
		])
		.env(DELEGATE_CHILD, "1")
		.output()
		.expect("the child test binary starts");
	assert!(
		output.status.success(),
		"the child test failed: {}",
		String::from_utf8_lossy(&output.stdout)
	);
}

/// Runs only as the child of `delegate_outside_a_runtime_is_refused`.
#[test]
fn delegate_outside_a_runtime_child() {
	if std::env::var_os(DELEGATE_CHILD).is_none() {
		return;
	}
	assert!(delegate(&[Stop::Interrupt]).is_err());
}

/// Ctrl-C and Ctrl-Break are interrupts, and the console events that end the
/// session are terminates.
#[test]
fn each_console_event_asks_for_the_stop_it_means() {
	assert_eq!(console_stop(ConsoleEvent::CtrlC), Stop::Interrupt);
	assert_eq!(console_stop(ConsoleEvent::CtrlBreak), Stop::Interrupt);
	assert_eq!(console_stop(ConsoleEvent::Close), Stop::Terminate);
	assert_eq!(console_stop(ConsoleEvent::Logoff), Stop::Terminate);
	assert_eq!(console_stop(ConsoleEvent::Shutdown), Stop::Terminate);
}

/// A claim on both stops gets Ctrl-Break and the session events, so the attach
/// wait stops the containers for them as it does for Ctrl-C.
#[test]
fn a_claim_on_both_stops_receives_the_break_and_session_events() {
	let registry = registry();
	let _claim = claim(registry, &[Stop::Interrupt, Stop::Terminate]);
	for event in [
		ConsoleEvent::CtrlC,
		ConsoleEvent::CtrlBreak,
		ConsoleEvent::Close,
		ConsoleEvent::Logoff,
		ConsoleEvent::Shutdown,
	] {
		assert!(
			deliver(registry, console_stop(event)),
			"{event:?} is taken by the claim"
		);
	}
}

/// The variable that makes the test binary the child of the console test. Its
/// value is the file the child writes once its listener is registered.
#[cfg(windows)]
const CONSOLE_CHILD: &str = "PODUP_TEST_CONSOLE_CHILD";

/// How long the console test waits for the child to register, and then for
/// the child to end after the break.
#[cfg(windows)]
const CONSOLE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

#[cfg(windows)]
#[allow(
	unsafe_code,
	reason = "test-only FFI to kernel32 to detect wine; no other way to name ntdll exports"
)]
#[link(name = "kernel32")]
unsafe extern "system" {
	fn GetModuleHandleA(name: *const u8) -> *mut std::ffi::c_void;
	fn GetProcAddress(module: *mut std::ffi::c_void, name: *const u8) -> *mut std::ffi::c_void;
}

/// Whether the test runs under wine, which does not deliver console events to
/// a process group as Windows does.
#[cfg(windows)]
#[allow(
	unsafe_code,
	reason = "test-only probe for wine through kernel32 and ntdll exports"
)]
fn under_wine() -> bool {
	// SAFETY: both names are NUL-terminated literals that live for the call,
	// and the module handle is only handed back to GetProcAddress.
	unsafe {
		let ntdll = GetModuleHandleA(c"ntdll.dll".as_ptr().cast());
		!ntdll.is_null() && !GetProcAddress(ntdll, c"wine_get_version".as_ptr().cast()).is_null()
	}
}

/// Runs only as the child of the console test below. It registers the
/// listener, reports it is ready, and waits; a break ends it through the
/// listener with the interrupt status. Run on its own it returns at once.
#[cfg(windows)]
#[test]
fn console_child_waits_for_a_break() {
	let Some(ready) = std::env::var_os(CONSOLE_CHILD) else {
		return;
	};
	let runtime = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.expect("a runtime for the child");
	runtime.block_on(async {
		ensure_started();
		std::fs::write(&ready, b"ready").expect("the child reports that it is ready");
		// Only reached when no break came: the parent then sees status 0.
		tokio::time::sleep(CONSOLE_WAIT * 3).await;
	});
}

/// A Ctrl-Break sent to the process group of a child that was started in its
/// own group ends the child through the listener, with the interrupt status,
/// within ten seconds.
#[cfg(windows)]
#[test]
#[allow(
	unsafe_code,
	reason = "test-only GenerateConsoleCtrlEvent to send Ctrl-Break to a child group"
)]
fn a_ctrl_break_to_its_own_group_ends_the_process_with_the_interrupt_status() {
	use std::os::windows::process::CommandExt;
	use std::process::Command;
	use windows_sys::Win32::System::Console::{GenerateConsoleCtrlEvent, CTRL_BREAK_EVENT};

	if under_wine() {
		eprintln!(
			"skipped a_ctrl_break_to_its_own_group_ends_the_process_with_the_interrupt_status: \
			 wine does not deliver console events to a process group"
		);
		return;
	}
	const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
	let dir = tempfile::tempdir().expect("create the test directory");
	let ready = dir.path().join("podup-console.ready");
	let mut child = Command::new(std::env::current_exe().expect("the test binary"))
		.args(["console_child_waits_for_a_break", "--test-threads=1"])
		.env(CONSOLE_CHILD, &ready)
		.creation_flags(CREATE_NEW_PROCESS_GROUP)
		.spawn()
		.expect("the child test binary starts");

	let started = std::time::Instant::now();
	while !ready.exists() {
		assert!(
			started.elapsed() < CONSOLE_WAIT,
			"the child did not register its listener in ten seconds"
		);
		assert!(
			child.try_wait().expect("the child's status").is_none(),
			"the child ended before it was ready"
		);
		std::thread::sleep(std::time::Duration::from_millis(20));
	}

	// SAFETY: the group of a child started with CREATE_NEW_PROCESS_GROUP has
	// the child's process id as its id.
	let sent = unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, child.id()) };
	assert_ne!(
		sent,
		0,
		"the break reaches the child's group: {}",
		std::io::Error::last_os_error()
	);

	let sent_at = std::time::Instant::now();
	let status = loop {
		if let Some(status) = child.try_wait().expect("the child's status") {
			break status;
		}
		if sent_at.elapsed() >= CONSOLE_WAIT {
			let _ = child.kill();
			let _ = child.wait();
			panic!("the child did not end within ten seconds of the break");
		}
		std::thread::sleep(std::time::Duration::from_millis(20));
	};
	assert_eq!(status.code(), Some(130), "the interrupt status");
}
