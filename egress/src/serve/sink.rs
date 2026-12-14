//! Where log lines go. The server runs every connection on one thread, so it must never wait for whoever reads its
//! output: lines go into a bounded queue, a thread of its own writes them, and a line that finds the queue full is
//! dropped and counted.

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender, TrySendError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::log::Line;

/// How many lines wait for the writer before new ones are dropped.
pub const QUEUE: usize = 1024;

/// The sending side. Cloning it gives another handle on the same queue.
#[derive(Debug, Clone)]
pub struct Sink {
	queue: SyncSender<String>,
	dropped: Arc<AtomicU64>,
}

impl Sink {
	/// Starts the thread that writes to `out` and returns the handle to send lines with, and the thread. The thread
	/// ends once every handle is gone and the queue is empty.
	pub fn to<W: Write + Send + 'static>(out: W) -> (Sink, JoinHandle<()>) {
		Sink::with_queue(out, QUEUE)
	}

	/// The same with a queue of `queue` lines.
	pub(crate) fn with_queue<W: Write + Send + 'static>(
		out: W,
		queue: usize,
	) -> (Sink, JoinHandle<()>) {
		let (sender, receiver) = sync_channel(queue);
		let dropped = Arc::new(AtomicU64::new(0));
		let counter = Arc::clone(&dropped);
		let writer = std::thread::spawn(move || write_lines(out, &receiver, &counter));
		(
			Sink {
				queue: sender,
				dropped,
			},
			writer,
		)
	}

	/// Queues one line, which must end with a line feed. Never waits: with the queue full the line is dropped and
	/// counted.
	pub fn send(&self, line: String) {
		if let Err(TrySendError::Full(_)) = self.queue.try_send(line) {
			self.dropped.fetch_add(1, Ordering::Relaxed);
		}
	}

	/// Lines dropped and not yet reported in the output.
	pub fn dropped(&self) -> u64 {
		self.dropped.load(Ordering::Relaxed)
	}
}

/// The time now, in whole seconds since the Unix epoch; zero if the clock is before it.
pub fn now_secs() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |since| since.as_secs())
}

/// Writes every line that arrives until every sender is gone, reporting the lines dropped since the last report
/// ahead of each line. Write errors are ignored, so a reader that went away still lets the queue empty.
fn write_lines<W: Write>(mut out: W, lines: &Receiver<String>, dropped: &AtomicU64) {
	while let Ok(line) = lines.recv() {
		report_dropped(&mut out, dropped);
		let _ = out.write_all(line.as_bytes());
		let _ = out.flush();
	}
	report_dropped(&mut out, dropped);
	let _ = out.flush();
}

/// Takes the count of dropped lines and, when it is above zero, writes it as one line.
fn report_dropped<W: Write>(out: &mut W, dropped: &AtomicU64) {
	let count = dropped.swap(0, Ordering::Relaxed);
	if count > 0 {
		let line = Line::new(now_secs())
			.text("event", "dropped")
			.number("lines", count)
			.finish();
		let _ = out.write_all(line.as_bytes());
	}
}

#[cfg(test)]
#[path = "sink_tests.rs"]
mod tests;
