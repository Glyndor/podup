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

/// Outside a runtime the signals cannot be registered, so `delegate` fails and
/// takes no claim: the claim made for the attempt is dropped with the error.
#[test]
fn delegate_outside_a_runtime_is_refused() {
	assert!(delegate(&[Stop::Interrupt]).is_err());
}
