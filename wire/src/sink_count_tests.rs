//! How dropped lines are counted when a report fails or the writer ends while senders are still sending.

use super::tests::{Fragile, Gated, Shared};
use super::*;

use std::io::Write;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

/// The longest any single wait in these tests may take before the test fails instead of hanging.
const WAIT: Duration = Duration::from_secs(10);

/// Writes a report line, as the writer does, and fails with BrokenPipe for a line that is not a report only when told.
struct Reports {
	gate: Option<Receiver<()>>,
	entered: Sender<()>,
	out: Shared,
	panic_on_report: bool,
	refusals: u64,
}

fn is_report(buf: &[u8]) -> bool {
	String::from_utf8_lossy(buf).contains("\"event\":\"dropped\"")
}

impl Write for Reports {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		if let Some(gate) = self.gate.take() {
			let _ = self.entered.send(());
			let _ = gate.recv();
		}
		if is_report(buf) {
			assert!(!self.panic_on_report, "the writer gives up on the report");
			if self.refusals > 0 {
				self.refusals -= 1;
				return Err(std::io::ErrorKind::BrokenPipe.into());
			}
		}
		self.out.write(buf)
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

/// A writer that fails every write, data lines included.
struct RefuseEverything;

impl Write for RefuseEverything {
	fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
		Err(std::io::ErrorKind::BrokenPipe.into())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

fn recv_within<T>(rx: &Receiver<T>) -> T {
	rx.recv_timeout(WAIT)
		.expect("the test did not reach the point it waits for")
}

/// Waits for the writer thread to end and returns how it ended. The join runs on its own thread, so a writer that never
/// ends fails the test after `WAIT` instead of hanging it.
fn join_writer(handle: JoinHandle<()>) -> std::thread::Result<()> {
	let (done, result) = channel();
	std::thread::spawn(move || {
		let _ = done.send(handle.join());
	});
	recv_within(&result)
}

/// Starts `threads` threads that each send `each` lines. Each thread signals on the returned receiver once it has sent
/// all of its lines.
fn spawn_senders(sink: &Sink, threads: usize, each: usize) -> (Vec<JoinHandle<()>>, Receiver<()>) {
	let (done_tx, done) = channel();
	let handles = (0..threads)
		.map(|t| {
			let sink = sink.clone();
			let done_tx = done_tx.clone();
			std::thread::spawn(move || {
				for i in 0..each {
					sink.send(format!("t{t} {i}\n"));
				}
				let _ = done_tx.send(());
			})
		})
		.collect();
	(handles, done)
}

fn wait_for_senders(handles: Vec<JoinHandle<()>>, done: &Receiver<()>) {
	for _ in 0..handles.len() {
		recv_within(done);
	}
	for handle in handles {
		handle.join().unwrap();
	}
}

/// Splits the output into the data lines the writer wrote and the sum of the counts its report lines carry.
fn tally(text: &str) -> (Vec<&str>, u64) {
	let mut data = Vec::new();
	let mut reported = 0;
	for line in text.lines() {
		match line.split("\"lines\":").nth(1) {
			Some(rest) => reported += rest.trim_end_matches('}').parse::<u64>().unwrap(),
			None => data.push(line),
		}
	}
	(data, reported)
}

/// Fills a queue of two behind a writer that is held on its first line: the queue holds `l1` and `l2`, and the seven
/// lines after them are dropped.
fn full_queue_behind_a_held_writer(
	writer: impl FnOnce(Receiver<()>, Sender<()>) -> Reports,
) -> (Sink, JoinHandle<()>, Sender<()>) {
	let (open, gate) = channel();
	let (entered_tx, entered) = channel();
	let (sink, handle) = Sink::with_queue(writer(gate, entered_tx), 2);
	sink.send("l0\n".to_string());
	recv_within(&entered);
	for i in 1..10 {
		sink.send(format!("l{i}\n"));
	}
	assert_eq!(sink.dropped(), 7);
	(sink, handle, open)
}

#[test]
fn a_report_that_panics_the_writer_keeps_its_count_for_the_cleanup() {
	let out = Shared::default();
	let (sink, handle, open) = full_queue_behind_a_held_writer(|gate, entered| Reports {
		gate: Some(gate),
		entered,
		out: out.clone(),
		panic_on_report: true,
		refusals: 0,
	});
	open.send(()).unwrap();
	assert!(join_writer(handle).is_err());
	// "l1" was in hand and "l2" was still queued when the report panicked the writer, so the seven dropped lines and
	// those two are all unwritten.
	assert_eq!(sink.dropped(), 9);
	assert_eq!(out.text(), "l0\n");
}

#[test]
fn a_report_that_fails_to_write_keeps_its_count_for_a_later_report() {
	let out = Shared::default();
	let (sink, handle, open) = full_queue_behind_a_held_writer(|gate, entered| Reports {
		gate: Some(gate),
		entered,
		out: out.clone(),
		panic_on_report: false,
		refusals: 1,
	});
	open.send(()).unwrap();
	drop(sink);
	join_writer(handle).unwrap();
	// The first report is refused after "l0" and before "l1", so its seven lines wait for the next one. That report
	// comes after "l1", ahead of "l2".
	let text = out.text();
	let lines: Vec<&str> = text.lines().collect();
	assert_eq!(lines.len(), 4, "{text}");
	assert_eq!(lines[0], "l0");
	assert_eq!(lines[1], "l1");
	assert!(lines[2].contains("\"event\":\"dropped\""), "{text}");
	assert!(lines[2].ends_with("\"lines\":7}"), "{text}");
	assert_eq!(lines[3], "l2");
}

#[test]
fn a_report_written_before_the_writer_panics_is_not_counted_again() {
	let out = Shared::default();
	let (open, gate) = channel();
	let (entered_tx, entered) = channel();
	let writer = Gated {
		gate: Some(gate),
		entered: entered_tx,
		out: out.clone(),
	};
	let (sink, handle) = Sink::with_queue(writer, 2);
	sink.send("l0\n".to_string());
	recv_within(&entered);
	sink.send("boom\n".to_string());
	sink.send("l2\n".to_string());
	sink.send("l3\n".to_string());
	assert_eq!(sink.dropped(), 1);
	open.send(()).unwrap();
	assert!(join_writer(handle).is_err());
	// The report of "l3" is written before "boom" panics the writer, so it is reported once. "boom" was in hand and
	// "l2" was queued: those two are counted.
	let text = out.text();
	let (data, reported) = tally(&text);
	assert_eq!(data, vec!["l0"], "{text}");
	assert_eq!(reported, 1, "{text}");
	assert_eq!(sink.dropped(), 2);
}

#[test]
fn four_senders_racing_a_writer_that_panics_count_every_line() {
	let out = Shared::default();
	let (sink, handle) = Sink::with_queue(Fragile(out.clone()), 8);
	// "boom" is queued before any sender starts, so it is the first line the writer takes and no sender line is written.
	sink.send("boom\n".to_string());
	let (handles, done) = spawn_senders(&sink, 4, 500);
	wait_for_senders(handles, &done);
	assert!(join_writer(handle).is_err());
	let text = out.text();
	let (data, reported) = tally(&text);
	assert!(data.is_empty(), "{text}");
	assert_eq!(data.len() as u64 + reported + sink.dropped(), 2001);
}

#[test]
fn senders_racing_a_writer_panic_count_every_unwritten_line_once() {
	let out = Shared::default();
	let (open, gate) = channel();
	let (entered_tx, entered) = channel();
	let writer = Gated {
		gate: Some(gate),
		entered: entered_tx,
		out: out.clone(),
	};
	let (sink, handle) = Sink::with_queue(writer, 8);
	sink.send("a0\n".to_string());
	recv_within(&entered);
	sink.send("boom\n".to_string());
	let (handles, done) = spawn_senders(&sink, 4, 500);
	// The writer takes "boom" and panics while the senders are still sending.
	open.send(()).unwrap();
	wait_for_senders(handles, &done);
	assert!(join_writer(handle).is_err());
	// Sends after the writer has ended are counted too.
	for i in 0..3 {
		sink.send(format!("after {i}\n"));
	}
	let text = out.text();
	let (data, reported) = tally(&text);
	assert_eq!(data, vec!["a0"], "{text}");
	// "a0" is the only written line. The other 2004 sent lines ("boom", the 2000 sender lines and the 3 later ones) are
	// either reported or still counted.
	assert_eq!(
		data.len() as u64 + reported + sink.dropped(),
		2005,
		"{text}"
	);
}

#[test]
fn clones_share_the_count_of_lines_a_dead_writer_left() {
	let out = Shared::default();
	let (sink, handle) = Sink::to(Fragile(out.clone()));
	let other = sink.clone();
	sink.send("boom\n".to_string());
	assert!(join_writer(handle).is_err());
	other.send("x\n".to_string());
	assert_eq!(other.dropped(), 2);
	assert_eq!(sink.dropped(), 2);
	assert_eq!(out.text(), "");
}

#[test]
fn a_line_whose_write_fails_is_counted_as_dropped() {
	let (sink, handle) = Sink::to(RefuseEverything);
	let other = sink.clone();
	sink.send("line\n".to_string());
	drop(sink);
	// The writer counts the line once its write has failed; it keeps the count while `other` holds the queue open.
	for _ in 0..1000 {
		if other.dropped() == 1 {
			break;
		}
		std::thread::sleep(Duration::from_millis(10));
	}
	assert_eq!(other.dropped(), 1);
	drop(other);
	join_writer(handle).unwrap();
}
