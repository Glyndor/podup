//! Where log lines go. The server runs every connection on one thread, so it must never wait for whoever reads its
//! output: lines go into a bounded queue, a thread of its own writes them, and a line that finds the queue full is
//! dropped and counted.

use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::log::Line;

/// How many lines wait for the writer before new ones are dropped.
pub const QUEUE: usize = 1024;

/// How long the writer waits before it tries a failed line again, in the `Stop` mode.
const RETRY: Duration = Duration::from_secs(1);

/// How many `Interrupted` answers in a row one write of a line may get before the write is given up.
const MAX_INTERRUPTED: usize = 100;

/// What a line that cannot be written means, for a sink made with [`Sink::to_mode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
	/// The line is lost and counted. A write that got part way may already have put some of the line in the output; the
	/// rest is not written, since the line is not tried again.
	Drop,
	/// The line is kept and written again, once a second, while a handle is alive. Once every handle is gone the line
	/// gets one last attempt; if that fails, the line and the lines still queued are counted as dropped and the writer
	/// thread ends. The sink is unhealthy until lines are written again, and for good once the writer thread has ended.
	/// A `Stop` sink finds its output broken only when it has a line to write: a policy that wants every request recorded
	/// needs `log all`, or the filter keeps serving the requests it does not write down.
	Stop,
}

/// The sending side. Cloning it gives another handle on the same queue.
#[derive(Debug, Clone)]
pub struct Sink {
	queue: SyncSender<String>,
	dropped: Arc<AtomicU64>,
	/// False once the writer thread has ended. Checked and used under the same lock, so a line is either queued before
	/// the writer closes the queue and counted by the writer, or counted by the sender.
	writer_up: Arc<Mutex<bool>>,
	/// False while a `Stop` sink cannot get its lines out. Only a `Stop` sink ever clears it.
	healthy: Arc<AtomicBool>,
	/// Counts every line that could not be queued. The writer compares it before and after a write, so a drop during
	/// that write keeps the sink unhealthy until a line that started after the drop is out.
	drop_epoch: Arc<AtomicU64>,
	mode: Option<Mode>,
	/// One clone per handle. The writer thread keeps a weak reference, so it sees when the last handle is gone.
	#[expect(
		dead_code,
		reason = "only its count matters: the writer thread reads it through a weak reference"
	)]
	alive: Arc<()>,
}

impl Sink {
	/// Starts the thread that writes to `out` and returns the handle to send lines with, and the thread. The thread
	/// ends once every handle is gone and the queue is empty, or once the writer fails: then the lines still queued
	/// are counted as dropped (see [`Sink::dropped`]). A line whose write fails is counted as dropped too. A line that
	/// got part way out may stay partly in the output, since it is not written again.
	pub fn to<W: Write + Send + 'static>(out: W) -> (Sink, JoinHandle<()>) {
		Sink::with_queue(out, QUEUE)
	}

	/// The same with a queue of `queue` lines. Panics if `queue` is zero, before the thread starts: a queue of zero is a
	/// hand-off that only succeeds while the thread is already waiting, so it would drop lines by timing.
	pub fn with_queue<W: Write + Send + 'static>(out: W, queue: usize) -> (Sink, JoinHandle<()>) {
		Sink::start(out, queue, None)
	}

	/// A sink that does something about lines it cannot write. [`Sink::to`] counts them as dropped, as `Mode::Drop`
	/// does; `Mode::Stop` keeps the line, writes the rest of it again, and reports itself unhealthy meanwhile (see
	/// [`Sink::healthy`]). Each line is written exactly once, in order, whatever the failures.
	pub fn to_mode<W: Write + Send + 'static>(out: W, mode: Mode) -> (Sink, JoinHandle<()>) {
		Sink::start(out, QUEUE, Some(mode))
	}

	fn start<W: Write + Send + 'static>(
		out: W,
		queue: usize,
		mode: Option<Mode>,
	) -> (Sink, JoinHandle<()>) {
		assert!(
			queue > 0,
			"a queue of zero drops every line the writer is busy with"
		);
		let (sender, receiver) = sync_channel(queue);
		let dropped = Arc::new(AtomicU64::new(0));
		let writer_up = Arc::new(Mutex::new(true));
		let healthy = Arc::new(AtomicBool::new(true));
		let drop_epoch = Arc::new(AtomicU64::new(0));
		let alive = Arc::new(());
		let owned = Queue {
			lines: receiver,
			dropped: Arc::clone(&dropped),
			writer_up: Arc::clone(&writer_up),
			in_hand: false,
			healthy: Arc::clone(&healthy),
			drop_epoch: Arc::clone(&drop_epoch),
			mode,
			handles: Arc::downgrade(&alive),
		};
		let writer = std::thread::spawn(move || write_lines(out, owned));
		(
			Sink {
				queue: sender,
				dropped,
				writer_up,
				healthy,
				drop_epoch,
				mode,
				alive,
			},
			writer,
		)
	}

	/// Queues one line, which must end with a line feed. Never waits for the writer: it only takes a short lock to see
	/// whether the writer is still up. A line that cannot be queued, because the queue is full or the writer thread
	/// has ended, is dropped and always counted.
	pub fn send(&self, line: String) {
		let writer_up = lock(&self.writer_up);
		if !*writer_up || self.queue.try_send(line).is_err() {
			self.dropped.fetch_add(1, Ordering::Relaxed);
			self.drop_epoch.fetch_add(1, Ordering::SeqCst);
			if self.mode == Some(Mode::Stop) {
				self.healthy.store(false, Ordering::Relaxed);
			}
		}
	}

	/// Whether lines are getting out. Always true unless the mode is `Stop`. A `Stop` sink turns false on a line that
	/// cannot be queued or written, true again once a line is written, and stays false once the writer thread has
	/// ended.
	pub fn healthy(&self) -> bool {
		self.healthy.load(Ordering::Relaxed)
	}

	/// Lines dropped and not yet reported in the output. A report takes its count away only once the report line has been
	/// written in full; a report that fails with an error, or that panics the writer, leaves the count in place. Once the
	/// writer thread has ended no report is written any more, so the count only grows: it holds the lines dropped and not
	/// reported, the lines the writer lost with its queue (the one it was writing included), and every line sent after
	/// that.
	pub fn dropped(&self) -> u64 {
		self.dropped.load(Ordering::Relaxed)
	}
}

/// Locks the flag. The flag is a plain boolean, so a lock poisoned by a panic still holds a valid value.
fn lock(flag: &Mutex<bool>) -> MutexGuard<'_, bool> {
	flag.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the writer thread owns besides its output: the receiving end, and whether a line is out of the queue and not
/// yet written. Dropped when the thread ends for any reason, a panic included. Then it closes the queue to new lines
/// and counts every line it still holds.
struct Queue {
	lines: Receiver<String>,
	dropped: Arc<AtomicU64>,
	writer_up: Arc<Mutex<bool>>,
	in_hand: bool,
	healthy: Arc<AtomicBool>,
	drop_epoch: Arc<AtomicU64>,
	mode: Option<Mode>,
	/// Weak, so it does not keep the handles alive. Dead once every handle is gone.
	handles: Weak<()>,
}

impl Drop for Queue {
	fn drop(&mut self) {
		let mut writer_up = lock(&self.writer_up);
		*writer_up = false;
		// Nothing is written after this, so a `Stop` sink never recovers.
		if self.mode == Some(Mode::Stop) {
			self.healthy.store(false, Ordering::Relaxed);
		}
		let queued = u64::try_from(self.lines.try_iter().count()).unwrap_or(u64::MAX);
		let lost = u64::from(self.in_hand).saturating_add(queued);
		self.dropped.fetch_add(lost, Ordering::Relaxed);
	}
}

/// The time now, in whole seconds since the Unix epoch; zero if the clock is before it.
pub fn now_secs() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |since| since.as_secs())
}

/// Writes the bytes of `line` from `*written` on, and flushes once the line is out. `*written` moves on with every byte
/// that goes out, so a call after a failed one resumes where the line got and never repeats a byte. The flush is best
/// effort: a line that went out in full is written, whatever the flush says, so only an error of the write is returned.
fn write_rest<W: Write>(out: &mut W, line: &[u8], written: &mut usize) -> std::io::Result<()> {
	let mut interrupted = 0usize;
	while *written < line.len() {
		match out.write(&line[*written..]) {
			Ok(0) => return Err(std::io::ErrorKind::WriteZero.into()),
			Ok(taken) => {
				interrupted = 0;
				*written = written.saturating_add(taken).min(line.len());
			}
			Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
				interrupted += 1;
				if interrupted > MAX_INTERRUPTED {
					return Err(error);
				}
			}
			Err(error) => return Err(error),
		}
	}
	let _ = out.flush();
	Ok(())
}

/// Writes `line` in the `Stop` mode until it is out, starting from `*written`. While a handle is alive a failed try is
/// followed by a wait of [`RETRY`] and another try. A try that starts once every handle is gone is the last one: when
/// it fails, the line is given up and the function returns false. Returns true when the line is out in full.
fn retry_until_out<W: Write>(out: &mut W, line: &str, written: &mut usize, queue: &Queue) -> bool {
	loop {
		let last = queue.handles.strong_count() == 0;
		if write_rest(out, line.as_bytes(), written).is_ok() {
			return true;
		}
		queue.healthy.store(false, Ordering::Relaxed);
		if last {
			return false;
		}
		std::thread::sleep(RETRY);
	}
}

/// Writes every line that arrives until every sender is gone, reporting the lines dropped and not yet reported ahead of
/// each line. A line whose write fails is counted as dropped, except in the `Stop` mode: there it is kept, the sink is
/// marked unhealthy, and the rest of it is tried again every [`RETRY`] while a handle is alive. Once every handle is
/// gone the line gets one last try, and if that fails the thread ends without a report: the line in hand and the lines
/// still queued are counted by [`Queue`]'s drop. A line written in part in the other mode is not written again, so the
/// output may keep part of it. A reader that went away still lets the queue empty, because each line is counted and
/// taken off the queue.
fn write_lines<W: Write>(mut out: W, mut queue: Queue) {
	while let Ok(line) = queue.lines.recv() {
		queue.in_hand = true;
		report_dropped(&mut out, &queue.dropped);
		let mut written = 0;
		if queue.mode == Some(Mode::Stop) {
			let epoch = queue.drop_epoch.load(Ordering::SeqCst);
			if !retry_until_out(&mut out, &line, &mut written, &queue) {
				return;
			}
			// A line that was in flight while a sender dropped another one does not clear the mark: the epoch moved. Only
			// a line that started after the last drop sets it back. Checked under the lock a sender holds.
			let _up = lock(&queue.writer_up);
			if queue.drop_epoch.load(Ordering::SeqCst) == epoch {
				queue.healthy.store(true, Ordering::Relaxed);
			}
		} else if write_rest(&mut out, line.as_bytes(), &mut written).is_err() {
			queue.dropped.fetch_add(1, Ordering::Relaxed);
		}
		queue.in_hand = false;
	}
	report_dropped(&mut out, &queue.dropped);
	let _ = out.flush();
}

/// Writes the count of dropped lines as one line when it is above zero. The count leaves the sink only after that line
/// has been written in full. If the write returns an error, or the writer panics while writing, the count stays and
/// the caller's cleanup or a later report accounts for it. A write that fails part way may already have put some bytes
/// out, and then a later report repeats the count. Only this thread takes counts away and senders only add to them, so
/// the count read here is still there to be taken away afterwards.
fn report_dropped<W: Write>(out: &mut W, dropped: &AtomicU64) {
	let count = dropped.load(Ordering::Relaxed);
	if count > 0 {
		let line = Line::new(now_secs())
			.text("event", "dropped")
			.number("lines", count)
			.finish();
		// Through `write_rest`, not `write_all`: the std version retries `Interrupted` without a bound.
		if write_rest(out, line.as_bytes(), &mut 0).is_ok() {
			dropped.fetch_sub(count, Ordering::Relaxed);
		}
	}
}

#[cfg(test)]
#[path = "sink_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "sink_count_tests.rs"]
mod count_tests;

#[cfg(test)]
#[path = "sink_mode_tests.rs"]
mod mode_tests;

#[cfg(test)]
#[path = "sink_order_tests.rs"]
mod order_tests;
