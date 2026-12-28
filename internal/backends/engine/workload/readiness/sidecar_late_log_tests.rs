use super::*;

/// Listening log that arrives 400 ms late: inside the log probe, so it
/// counts as evidence, but the inspect after it must still decide.
fn late_listening_log() -> FakeReply {
	delayed(
		Duration::from_millis(400),
		log(&[r#"{"event":"listening","port":8080}"#]),
	)
}

#[tokio::test]
async fn a_sidecar_that_exits_while_its_listening_log_is_delayed_fails_with_the_exit() {
	let inspects = Arc::new(AtomicUsize::new(0));
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			if inspects.fetch_add(1, Ordering::SeqCst) == 0 {
				running(0)
			} else {
				exited(1)
			}
		} else {
			late_listening_log()
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap_err();
	assert!(matches!(
		err,
		ComposeError::SidecarNotStarted { ref reason, .. } if reason.contains("exit code 1")
	));
}

#[tokio::test]
async fn a_restart_during_the_successful_listening_log_read_fails_and_is_reported() {
	let inspects = Arc::new(AtomicUsize::new(0));
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			if inspects.fetch_add(1, Ordering::SeqCst) == 0 {
				running(0)
			} else {
				running(1)
			}
		} else {
			late_listening_log()
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap_err();
	assert!(matches!(
		err,
		ComposeError::SidecarNotStarted { ref reason, .. } if reason.contains("restarted 1 time(s)")
	));
}

#[tokio::test]
async fn a_404_on_the_inspect_after_the_listening_log_is_reported_as_gone() {
	let inspects = Arc::new(AtomicUsize::new(0));
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			if inspects.fetch_add(1, Ordering::SeqCst) == 0 {
				running(0)
			} else {
				not_found()
			}
		} else {
			late_listening_log()
		}
	});
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap_err();
	match err {
		ComposeError::SidecarNotStarted { ref reason, .. } => {
			assert_eq!(reason, "it no longer exists");
		}
		other => panic!("expected SidecarNotStarted, got {other:?}"),
	}
}

#[tokio::test]
async fn an_inspect_after_the_listening_log_that_never_answers_is_not_ready_within_the_bound() {
	let bound = Duration::from_secs(2);
	let inspects = Arc::new(AtomicUsize::new(0));
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			if inspects.fetch_add(1, Ordering::SeqCst) == 0 {
				running(0)
			} else {
				FakeReply::Silent
			}
		} else {
			late_listening_log()
		}
	});
	let started = Instant::now();
	let err = engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, bound)
		.await
		.unwrap_err();
	assert!(started.elapsed() < bound + Duration::from_millis(500));
	assert!(matches!(err, ComposeError::SidecarNotReady { .. }));
}

fn running_since(restarts: i64, started: &str) -> FakeReply {
	FakeReply::Body(
		200,
		format!(
			r#"{{"State":{{"Status":"running","StartedAt":"{started}"}},"RestartCount":{restarts}}}"#
		),
	)
}

#[tokio::test]
async fn a_confirming_inspect_with_another_start_time_gives_no_success_from_the_listening_log() {
	let inspects = Arc::new(AtomicUsize::new(0));
	let counted = inspects.clone();
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			match counted.fetch_add(1, Ordering::SeqCst) {
				0 => running(0),
				1 => running_since(0, "2026-12-27T10:00:05Z"),
				_ => running_since(0, "2026-12-27T10:00:05Z"),
			}
		} else if target.contains(&since_of(STARTED)) {
			log(&[r#"{"event":"listening","port":8080}"#])
		} else {
			not_found()
		}
	});
	let started = Instant::now();
	engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap();
	assert!(started.elapsed() >= STABILITY_WINDOW);
	assert!(inspects.load(Ordering::SeqCst) >= 3);
}

#[tokio::test]
async fn a_running_inspect_that_straddles_the_window_end_is_not_the_fallback_success() {
	let inspects = Arc::new(AtomicUsize::new(0));
	let counted = inspects.clone();
	let (_fake, engine) = engine_with(move |_, target| {
		if is_inspect(target) {
			if counted.fetch_add(1, Ordering::SeqCst) == 1 {
				delayed(Duration::from_millis(3200), running(0))
			} else {
				running(0)
			}
		} else {
			not_found()
		}
	});
	let started = Instant::now();
	engine
		.settle_sidecar_within(NAME, &sidecar(), Origin::StartedNow, SIDECAR_READY_BOUND)
		.await
		.unwrap();
	assert!(started.elapsed() >= STABILITY_WINDOW);
	assert!(inspects.load(Ordering::SeqCst) >= 3);
}
