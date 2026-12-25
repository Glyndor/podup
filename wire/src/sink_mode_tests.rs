use super::*;

use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::Instant;

/// A writer that fails while `broken` is set, and keeps what it took.
#[derive(Clone, Default)]
struct Flaky {
	broken: Arc<AtomicBool>,
	out: Arc<Mutex<Vec<u8>>>,
}

impl Write for Flaky {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		if self.broken.load(Ordering::Relaxed) {
			return Err(std::io::ErrorKind::BrokenPipe.into());
		}
		self.out.lock().unwrap().extend_from_slice(buf);
		Ok(buf.len())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

/// A writer that announces its first write and holds it until the test drops or uses the gate.
struct Held {
	gate: Option<Receiver<()>>,
	entered: Sender<()>,
}

impl Write for Held {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		if let Some(gate) = self.gate.take() {
			let _ = self.entered.send(());
			let _ = gate.recv();
		}
		Ok(buf.len())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

/// A writer that panics on a line that starts with "boom", which ends its thread.
struct Fragile;

impl Write for Fragile {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		assert!(!buf.starts_with(b"boom"), "the writer gives up");
		Ok(buf.len())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

fn until(what: impl Fn() -> bool) {
	let end = Instant::now() + Duration::from_secs(10);
	while !what() {
		assert!(Instant::now() < end, "not within 10 s");
		thread::sleep(Duration::from_millis(10));
	}
}

/// Ends the writer of a sink in `mode` and gives the sink, with one line sent after that.
fn without_writer(mode: Mode) -> Sink {
	let (sink, writer) = Sink::to_mode(Fragile, mode);
	sink.send("boom\n".to_string());
	assert!(writer.join().is_err());
	sink.send("after\n".to_string());
	sink
}

#[test]
fn stop_is_unhealthy_until_the_line_gets_out() {
	let writer = Flaky::default();
	writer.broken.store(true, Ordering::Relaxed);
	let (sink, handle) = Sink::to_mode(writer.clone(), Mode::Stop);
	sink.send("one\n".to_string());
	until(|| !sink.healthy());
	writer.broken.store(false, Ordering::Relaxed);
	until(|| sink.healthy());
	drop(sink);
	handle.join().unwrap();
	assert_eq!(*writer.out.lock().unwrap(), b"one\n");
}

#[test]
fn drop_counts_a_failed_write_and_stays_healthy() {
	let writer = Flaky::default();
	writer.broken.store(true, Ordering::Relaxed);
	let (sink, handle) = Sink::to_mode(writer.clone(), Mode::Drop);
	sink.send("one\n".to_string());
	until(|| sink.dropped() == 1);
	assert!(sink.healthy());
	writer.broken.store(false, Ordering::Relaxed);
	sink.send("two\n".to_string());
	drop(sink);
	handle.join().unwrap();
	let text = String::from_utf8(writer.out.lock().unwrap().clone()).unwrap();
	assert!(text.contains("\"lines\":1}"), "{text}");
	assert!(text.ends_with("two\n"), "{text}");
}

#[test]
fn a_full_queue_makes_stop_unhealthy_until_a_line_is_written() {
	let (open, gate) = channel();
	let (entered_tx, entered) = channel();
	let writer = Held {
		gate: Some(gate),
		entered: entered_tx,
	};
	let (sink, handle) = Sink::start(writer, 1, Some(Mode::Stop));
	sink.send("l0\n".to_string());
	entered.recv().unwrap();
	sink.send("l1\n".to_string());
	assert!(sink.healthy());
	sink.send("l2\n".to_string());
	assert!(!sink.healthy());
	open.send(()).unwrap();
	until(|| sink.healthy());
	drop(sink);
	handle.join().unwrap();
}

#[test]
fn stop_stays_unhealthy_once_the_writer_is_gone() {
	let sink = without_writer(Mode::Stop);
	assert!(!sink.healthy());
	assert_eq!(sink.dropped(), 2);
}

#[test]
fn drop_stays_healthy_once_the_writer_is_gone() {
	let sink = without_writer(Mode::Drop);
	assert!(sink.healthy());
	assert_eq!(sink.dropped(), 2);
}

/// A writer that takes the first two bytes of its next write and then fails once, and takes everything else.
#[derive(Clone, Default)]
struct Torn {
	out: Arc<Mutex<Vec<u8>>>,
	/// Set: the next write takes two bytes.
	cut: Arc<AtomicBool>,
	/// Set: the next write fails once.
	failing: Arc<AtomicBool>,
}

impl Torn {
	/// A writer whose next write takes two bytes and then fails.
	fn cutting() -> Torn {
		let writer = Torn::default();
		writer.cut.store(true, Ordering::Relaxed);
		writer
	}
}

impl Write for Torn {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		if self.failing.swap(false, Ordering::Relaxed) {
			return Err(std::io::ErrorKind::BrokenPipe.into());
		}
		let taken = if self.cut.swap(false, Ordering::Relaxed) {
			self.failing.store(true, Ordering::Relaxed);
			buf.len().min(2)
		} else {
			buf.len()
		};
		self.out.lock().unwrap().extend_from_slice(&buf[..taken]);
		Ok(taken)
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

/// A writer that fails every write and counts the tries.
#[derive(Clone)]
struct Dead {
	tries: Arc<AtomicUsize>,
}

impl Write for Dead {
	fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
		self.tries.fetch_add(1, Ordering::Relaxed);
		Err(std::io::ErrorKind::BrokenPipe.into())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

#[test]
fn a_stop_sink_whose_writer_never_recovers_ends_its_thread_once_the_handles_are_gone() {
	let tries = Arc::new(AtomicUsize::new(0));
	let (sink, writer) = Sink::to_mode(
		Dead {
			tries: Arc::clone(&tries),
		},
		Mode::Stop,
	);
	sink.send("one\n".to_string());
	sink.send("two\n".to_string());
	until(|| tries.load(Ordering::Relaxed) >= 2);
	assert!(
		!writer.is_finished(),
		"the thread gave up while a handle was alive"
	);
	assert!(!sink.healthy());
	// The count is read through the field: a handle cannot be kept for it, or the thread would never see the close.
	let counted = Arc::clone(&sink.dropped);
	drop(sink);
	until(|| writer.is_finished());
	writer.join().expect("the thread ends without a panic");
	// The line in hand and the queued line are counted; the last try after the close is among the tries.
	assert_eq!(counted.load(Ordering::Relaxed), 2);
	assert!(
		tries.load(Ordering::Relaxed) >= 3,
		"no last try after the close"
	);
}

#[test]
fn a_partly_written_line_is_finished_and_written_exactly_once_in_stop_mode() {
	let writer = Torn::cutting();
	let (sink, handle) = Sink::to_mode(writer.clone(), Mode::Stop);
	let counted = Arc::clone(&sink.dropped);
	sink.send("one\n".to_string());
	until(|| !sink.healthy());
	drop(sink);
	handle.join().unwrap();
	assert_eq!(*writer.out.lock().unwrap(), b"one\n");
	assert_eq!(counted.load(Ordering::Relaxed), 0);
}

#[test]
fn a_partly_written_line_is_left_in_the_output_and_counted_once_in_drop_mode() {
	let writer = Torn::cutting();
	let (sink, handle) = Sink::to_mode(writer.clone(), Mode::Drop);
	sink.send("one\n".to_string());
	until(|| sink.dropped() == 1);
	sink.send("two\n".to_string());
	drop(sink);
	handle.join().unwrap();
	let text = String::from_utf8(writer.out.lock().unwrap().clone()).unwrap();
	assert!(text.starts_with("on{"), "{text}");
	assert!(text.contains("\"lines\":1}"), "{text}");
	assert!(text.ends_with("two\n"), "{text}");
}

#[test]
fn a_stop_sink_keeps_its_lines_in_order_across_a_failure() {
	let writer = Flaky::default();
	writer.broken.store(true, Ordering::Relaxed);
	let (sink, handle) = Sink::to_mode(writer.clone(), Mode::Stop);
	let counted = Arc::clone(&sink.dropped);
	sink.send("one\n".to_string());
	until(|| !sink.healthy());
	sink.send("two\n".to_string());
	sink.send("three\n".to_string());
	writer.broken.store(false, Ordering::Relaxed);
	let all = b"one\ntwo\nthree\n".len();
	until(|| writer.out.lock().unwrap().len() == all);
	// Checked while the writer still runs: a Stop sink stays unhealthy once its writer thread has ended.
	assert!(sink.healthy());
	assert_eq!(counted.load(Ordering::Relaxed), 0);
	drop(sink);
	handle.join().unwrap();
	assert_eq!(*writer.out.lock().unwrap(), b"one\ntwo\nthree\n");
}

#[test]
fn a_full_queue_in_drop_mode_is_counted_and_the_sink_stays_healthy() {
	let (open, gate) = channel();
	let (entered_tx, entered) = channel();
	let writer = Held {
		gate: Some(gate),
		entered: entered_tx,
	};
	let (sink, handle) = Sink::start(writer, 1, Some(Mode::Drop));
	sink.send("l0\n".to_string());
	entered.recv().unwrap();
	sink.send("l1\n".to_string());
	sink.send("l2\n".to_string());
	assert!(sink.healthy());
	assert_eq!(sink.dropped(), 1);
	open.send(()).unwrap();
	drop(sink);
	handle.join().unwrap();
}
