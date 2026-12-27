//! The process's answer to an interrupt or a terminate signal.
//!
//! One listener is the only receiver of SIGINT and SIGTERM (on a Windows
//! console, Ctrl-C, Ctrl-Break, and the close, logoff and shutdown events) in
//! the process. It starts with the first region or the first claim
//! and lives as long as the runtime it was started on. It is never released
//! earlier: tokio keeps its OS-level handler installed after the last receiver
//! is gone, so a released listener would leave the signals with nobody to act
//! on them.
//!
//! A consumer that acts on a signal itself, such as attach, the exec relay or
//! watch, holds a claim taken with [`delegate`] and is handed the signal
//! through it. With nobody holding it, the listener restores the cursor and ends
//! the process with the shell's status for the signal: 130 for an interrupt, 143
//! for a terminate. A signal that was handed to a claim and not read when the
//! claim is dropped is answered the same way, unless another claim holds it.

use std::future::Future;
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::sync::mpsc;

use super::live;

/// The signals this module answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
	/// SIGINT, or Ctrl-C and Ctrl-Break on a Windows console.
	Interrupt,
	/// SIGTERM on unix. On a Windows console: the close, logoff and shutdown
	/// events.
	Terminate,
}

impl Stop {
	/// The status a process ended by this signal reports, by the shell
	/// convention.
	#[must_use]
	pub const fn status(self) -> i32 {
		match self {
			Self::Interrupt => 130,
			Self::Terminate => 143,
		}
	}
}

/// The text printed to standard error when a signal ends the process.
static EXIT_NOTICE: Mutex<Option<String>> = Mutex::new(None);

/// Set the text a signal prints before it ends the process, or clear it with
/// `None`. A command that stops with work half done says there what to find.
pub fn set_exit_notice(text: Option<String>) {
	*EXIT_NOTICE.lock().unwrap_or_else(PoisonError::into_inner) = text;
}

/// One claim as the registry knows it.
struct Claim {
	id: u64,
	stops: &'static [Stop],
	signals: mpsc::UnboundedSender<Stop>,
}

/// The claims alive, and what answers a signal that none of them takes.
struct Registry {
	next: u64,
	claims: Vec<Claim>,
	answer: fn(Stop),
}

impl Registry {
	const fn new(answer: fn(Stop)) -> Self {
		Self {
			next: 0,
			claims: Vec::new(),
			answer,
		}
	}

	/// Whether a claim holds `stop`.
	fn holds(&self, stop: Stop) -> bool {
		self.claims.iter().any(|claim| claim.stops.contains(&stop))
	}

	/// Send `stop` to every claim that holds it. `false` when none does, so the
	/// process has to answer it.
	fn hand_over(&self, stop: Stop) -> bool {
		let mut taken = false;
		for claim in self.claims.iter().filter(|c| c.stops.contains(&stop)) {
			taken |= claim.signals.send(stop).is_ok();
		}
		taken
	}
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry::new(end_process));

fn lock(registry: &Mutex<Registry>) -> MutexGuard<'_, Registry> {
	registry.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A claim on signals, held until it is dropped.
pub struct Delegation {
	id: u64,
	registry: &'static Mutex<Registry>,
	signals: mpsc::UnboundedReceiver<Stop>,
}

impl Delegation {
	/// The next signal handed to this claim. A signal it returns is the
	/// caller's to act on: the process does nothing else with it.
	///
	/// Cancel safe: a signal that was not returned stays with the claim.
	pub async fn recv(&mut self) -> Stop {
		match self.signals.recv().await {
			Some(stop) => stop,
			// The registry keeps the sender for as long as the claim lives.
			None => std::future::pending().await,
		}
	}

	/// The signal handed to this claim and not read yet, when one is there. It
	/// does not wait: a caller that is about to drop the claim reads what has
	/// already arrived, so that no signal is left for the drop to answer.
	pub fn pending(&mut self) -> Option<Stop> {
		self.signals.try_recv().ok()
	}
}

impl Drop for Delegation {
	fn drop(&mut self) {
		let (unanswered, answer) = {
			let mut registry = lock(self.registry);
			registry.claims.retain(|claim| claim.id != self.id);
			// Signals are sent under this lock, so none can arrive here once
			// the claim is out of the list.
			let mut unanswered = None;
			while let Ok(stop) = self.signals.try_recv() {
				if unanswered.is_none() && !registry.holds(stop) {
					unanswered = Some(stop);
				}
			}
			(unanswered, registry.answer)
		};
		if let Some(stop) = unanswered {
			answer(stop);
		}
	}
}

fn claim(registry: &'static Mutex<Registry>, stops: &'static [Stop]) -> Delegation {
	let (sender, signals) = mpsc::unbounded_channel();
	let mut entries = lock(registry);
	let id = entries.next;
	entries.next += 1;
	entries.claims.push(Claim {
		id,
		stops,
		signals: sender,
	});
	drop(entries);
	Delegation {
		id,
		registry,
		signals,
	}
}

/// Hold `stops` for the caller until the returned value is dropped. While the
/// claim lasts, each of those signals is handed to it (and to every other claim
/// that holds it) instead of ending the process.
///
/// A signal that arrives and is not read before the claim is dropped ends the
/// process then, unless another claim holds it.
///
/// # Errors
///
/// The signals could not be registered, or no tokio runtime is entered. No claim
/// is taken, and the next call tries again.
pub fn delegate(stops: &'static [Stop]) -> io::Result<Delegation> {
	// The claim is in place before the listener can receive anything.
	let claim = claim(&REGISTRY, stops);
	LISTENER.ensure(register)?;
	Ok(claim)
}

#[cfg(all(test, unix))]
impl Delegation {
	/// A claim on a registry of its own, with the delivery of a signal to it,
	/// for tests that must not touch the signals of the process.
	pub(crate) fn local(stops: &'static [Stop]) -> (Self, impl Fn(Stop) -> bool) {
		let registry: &'static Mutex<Registry> =
			Box::leak(Box::new(Mutex::new(Registry::new(|_| {}))));
		(claim(registry, stops), move |stop| {
			lock(registry).hand_over(stop)
		})
	}
}

/// Restore the cursor, print the exit notice and end the process.
fn end_process(stop: Stop) {
	live::restore_cursor();
	let notice = EXIT_NOTICE
		.lock()
		.unwrap_or_else(PoisonError::into_inner)
		.clone();
	if let Some(text) = notice {
		let _ = crate::ui::errln!("{text}");
	}
	std::process::exit(stop.status());
}

/// What the listener does with a signal: hand it to its claims, or answer it.
/// The decision is taken under the lock, and the answer runs outside it.
fn arrived(stop: Stop) {
	let answer = {
		let registry = lock(&REGISTRY);
		(!registry.hand_over(stop)).then_some(registry.answer)
	};
	if let Some(answer) = answer {
		answer(stop);
	}
}

/// Whether a listener task is running.
struct ListenerState {
	/// Held while a listener is started, so only one is.
	starting: Mutex<()>,
	/// Cleared by the task's guard when the task ends, however it ends, so this
	/// reports the task itself and not only the start.
	running: AtomicBool,
}

static LISTENER: ListenerState = ListenerState::new();

/// Clears [`ListenerState::running`] when the listener task is dropped.
struct Listening(&'static AtomicBool);

impl Drop for Listening {
	fn drop(&mut self) {
		self.0.store(false, Ordering::SeqCst);
	}
}

impl ListenerState {
	const fn new() -> Self {
		Self {
			starting: Mutex::new(()),
			running: AtomicBool::new(false),
		}
	}

	/// Start the task `register` returns on the current runtime, unless one is
	/// running. A failure leaves nothing running, so a later call tries again.
	fn ensure<F>(&'static self, register: impl FnOnce() -> io::Result<F>) -> io::Result<()>
	where
		F: Future<Output = ()> + Send + 'static,
	{
		let _starting = self.starting.lock().unwrap_or_else(PoisonError::into_inner);
		if self.running.load(Ordering::SeqCst) {
			return Ok(());
		}
		let runtime = tokio::runtime::Handle::try_current().map_err(io::Error::other)?;
		let listen = register()?;
		spawn_listener(&runtime, &self.running, listen);
		Ok(())
	}
}

/// Spawn `listen` as the listener task. The task's guard is moved into it, so the
/// flag clears when the task is dropped, even before it has run.
fn spawn_listener(
	runtime: &tokio::runtime::Handle,
	running: &'static AtomicBool,
	listen: impl Future<Output = ()> + Send + 'static,
) {
	running.store(true, Ordering::SeqCst);
	let guard = Listening(running);
	runtime.spawn(async move {
		let _guard = guard;
		listen.await;
	});
}

#[cfg(test)]
thread_local! {
	static REGION_STARTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many times a region on this thread has asked for the listener.
#[cfg(test)]
pub(super) fn region_starts() -> usize {
	REGION_STARTS.get()
}

/// Start the listener for a region, unless it is running.
pub(super) fn ensure_started() {
	#[cfg(test)]
	REGION_STARTS.set(REGION_STARTS.get() + 1);
	if let Err(e) = LISTENER.ensure(register) {
		tracing::warn!("cannot listen for the signals that stop podup: {e}");
	}
}

/// Register for the signals now, and return the task that receives them.
#[cfg(unix)]
fn register() -> io::Result<impl Future<Output = ()> + Send + 'static> {
	use tokio::signal::unix::{signal, SignalKind};
	let mut interrupt = signal(SignalKind::interrupt())?;
	let mut terminate = signal(SignalKind::terminate())?;
	Ok(async move {
		loop {
			let stop = tokio::select! {
				got = interrupt.recv() => got.map(|()| Stop::Interrupt),
				got = terminate.recv() => got.map(|()| Stop::Terminate),
			};
			match stop {
				Some(stop) => arrived(stop),
				None => return,
			}
		}
	})
}

/// A console event that reaches the process on Windows.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConsoleEvent {
	CtrlC,
	CtrlBreak,
	Close,
	Logoff,
	Shutdown,
}

/// What a console event asks of the process. Ctrl-C and Ctrl-Break are an
/// interrupt. Closing the console, logging off and shutting down end the
/// session, so they are a terminate.
#[cfg(any(windows, test))]
const fn console_stop(event: ConsoleEvent) -> Stop {
	match event {
		ConsoleEvent::CtrlC | ConsoleEvent::CtrlBreak => Stop::Interrupt,
		ConsoleEvent::Close | ConsoleEvent::Logoff | ConsoleEvent::Shutdown => Stop::Terminate,
	}
}

/// Register for the console events now, and return the task that receives them.
/// Windows ends the process a few seconds after a close, logoff or shutdown
/// event, whatever the task has done by then.
#[cfg(windows)]
fn register() -> io::Result<impl Future<Output = ()> + Send + 'static> {
	use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};

	let mut c = ctrl_c()?;
	let mut brk = ctrl_break()?;
	let mut close = ctrl_close()?;
	let mut logoff = ctrl_logoff()?;
	let mut shutdown = ctrl_shutdown()?;
	Ok(async move {
		loop {
			let event = tokio::select! {
				got = c.recv() => got.map(|()| ConsoleEvent::CtrlC),
				got = brk.recv() => got.map(|()| ConsoleEvent::CtrlBreak),
				got = close.recv() => got.map(|()| ConsoleEvent::Close),
				got = logoff.recv() => got.map(|()| ConsoleEvent::Logoff),
				got = shutdown.recv() => got.map(|()| ConsoleEvent::Shutdown),
			};
			match event {
				Some(event) => arrived(console_stop(event)),
				None => return,
			}
		}
	})
}

#[cfg(test)]
#[path = "interrupt_tests.rs"]
mod tests;
