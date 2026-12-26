use super::render_line;

#[test]
fn the_prefix_is_printed_unless_it_is_turned_off() {
	assert_eq!(render_line("web-1", false, "hi\n"), "web-1 | hi\n");
	assert_eq!(render_line("web-1", true, "hi\n"), "hi\n");
}

/// A container that has just stopped: its status, its exit code and its restart
/// policy, as the inspect reports them.
#[cfg(unix)]
fn stopped(exit_code: i64, policy: &str) -> String {
	format!(
		r#"{{"State":{{"Status":"exited","ExitCode":{exit_code}}},"HostConfig":{{"RestartPolicy":{{"Name":"{policy}"}}}}}}"#
	)
}

/// The engine answers the stream and the inspect of `proj-web-1` in turn: the
/// first stream ends clean with no output; the second delivers one line. The
/// inspect reports the container stopped under `always` on its first read, running
/// on the next, and stopped under `no` after that.
#[cfg(unix)]
mod restart {
	use std::sync::atomic::{AtomicUsize, Ordering};

	use super::super::super::phase::StreamEnd;
	use super::super::{now_stamp, Follow};
	use crate::engine::fake_podman::{self, FakeReply};
	use crate::engine::{AttachOptions, AttachOutcome, Engine};

	fn file() -> crate::compose::types::ComposeFile {
		crate::parse_str("services:\n  web:\n    image: img\n").unwrap()
	}

	fn engine(fake: &fake_podman::FakePodman) -> Engine {
		Engine::with_base_dir(fake.client(), "proj".into(), std::env::temp_dir())
	}

	/// One multiplexed stdout frame carrying `hello`.
	const LINE: &str = "\u{1}\0\0\0\0\0\0\u{5}hello";

	#[tokio::test]
	async fn a_container_that_restarts_is_followed_again_and_the_attach_goes_on() {
		let logs = AtomicUsize::new(0);
		let inspects = AtomicUsize::new(0);
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return match logs.fetch_add(1, Ordering::SeqCst) {
					0 => FakeReply::ChunkedEnd(vec![]),
					1 => FakeReply::ChunkedEnd(vec![LINE.to_string()]),
					_ => FakeReply::ChunkedEnd(vec![]),
				};
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return FakeReply::Body(
					200,
					match inspects.fetch_add(1, Ordering::SeqCst) {
						0 => r#"{"RestartCount":0,"State":{"Status":"running"}}"#.to_string(),
						1 => super::stopped(1, "always"),
						2 => r#"{"RestartCount":1,"State":{"Status":"running"}}"#.to_string(),
						_ => super::stopped(0, "no"),
					},
				);
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});

		let summary = engine(&fake)
			.attach_logs_with(&file(), &AttachOptions::new())
			.await
			.expect("the attach ends once the container stays down");

		assert_eq!(summary.outcome, AttachOutcome::StreamsEnded);
		let requests = fake.requests.lock().unwrap().clone();
		let follows: Vec<&String> = requests.iter().filter(|r| r.contains("/logs")).collect();
		assert_eq!(
			follows.len(),
			2,
			"the stream is followed again: {requests:?}"
		);
		assert!(follows[1].contains("&since="), "{requests:?}");
		assert!(
			!requests.iter().any(|r| r.contains("/stop")),
			"{requests:?}"
		);
	}

	/// A container that stops for good under a policy that does not restart it
	/// after a clean exit is followed once, and the attach ends as it did before.
	#[tokio::test]
	async fn a_container_that_stays_down_is_followed_once() {
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(vec![]);
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return FakeReply::Body(200, super::stopped(0, "on-failure"));
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});

		let summary = engine(&fake)
			.attach_logs_with(&file(), &AttachOptions::new())
			.await
			.expect("a container that stays down ends the attach");

		assert_eq!(summary.outcome, AttachOutcome::StreamsEnded);
		let requests = fake.requests.lock().unwrap().clone();
		assert_eq!(
			requests.iter().filter(|r| r.contains("/logs")).count(),
			1,
			"{requests:?}"
		);
	}

	/// Under an abort flag the first stop is the event, so a container that its
	/// restart policy would start again is not followed again and not asked about.
	#[tokio::test]
	async fn an_abort_flag_ends_the_follow_at_the_first_stop() {
		let inspects = AtomicUsize::new(0);
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(vec![]);
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return FakeReply::Body(
					200,
					match inspects.fetch_add(1, Ordering::SeqCst) {
						0 => super::stopped(1, "always"),
						_ => r#"{"State":{"Status":"running"}}"#.to_string(),
					},
				);
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});

		let (_, _, end) = engine(&fake)
			.follow_container(Follow {
				service: "web",
				display: "web-1",
				container: "proj-web-1",
				timestamps: false,
				no_log_prefix: false,
				check_failure: false,
				follow_restarts: false,
			})
			.await;

		assert_eq!(end, StreamEnd::ContainerStopped);
		let requests = fake.requests.lock().unwrap().clone();
		assert_eq!(
			requests.iter().filter(|r| r.contains("/logs")).count(),
			1,
			"{requests:?}"
		);
		assert!(
			!requests.iter().any(|r| r.contains("/json")),
			"{requests:?}"
		);
	}

	/// The `since` value of the `/logs` request at `index`, with its colons back.
	fn since_of(requests: &[String], index: usize) -> String {
		let follows: Vec<&String> = requests.iter().filter(|r| r.contains("/logs")).collect();
		follows[index]
			.split("since=")
			.nth(1)
			.expect("the request carries since=")
			.split('&')
			.next()
			.unwrap_or_default()
			.replace("%3A", ":")
	}

	/// `proj-web-1` is followed once, as the service `web`, with `follow_restarts`.
	async fn follow_web(fake: &fake_podman::FakePodman, follow_restarts: bool) -> StreamEnd {
		let (_, _, end) = engine(fake)
			.follow_container(Follow {
				service: "web",
				display: "web-1",
				container: "proj-web-1",
				timestamps: false,
				no_log_prefix: false,
				check_failure: false,
				follow_restarts,
			})
			.await;
		end
	}

	/// A state that cannot be read after a stream ends does not show that the
	/// container stopped, so the follow ends as broken.
	#[tokio::test]
	async fn a_failed_state_read_after_a_stream_ends_breaks_the_follow() {
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(vec![]);
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return FakeReply::Body(500, r#"{"message":"busy"}"#.to_string());
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});
		assert_eq!(follow_web(&fake, true).await, StreamEnd::Broke);
		let requests = fake.requests.lock().unwrap().clone();
		assert_eq!(
			requests.iter().filter(|r| r.contains("/logs")).count(),
			1,
			"{requests:?}"
		);
	}

	/// A container removed when its stream ends is gone for good: the follow ends
	/// once, as stopped, and opens no second stream.
	#[tokio::test]
	async fn a_container_removed_when_its_stream_ends_is_not_followed_again() {
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(vec![]);
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});
		assert_eq!(follow_web(&fake, true).await, StreamEnd::ContainerStopped);
		let requests = fake.requests.lock().unwrap().clone();
		assert_eq!(
			requests.iter().filter(|r| r.contains("/logs")).count(),
			1,
			"{requests:?}"
		);
	}

	/// A container that stopped with a failure under `on-failure` is started again,
	/// so its stream is opened again from the end of the first one.
	#[tokio::test]
	async fn a_container_that_stopped_on_failure_is_followed_again() {
		let logs = AtomicUsize::new(0);
		let inspects = AtomicUsize::new(0);
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(match logs.fetch_add(1, Ordering::SeqCst) {
					1 => vec![LINE.to_string()],
					_ => vec![],
				});
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return FakeReply::Body(
					200,
					match inspects.fetch_add(1, Ordering::SeqCst) {
						0 => r#"{"RestartCount":0,"State":{"Status":"running"}}"#.to_string(),
						1 => super::stopped(1, "on-failure"),
						2 => r#"{"RestartCount":1,"State":{"Status":"running"}}"#.to_string(),
						_ => super::stopped(0, "no"),
					},
				);
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});
		assert_eq!(follow_web(&fake, true).await, StreamEnd::ContainerStopped);
		let requests = fake.requests.lock().unwrap().clone();
		let follows: Vec<&String> = requests.iter().filter(|r| r.contains("/logs")).collect();
		assert_eq!(follows.len(), 2, "{requests:?}");
		assert!(follows[1].contains("&since="), "{requests:?}");
	}

	/// The stream that follows a restart starts at the stamp of the moment the
	/// previous one ended, with nanoseconds, so a line written earlier in the same
	/// second is not sent again.
	#[tokio::test]
	async fn a_resumed_stream_starts_at_the_stamp_of_its_end_not_the_whole_second() {
		let inspects = AtomicUsize::new(0);
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(vec![]);
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return FakeReply::Body(
					200,
					match inspects.fetch_add(1, Ordering::SeqCst) {
						0 => r#"{"RestartCount":0,"State":{"Status":"running"}}"#.to_string(),
						1 => super::stopped(1, "always"),
						2 => r#"{"RestartCount":1,"State":{"Status":"running"}}"#.to_string(),
						_ => super::stopped(0, "no"),
					},
				);
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});
		let before = now_stamp();
		assert_eq!(follow_web(&fake, true).await, StreamEnd::ContainerStopped);
		let after = now_stamp();
		let requests = fake.requests.lock().unwrap().clone();
		let since = since_of(&requests, 1);
		// The stamps have one width, so comparing the strings compares the instants.
		assert!(since.contains('.') && since.ends_with('Z'), "{since}");
		assert!(
			before <= since && since <= after,
			"{since} is not between {before} and {after}"
		);
	}

	/// A stream that ends while the container is up, with its restart count not
	/// risen, did not follow a restart: the follow opens no second stream.
	#[tokio::test]
	async fn a_stream_that_ends_under_a_running_container_is_not_followed_again() {
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(vec![]);
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return FakeReply::Body(
					200,
					r#"{"RestartCount":0,"State":{"Status":"running"},"HostConfig":{"RestartPolicy":{"Name":"always"}}}"#
						.to_string(),
				);
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});
		assert_eq!(follow_web(&fake, true).await, StreamEnd::Broke);
		let requests = fake.requests.lock().unwrap().clone();
		assert_eq!(
			requests.iter().filter(|r| r.contains("/logs")).count(),
			1,
			"{requests:?}"
		);
	}

	/// A stream that ends under a running container that did not restart makes
	/// the attach a broken read: no container is named as the one that stopped,
	/// and the attach reports the output as cut short.
	#[tokio::test]
	async fn a_running_container_that_did_not_restart_breaks_the_attach() {
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(vec![]);
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return FakeReply::Body(
						200,
						r#"{"RestartCount":0,"State":{"Status":"running"},"HostConfig":{"RestartPolicy":{"Name":"always"}}}"#
							.to_string(),
					);
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});
		let summary = engine(&fake)
			.attach_logs_with(&file(), &AttachOptions::new())
			.await
			.expect("the attach ends with its summary");
		assert_eq!(summary.outcome, AttachOutcome::StreamBroke);
		assert_eq!(summary.service, None);
		assert_eq!(summary.exit_code, None);
	}

	/// A first state read that fails leaves no count to compare with. A container
	/// that is up when its stream ends may have restarted unseen, so it is followed
	/// again from that moment; the count read then is the baseline, and the next
	/// end under the same count is a container that is up and did not restart.
	#[tokio::test]
	async fn a_running_container_after_a_failed_first_read_is_followed_again() {
		let inspects = AtomicUsize::new(0);
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(vec![]);
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return match inspects.fetch_add(1, Ordering::SeqCst) {
					0 => FakeReply::Body(500, r#"{"message":"busy"}"#.to_string()),
					_ => FakeReply::Body(
						200,
						r#"{"RestartCount":1,"State":{"Status":"running"},"HostConfig":{"RestartPolicy":{"Name":"always"}}}"#
							.to_string(),
					),
				};
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});
		assert_eq!(follow_web(&fake, true).await, StreamEnd::Broke);
		let requests = fake.requests.lock().unwrap().clone();
		let streams: Vec<&String> = requests.iter().filter(|r| r.contains("/logs")).collect();
		assert_eq!(streams.len(), 2, "{requests:?}");
		assert!(streams[1].contains("since="), "{requests:?}");
	}

	/// A first state read that fails is no count, and a container that then stops and
	/// is up with a restart count of one is followed again from the end of its
	/// stream: the second stream is opened with `since=`.
	#[tokio::test]
	async fn a_restart_seen_after_a_failed_first_read_opens_the_stream_again() {
		let logs = AtomicUsize::new(0);
		let inspects = AtomicUsize::new(0);
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return match logs.fetch_add(1, Ordering::SeqCst) {
					0 => FakeReply::ChunkedEnd(vec![]),
					_ => FakeReply::ChunkedEnd(vec![LINE.to_string()]),
				};
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return match inspects.fetch_add(1, Ordering::SeqCst) {
					0 => FakeReply::Body(500, r#"{"message":"busy"}"#.to_string()),
					_ => FakeReply::Body(
						200,
						r#"{"RestartCount":1,"State":{"Status":"running"},"HostConfig":{"RestartPolicy":{"Name":"always"}}}"#
							.to_string(),
					),
				};
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});
		let _ = follow_web(&fake, true).await;
		let requests = fake.requests.lock().unwrap().clone();
		let streams: Vec<&String> = requests.iter().filter(|r| r.contains("/logs")).collect();
		assert_eq!(streams.len(), 2, "{requests:?}");
		assert!(streams[1].contains("since="), "{requests:?}");
	}

	/// A container with no restart policy in its inspect is not started again after a
	/// stop: the follow ends with its one stream.
	#[tokio::test]
	async fn a_container_with_no_restart_policy_is_followed_once() {
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(vec![]);
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return FakeReply::Body(
					200,
					r#"{"RestartCount":0,"State":{"Status":"exited"}}"#.to_string(),
				);
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});
		assert_eq!(follow_web(&fake, true).await, StreamEnd::ContainerStopped);
		let requests = fake.requests.lock().unwrap().clone();
		assert_eq!(
			requests.iter().filter(|r| r.contains("/logs")).count(),
			1,
			"{requests:?}"
		);
	}

	/// A policy that would start the container again, which does not rise its restart
	/// count within the wait, ends the follow as stopped after one stream.
	#[tokio::test(start_paused = true)]
	async fn a_restart_policy_whose_count_never_rises_ends_the_follow_after_the_wait() {
		let fake = fake_podman::start_replying(move |method, target| {
			if method == "GET" && target.contains("/proj-web-1/logs") {
				return FakeReply::ChunkedEnd(vec![]);
			}
			if method == "GET" && target.contains("/proj-web-1/json") {
				return FakeReply::Body(200, super::stopped(0, "always"));
			}
			FakeReply::Body(404, r#"{"message":"not found"}"#.to_string())
		});
		assert_eq!(follow_web(&fake, true).await, StreamEnd::ContainerStopped);
		let requests = fake.requests.lock().unwrap().clone();
		assert_eq!(
			requests.iter().filter(|r| r.contains("/logs")).count(),
			1,
			"{requests:?}"
		);
	}
}
