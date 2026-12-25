use super::*;

use std::sync::atomic::AtomicUsize;
use std::sync::mpsc::channel;
use std::thread;
use std::time::Instant;

/// A writer that holds each line starting with one of `hold` until its flag is set. It counts the lines it starts to
/// hold, and can refuse the first report line once.
#[derive(Clone)]
struct Holding {
	hold: Vec<(u8, Arc<AtomicBool>)>,
	entered: Arc<AtomicUsize>,
	out: Arc<Mutex<Vec<u8>>>,
	refuse_report: Arc<AtomicBool>,
}

impl Write for Holding {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		let report = String::from_utf8_lossy(buf).contains("\"event\":\"dropped\"");
		if report && self.refuse_report.swap(false, Ordering::SeqCst) {
			return Err(std::io::ErrorKind::BrokenPipe.into());
		}
		if let Some(&first) = buf.first() {
			if let Some((_, release)) = self.hold.iter().find(|(byte, _)| *byte == first) {
				self.entered.fetch_add(1, Ordering::SeqCst);
				while !release.load(Ordering::SeqCst) {
					thread::sleep(Duration::from_millis(5));
				}
			}
		}
		self.out.lock().unwrap().extend_from_slice(buf);
		Ok(buf.len())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

fn holding(hold: &[(u8, &Arc<AtomicBool>)]) -> Holding {
	Holding {
		hold: hold
			.iter()
			.map(|(byte, flag)| (*byte, Arc::clone(flag)))
			.collect(),
		entered: Arc::new(AtomicUsize::new(0)),
		out: Arc::new(Mutex::new(Vec::new())),
		refuse_report: Arc::new(AtomicBool::new(false)),
	}
}

fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
	let end = Instant::now() + Duration::from_secs(5);
	while !done() {
		assert!(Instant::now() < end, "timed out waiting for {what}");
		thread::sleep(Duration::from_millis(5));
	}
}

fn text(out: &Arc<Mutex<Vec<u8>>>) -> String {
	String::from_utf8_lossy(&out.lock().unwrap()).into_owned()
}

/// Writes `Interrupted` on every call.
struct Interrupts;

impl Write for Interrupts {
	fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
		Err(std::io::ErrorKind::Interrupted.into())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

#[test]
fn an_output_that_is_always_interrupted_ends_the_writer_and_counts_the_line() {
	let (sink, handle) = Sink::to(Interrupts);
	sink.send("one\n".to_string());
	wait_until("the line to be counted", || sink.dropped() == 1);
	let (done_tx, done_rx) = channel();
	thread::spawn(move || {
		let _ = done_tx.send(handle.join().is_ok());
	});
	drop(sink);
	assert_eq!(done_rx.recv_timeout(Duration::from_secs(5)), Ok(true));
}

#[test]
fn an_interrupted_write_is_retried_and_the_line_is_written_once() {
	struct InterruptOnce(bool);
	impl Write for InterruptOnce {
		fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
			if !self.0 {
				self.0 = true;
				return Err(std::io::ErrorKind::Interrupted.into());
			}
			Ok(buf.len())
		}
		fn flush(&mut self) -> std::io::Result<()> {
			Ok(())
		}
	}
	let (sink, handle) = Sink::to(InterruptOnce(false));
	sink.send("one\n".to_string());
	drop(sink);
	handle.join().unwrap();
}

#[test]
fn a_zero_write_in_drop_mode_drops_its_line_and_the_next_line_is_written() {
	let out = Arc::new(Mutex::new(Vec::new()));
	struct ZeroOnce {
		out: Arc<Mutex<Vec<u8>>>,
		done: bool,
	}
	impl Write for ZeroOnce {
		fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
			if !self.done {
				self.done = true;
				return Ok(0);
			}
			self.out.lock().unwrap().extend_from_slice(buf);
			Ok(buf.len())
		}
		fn flush(&mut self) -> std::io::Result<()> {
			Ok(())
		}
	}
	let (sink, handle) = Sink::to(ZeroOnce {
		out: Arc::clone(&out),
		done: false,
	});
	sink.send("one\n".to_string());
	sink.send("two\n".to_string());
	drop(sink);
	handle.join().unwrap();
	assert!(text(&out).contains("two\n"), "{}", text(&out));
	assert!(!text(&out).contains("one\n"));
}

#[test]
fn a_zero_write_in_stop_mode_is_retried_until_the_line_is_out_once() {
	let out = Arc::new(Mutex::new(Vec::new()));
	struct ZeroOnce {
		out: Arc<Mutex<Vec<u8>>>,
		done: bool,
	}
	impl Write for ZeroOnce {
		fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
			if !self.done {
				self.done = true;
				return Ok(0);
			}
			self.out.lock().unwrap().extend_from_slice(buf);
			Ok(buf.len())
		}
		fn flush(&mut self) -> std::io::Result<()> {
			Ok(())
		}
	}
	let (sink, handle) = Sink::to_mode(
		ZeroOnce {
			out: Arc::clone(&out),
			done: false,
		},
		Mode::Stop,
	);
	sink.send("one\n".to_string());
	wait_until("the sink to turn unhealthy", || !sink.healthy());
	wait_until("the line to be written", || text(&out).contains("one\n"));
	wait_until("the sink to recover", || sink.healthy());
	assert_eq!(sink.dropped(), 0);
	drop(sink);
	handle.join().unwrap();
	assert_eq!(text(&out).matches("one\n").count(), 1);
}

#[test]
fn a_flush_that_fails_does_not_lose_lines() {
	struct FlushFails(Arc<Mutex<Vec<u8>>>);
	impl Write for FlushFails {
		fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
			self.0.lock().unwrap().extend_from_slice(buf);
			Ok(buf.len())
		}
		fn flush(&mut self) -> std::io::Result<()> {
			Err(std::io::ErrorKind::Other.into())
		}
	}
	let out = Arc::new(Mutex::new(Vec::new()));
	let (sink, handle) = Sink::to(FlushFails(Arc::clone(&out)));
	sink.send("a\n".to_string());
	sink.send("b\n".to_string());
	let dropped = sink.clone();
	drop(sink);
	wait_until("both lines out", || text(&out).contains("b\n"));
	drop(dropped);
	handle.join().unwrap();
	assert_eq!(text(&out), "a\nb\n");
}

#[test]
fn a_failed_report_keeps_the_count_for_the_next_report() {
	let release = Arc::new(AtomicBool::new(false));
	let writer = holding(&[(b'A', &release)]);
	writer.refuse_report.store(true, Ordering::SeqCst);
	let refuse = Arc::clone(&writer.refuse_report);
	let entered = Arc::clone(&writer.entered);
	let out = Arc::clone(&writer.out);
	let (sink, handle) = Sink::with_queue(writer, 1);
	sink.send("A\n".to_string());
	wait_until("A to be in flight", || entered.load(Ordering::SeqCst) == 1);
	sink.send("B\n".to_string());
	sink.send("C\n".to_string());
	assert_eq!(sink.dropped(), 1);
	release.store(true, Ordering::SeqCst);
	drop(sink);
	handle.join().unwrap();
	let text = text(&out);
	assert_eq!(text.matches("\"lines\":1").count(), 1, "{text}");
	assert!(text.contains("B\n"), "{text}");
	assert!(
		!refuse.load(Ordering::SeqCst),
		"the first report was never refused, so the test proved nothing: {text}"
	);
}

#[test]
fn a_stop_sink_with_a_stuck_output_never_blocks_a_send_and_turns_unhealthy() {
	let release = Arc::new(AtomicBool::new(false));
	let writer = holding(&[(b'A', &release)]);
	let entered = Arc::clone(&writer.entered);
	let (sink, _handle) = Sink::start(writer, 1, Some(Mode::Stop));
	sink.send("A\n".to_string());
	wait_until("A to be stuck", || entered.load(Ordering::SeqCst) == 1);
	let started = Instant::now();
	sink.send("B\n".to_string());
	sink.send("C\n".to_string());
	sink.send("D\n".to_string());
	assert!(
		started.elapsed() < Duration::from_secs(1),
		"{:?}",
		started.elapsed()
	);
	assert!(!sink.healthy());
	release.store(true, Ordering::SeqCst);
}

#[test]
fn a_drop_during_an_in_flight_write_keeps_the_stop_sink_unhealthy_until_a_later_line_is_out() {
	let release_a = Arc::new(AtomicBool::new(false));
	let release_b = Arc::new(AtomicBool::new(false));
	let writer = holding(&[(b'A', &release_a), (b'B', &release_b)]);
	let entered = Arc::clone(&writer.entered);
	let out = Arc::clone(&writer.out);
	let (sink, handle) = Sink::start(writer, 1, Some(Mode::Stop));
	sink.send("A\n".to_string());
	wait_until("A to be in flight", || entered.load(Ordering::SeqCst) == 1);
	sink.send("B\n".to_string());
	sink.send("C\n".to_string());
	assert_eq!(sink.dropped(), 1);
	release_a.store(true, Ordering::SeqCst);
	wait_until("A to be out", || text(&out).contains("A\n"));
	thread::sleep(Duration::from_millis(50));
	assert!(!sink.healthy(), "a drop during A's write was cleared by A");
	release_b.store(true, Ordering::SeqCst);
	wait_until("B to be out", || text(&out).contains("B\n"));
	wait_until("the sink to recover after B", || sink.healthy());
	drop(sink);
	handle.join().unwrap();
}

/// Interrupted before every call, and one byte at a time after it.
struct Crawl {
	out: Arc<Mutex<Vec<u8>>>,
	interrupt: bool,
}

impl Write for Crawl {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		if self.interrupt {
			self.interrupt = false;
			return Err(std::io::ErrorKind::Interrupted.into());
		}
		self.interrupt = true;
		let taken = buf.len().min(1);
		self.out.lock().unwrap().extend_from_slice(&buf[..taken]);
		Ok(taken)
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

/// Interrupted `left` times in a row, then accepts everything.
struct Interrupted {
	left: usize,
	out: Arc<Mutex<Vec<u8>>>,
}

impl Write for Interrupted {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		if self.left > 0 {
			self.left -= 1;
			return Err(std::io::ErrorKind::Interrupted.into());
		}
		self.out.lock().unwrap().extend_from_slice(buf);
		Ok(buf.len())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

#[test]
fn a_writer_that_makes_progress_between_interrupts_writes_a_long_line_whole() {
	let out = Arc::new(Mutex::new(Vec::new()));
	let line = format!("{}\n", "x".repeat(299));
	let (sink, handle) = Sink::to(Crawl {
		out: Arc::clone(&out),
		interrupt: true,
	});
	sink.send(line.clone());
	let dropped = sink.clone();
	drop(sink);
	wait_until("the line to be out", || text(&out) == line);
	drop(dropped);
	handle.join().unwrap();
	assert_eq!(text(&out), line);
}

#[test]
fn exactly_max_interrupted_in_a_row_still_writes_the_line() {
	let out = Arc::new(Mutex::new(Vec::new()));
	let (sink, handle) = Sink::to(Interrupted {
		left: 100,
		out: Arc::clone(&out),
	});
	sink.send("one\n".to_string());
	drop(sink);
	handle.join().unwrap();
	assert_eq!(text(&out), "one\n");
}

#[test]
fn one_more_interrupt_in_a_row_drops_the_line() {
	let out = Arc::new(Mutex::new(Vec::new()));
	let (sink, handle) = Sink::to(Interrupted {
		left: 101,
		out: Arc::clone(&out),
	});
	sink.send("one\n".to_string());
	let count = sink.clone();
	wait_until("the line to be counted", || count.dropped() == 1);
	drop(sink);
	drop(count);
	handle.join().unwrap();
	assert!(!text(&out).contains("one\n"), "{}", text(&out));
}
