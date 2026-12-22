use super::*;

use std::io::Write;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// A writer whose bytes can be read back by the test while the thread still owns a copy.
#[derive(Clone, Default)]
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Shared {
	fn text(&self) -> String {
		String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
	}
}

impl Write for Shared {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		self.0.lock().unwrap().extend_from_slice(buf);
		Ok(buf.len())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

/// A writer that blocks on its first write until the test opens the gate. It announces on `entered` that it has
/// started that write, so the test knows the thread has taken its first line out of the queue.
struct Gated {
	gate: Option<Receiver<()>>,
	entered: Sender<()>,
	out: Shared,
}

impl Write for Gated {
	fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
		if let Some(gate) = self.gate.take() {
			let _ = self.entered.send(());
			let _ = gate.recv();
		}
		self.out.write(buf)
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

/// A writer that always fails and counts the calls it gets.
struct Broken {
	calls: Arc<AtomicU64>,
}

impl Write for Broken {
	fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
		self.calls.fetch_add(1, Ordering::Relaxed);
		Err(std::io::ErrorKind::BrokenPipe.into())
	}

	fn flush(&mut self) -> std::io::Result<()> {
		Ok(())
	}
}

#[test]
fn lines_arrive_in_order() {
	let out = Shared::default();
	let (sink, handle) = Sink::to(out.clone());
	sink.send("a\n".to_string());
	sink.send("b\n".to_string());
	sink.send("c\n".to_string());
	drop(sink);
	handle.join().unwrap();
	assert_eq!(out.text(), "a\nb\nc\n");
}

#[test]
fn the_thread_ends_when_every_handle_is_gone() {
	let out = Shared::default();
	let (sink, handle) = Sink::to(out.clone());
	let clone = sink.clone();
	drop(sink);
	drop(clone);
	handle.join().unwrap();
	assert!(out.text().is_empty());
}

#[test]
fn a_clone_feeds_the_same_queue() {
	let out = Shared::default();
	let (sink, handle) = Sink::to(out.clone());
	let other = sink.clone();
	sink.send("one\n".to_string());
	other.send("two\n".to_string());
	drop(sink);
	drop(other);
	handle.join().unwrap();
	let text = out.text();
	assert!(text.contains("one\n"), "{text}");
	assert!(text.contains("two\n"), "{text}");
}

#[test]
fn a_full_queue_drops_and_counts() {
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
	entered.recv().unwrap();
	let started = Instant::now();
	for i in 1..10 {
		sink.send(format!("l{i}\n"));
	}
	assert!(started.elapsed() < Duration::from_secs(1));
	// The thread holds line 0 and the queue holds two more: the other seven are dropped.
	assert_eq!(sink.dropped(), 7);
	drop(open);
	drop(sink);
	handle.join().unwrap();
	let text = out.text();
	assert!(text.starts_with("l0\n"), "{text}");
	assert!(text.contains("\"lines\":7}"), "{text}");
	assert!(text.ends_with("l1\nl2\n"), "{text}");
}

#[test]
fn dropped_lines_are_reported_in_the_output() {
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
	entered.recv().unwrap();
	for i in 1..10 {
		sink.send(format!("l{i}\n"));
	}
	let before = sink.dropped();
	assert_eq!(before, 7);
	open.send(()).unwrap();
	let mut attempts: u64 = 0;
	while !out.text().contains("last") && attempts < 200 {
		sink.send("last\n".to_string());
		attempts += 1;
		thread::sleep(Duration::from_millis(10));
	}
	assert!(out.text().contains("last"));
	drop(sink);
	handle.join().unwrap();

	let text = out.text();
	assert!(text.contains("\"event\":\"dropped\""), "{text}");
	let mut present: u64 = 0;
	let mut reported: u64 = 0;
	for line in text.lines() {
		match line.split("\"lines\":").nth(1) {
			Some(rest) => reported += rest.trim_end_matches('}').parse::<u64>().unwrap(),
			None => present += 1,
		}
	}
	// Every line sent is either in the output or counted in a report.
	assert_eq!(reported + present, 10 + attempts, "{text}");
	assert!(reported >= before);
}

#[test]
fn a_writer_that_fails_does_not_stop_the_thread() {
	let calls = Arc::new(AtomicU64::new(0));
	let (sink, handle) = Sink::to(Broken {
		calls: Arc::clone(&calls),
	});
	for i in 0..50 {
		sink.send(format!("line {i}\n"));
	}
	drop(sink);
	handle.join().unwrap();
	assert!(calls.load(Ordering::Relaxed) >= 50);
}

#[test]
fn now_secs_is_after_2024() {
	assert!(now_secs() > 1_704_067_200);
}

#[test]
fn the_report_of_dropped_lines_is_a_line_of_its_own() {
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
	entered.recv().unwrap();
	for i in 1..10 {
		sink.send(format!("l{i}\n"));
	}
	assert_eq!(sink.dropped(), 7);
	drop(open);
	drop(sink);
	handle.join().unwrap();
	let text = out.text();
	assert!(text.contains("\"lines\":7}\nl1\n"), "{text}");
}

#[test]
fn a_line_dropped_through_a_clone_is_counted_once_for_all() {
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
	entered.recv().unwrap();
	sink.send("l1\n".to_string());
	sink.send("l2\n".to_string());
	let other = sink.clone();
	assert_eq!(sink.dropped(), 0);
	other.send("l3\n".to_string());
	assert_eq!(other.dropped(), 1);
	assert_eq!(sink.dropped(), 1);
	drop(open);
	drop(other);
	drop(sink);
	handle.join().unwrap();
}

#[test]
fn no_count_is_lost_with_several_senders() {
	let out = Shared::default();
	let (open, gate) = channel();
	let (entered_tx, entered) = channel();
	let writer = Gated {
		gate: Some(gate),
		entered: entered_tx,
		out: out.clone(),
	};
	let (sink, handle) = Sink::with_queue(writer, 8);
	let senders: Vec<_> = (0..4)
		.map(|t| {
			let sink = sink.clone();
			thread::spawn(move || {
				for i in 0..500 {
					sink.send(format!("t{t} {i}\n"));
				}
			})
		})
		.collect();
	entered.recv().unwrap();
	for sender in senders {
		sender.join().unwrap();
	}
	drop(sink);
	open.send(()).unwrap();
	handle.join().unwrap();

	let text = out.text();
	let mut data: u64 = 0;
	let mut reported: u64 = 0;
	for line in text.lines() {
		match line.split("\"lines\":").nth(1) {
			Some(rest) => reported += rest.trim_end_matches('}').parse::<u64>().unwrap(),
			None => data += 1,
		}
	}
	assert_eq!(
		data + reported,
		2000,
		"{data} lines written and {reported} reported"
	);
}
