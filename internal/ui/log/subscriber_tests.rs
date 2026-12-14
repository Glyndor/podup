use super::*;

/// Runs `emit` under the subscriber `subscriber_for` builds on `buffer`, and
/// returns what was written to the buffer.
fn captured(
	subscriber_for: impl FnOnce(Arc<Mutex<Vec<u8>>>) -> LineSubscriber,
	emit: impl FnOnce(),
) -> String {
	let buffer = Arc::new(Mutex::new(Vec::new()));
	let subscriber = subscriber_for(Arc::clone(&buffer));
	tracing::subscriber::with_default(subscriber, emit);
	let bytes = buffer.lock().expect("buffer lock").clone();
	String::from_utf8(bytes).expect("utf-8 output")
}

#[test]
fn the_capture_shows_info_and_above() {
	let text = captured(capture, || {
		tracing::debug!(target: "podup::probe", "d");
		tracing::info!(target: "podup::probe", "i");
		tracing::warn!(target: "podup::probe", service = %"web", "w");
		tracing::error!(target: "podup::probe", "e");
	});
	assert_eq!(
		text,
		" INFO podup::probe: i\n WARN podup::probe: w service=web\nERROR podup::probe: e\n"
	);
}

#[test]
fn a_directive_for_one_target_is_read_from_the_metadata() {
	let text = captured(
		|buffer| {
			LineSubscriber::new(
				LogFilter::from_env_value(Some("warn,podup::probe::loud=info"), "warn"),
				plain_line,
				Sink::Buffer(buffer),
			)
		},
		|| {
			tracing::info!(target: "podup::probe::loud", "shown");
			tracing::info!(target: "podup::probe::quiet", "hidden");
		},
	);
	assert_eq!(text, " INFO podup::probe::loud: shown\n");
}

#[test]
fn a_directive_for_a_field_is_read_from_the_metadata() {
	let text = captured(
		|buffer| {
			LineSubscriber::new(
				LogFilter::from_env_value(Some("[{service}]=trace"), "warn"),
				plain_line,
				Sink::Buffer(buffer),
			)
		},
		|| {
			tracing::trace!(target: "podup::probe", service = 1, "with");
			tracing::trace!(target: "podup::probe", "without");
		},
	);
	assert_eq!(text, "TRACE podup::probe: with service=1\n");
}

fn shout(metadata: &Metadata<'_>, fields: &str) -> String {
	format!("<{}|{}>", metadata.level(), fields)
}

#[test]
fn the_line_is_built_by_the_given_function() {
	let text = captured(
		|buffer| {
			LineSubscriber::new(
				LogFilter::from_env_value(Some("info"), "info"),
				shout,
				Sink::Buffer(buffer),
			)
		},
		|| tracing::info!(target: "podup::probe", "x"),
	);
	assert_eq!(text, "<INFO|x>");
}

#[test]
fn off_shows_nothing() {
	let text = captured(
		|buffer| {
			LineSubscriber::new(
				LogFilter::from_env_value(Some("off"), "info"),
				plain_line,
				Sink::Buffer(buffer),
			)
		},
		|| tracing::error!(target: "podup::probe", "e"),
	);
	assert_eq!(text, "");
}

#[test]
fn the_hint_is_the_most_verbose_level() {
	let subscriber = LineSubscriber::new(
		LogFilter::from_env_value(Some("warn,podup=debug"), "warn"),
		plain_line,
		Sink::Buffer(Arc::new(Mutex::new(Vec::new()))),
	);
	assert_eq!(subscriber.max_level_hint(), Some(LevelFilter::DEBUG));
}

/// Pins that a handler sink receives each finished line, in order, as text.
#[test]
fn a_handler_receives_each_line() {
	static SEEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
	fn keep(line: &str) {
		SEEN.lock().unwrap().push(line.to_string());
	}
	let subscriber = LineSubscriber::new(
		LogFilter::from_env_value(Some("info"), "warn"),
		plain_line,
		Sink::Handler(keep),
	);
	tracing::subscriber::with_default(subscriber, || {
		tracing::info!(target: "podup::probe", "one");
		tracing::info!(target: "podup::probe", "two");
	});
	assert_eq!(
		*SEEN.lock().unwrap(),
		[" INFO podup::probe: one\n", " INFO podup::probe: two\n"]
	);
}

#[test]
fn spans_are_not_enabled() {
	let text = captured(capture, || {
		let span = tracing::info_span!(target: "podup::probe", "s");
		let _entered = span.enter();
		tracing::info!(target: "podup::probe", "inside");
	});
	assert_eq!(text, " INFO podup::probe: inside\n");
}

/// Pins that a span is disabled under the capture subscriber, so no span
/// is entered or recorded in the output.
#[test]
fn a_span_is_disabled() {
	tracing::subscriber::with_default(capture(Arc::new(Mutex::new(Vec::new()))), || {
		assert!(tracing::info_span!(target: "podup::probe", "s").is_disabled());
	});
}

/// Pins that the level hint is taken from the filter the subscriber was built with.
#[test]
fn the_hint_follows_the_filter() {
	let hint = |value: &str| {
		LineSubscriber::new(
			LogFilter::from_env_value(Some(value), "warn"),
			plain_line,
			Sink::Buffer(Arc::new(Mutex::new(Vec::new()))),
		)
		.max_level_hint()
	};
	assert_eq!(hint("[{service}]=trace"), Some(LevelFilter::TRACE));
	assert_eq!(hint("off"), Some(LevelFilter::OFF));
}

/// Pins that lines written to a buffer that already holds text are appended after it.
#[test]
fn the_buffer_keeps_what_it_held() {
	let buffer = Arc::new(Mutex::new(b"earlier\n".to_vec()));
	tracing::subscriber::with_default(capture(buffer.clone()), || {
		tracing::info!(target: "podup::probe", "i");
	});
	let bytes = buffer.lock().expect("buffer lock").clone();
	assert_eq!(
		String::from_utf8(bytes).expect("utf-8 output"),
		"earlier\n INFO podup::probe: i\n"
	);
}

/// Pins that a buffer whose lock was poisoned still receives the lines that follow.
#[test]
fn a_poisoned_buffer_still_receives_lines() {
	let buffer = Arc::new(Mutex::new(Vec::new()));
	let poisoner = buffer.clone();
	let _ = std::thread::spawn(move || {
		let _guard = poisoner.lock().unwrap();
		panic!("poison the lock");
	})
	.join();
	assert!(buffer.is_poisoned());
	tracing::subscriber::with_default(capture(buffer.clone()), || {
		tracing::info!(target: "podup::probe", "after");
	});
	let bytes = buffer
		.lock()
		.unwrap_or_else(|poisoned| poisoned.into_inner())
		.clone();
	assert_eq!(
		String::from_utf8(bytes).expect("utf-8 output"),
		" INFO podup::probe: after\n"
	);
}

/// Pins that events written from two threads at once never interleave inside a line.
#[test]
fn two_threads_write_whole_lines() {
	let buffer = Arc::new(Mutex::new(Vec::new()));
	let handles: Vec<_> = (0..2)
		.map(|_| {
			let buffer = buffer.clone();
			std::thread::spawn(move || {
				tracing::subscriber::with_default(capture(buffer), || {
					for n in 0..50 {
						tracing::info!(target: "podup::probe", "line {n}");
					}
				});
			})
		})
		.collect();
	for handle in handles {
		handle.join().unwrap();
	}
	let bytes = buffer.lock().expect("buffer lock").clone();
	let text = String::from_utf8(bytes).expect("utf-8 output");
	assert_eq!(text.lines().count(), 100);
	assert!(text
		.lines()
		.all(|line| line.starts_with(" INFO podup::probe: line ")));
	assert!(text.ends_with('\n'));
}
