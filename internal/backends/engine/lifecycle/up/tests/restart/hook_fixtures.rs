//! Shared fixtures of the hook transport tests: the probe that observes a hook's
//! attached session, and the host that serves it.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;

use super::restart_fixtures::{Listing, CURRENT};
use crate::engine::fake_podman::{self, FakePodman, FakeReply};

/// What a test observes of a hook's attached exec session: that it opened, that
/// the client closed it, and whether the fake saw the client go.
#[derive(Clone)]
pub(super) struct HookProbe {
	pub(super) started: Arc<Notify>,
	pub(super) closed: Arc<Notify>,
	pub(super) peer_closed: Arc<AtomicBool>,
}

impl HookProbe {
	pub(super) fn new() -> Self {
		Self {
			started: Arc::new(Notify::new()),
			closed: Arc::new(Notify::new()),
			peer_closed: Arc::new(AtomicBool::new(false)),
		}
	}

	/// The reply that opens this probe's session, with `every` as its output period.
	pub(super) fn reply(&self, every: Option<Duration>) -> FakeReply {
		FakeReply::HookStream {
			every,
			started: self.started.clone(),
			closed: self.closed.clone(),
			peer_closed: self.peer_closed.clone(),
		}
	}
}

/// A daemon whose hook session is `probe`'s. The container list is `listing`;
/// exec inspection reports exit zero; every other route answers as
/// `hook_never_returns` does.
pub(super) fn hook_host(listing: Listing, probe: HookProbe, every: Option<Duration>) -> FakePodman {
	fake_podman::start_replying(move |method, target| {
		if method == "GET" && target.contains("/containers/json") {
			return FakeReply::Body(200, listing.lock().unwrap().clone());
		}
		if method == "POST" && target.contains("/exec/") && target.ends_with("/start") {
			return probe.reply(every);
		}
		if method == "POST" && target.contains("/exec") {
			return FakeReply::Body(200, r#"{"Id":"exec-1"}"#.to_string());
		}
		if method == "GET" && target.contains("/exec/") && target.ends_with("/json") {
			return FakeReply::Body(200, r#"{"ExitCode":0}"#.to_string());
		}
		if method == "GET" && target.contains("/images/") && target.ends_with("/json") {
			return FakeReply::Body(200, format!(r#"{{"Id":"{CURRENT}"}}"#));
		}
		if method == "GET" && (target.contains("/networks") || target.contains("/volumes")) {
			return FakeReply::Body(200, "[]".to_string());
		}
		if method == "GET" {
			return FakeReply::Body(404, r#"{"message":"not found"}"#.to_string());
		}
		FakeReply::Body(200, "{}".to_string())
	})
}
