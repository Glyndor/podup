//! Creating and starting a container when the Podman socket is slow to answer.
//!
//! On a loaded host the daemon can take longer than the client deadline to
//! answer a create or a start. The request may or may not have landed, and the
//! transport cannot tell which. The container's own state can, so I ask for it
//! before deciding anything.
//!
//! A start is never sent twice. Two starts travel on two connections, and the
//! daemon may process them in either order; a one-shot job (a migration) that
//! exits quickly would then find the second start on an `exited` container and
//! run again. So after a timed-out start I only watch the container, and I
//! report success when it shows that it has started.
//!
//! A create is sent again when the first one did not land, because the daemon
//! refuses a second container of the same name with a 409 (or a 500 that says
//! "already exists"). A container found under that name is taken as the one
//! this call created only when it carries the request label of this
//! invocation (`podup.create-request`). That label proves that this call sent
//! the create: a container an earlier run left under the name never carries
//! it, and neither does one that an earlier create finishes late. The state,
//! the config hash and the image are a second guard, checked after the label:
//! the container must not have started, it must carry the config hash this
//! call sent, and it must be the image the service resolves to now (the rule
//! of `Engine::unchanged`). An earlier run can leave a container under the
//! same name with an older image. After an unanswered create the daemon may
//! still create the container later; the warning says so.

use std::time::Duration;

use crate::engine::lifecycle::ContainerTarget;
use crate::engine::Engine;
use crate::libpod::types::container::ContainerListEntry;
use crate::libpod::{urlencoded, PodmanError, API_PREFIX};

/// The pauses I wait before each look at the container. For a start they are
/// the watch after a timed-out start. For a create they are the pauses before
/// each resend.
const SLOW_SOCKET_PAUSES: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(5)];

/// The label that carries the config hash of a container podup created.
const CONFIG_HASH_LABEL: &str = "podup.config-hash";

/// The label that names the invocation that sent a create.
const CREATE_REQUEST_LABEL: &str = "podup.create-request";

/// Whether a state says the container ran at some point. Only such a state
/// proves that a start landed. An empty or unknown state proves nothing, so it
/// does not count.
pub(super) fn has_started(state: &str) -> bool {
	[
		"running",
		"paused",
		"exited",
		"stopped",
		"stopping",
		"removing",
		"restarting",
	]
	.iter()
	.any(|s| state.eq_ignore_ascii_case(s))
}

/// Whether a state says the container exists and has not run yet. Only such a
/// container may be taken as the one a create made.
fn not_started_yet(state: &str) -> bool {
	["created", "configured", "initialized"]
		.iter()
		.any(|s| state.eq_ignore_ascii_case(s))
}

/// A fresh id for one invocation's create. It is made once per call and sent
/// with every resend, so a container that carries it was created by this call.
fn create_request_id() -> String {
	use std::hash::{BuildHasher, Hasher};
	let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
	hasher.write_u32(std::process::id());
	format!("{:016x}", hasher.finish())
}

/// The spec with the request label added to its `labels`. `None` when the spec
/// cannot carry it: it does not serialise, it is not an object, or its
/// `labels` is present and is not an object.
fn with_request_label<S: serde::Serialize>(spec: &S, request: &str) -> Option<serde_json::Value> {
	let mut body = serde_json::to_value(spec).ok()?;
	let object = body.as_object_mut()?;
	let labels = object
		.entry("labels")
		.or_insert_with(|| serde_json::json!({}));
	labels.as_object_mut()?.insert(
		CREATE_REQUEST_LABEL.to_string(),
		serde_json::Value::String(request.to_string()),
	);
	Some(body)
}

/// The create response for the container the listing shows, when that
/// container carries the request label of this call, has not started, and
/// carries the config hash this call sent. Without a request or a hash to
/// compare, nothing is adopted, whatever the state.
fn created_response(
	entry: &ContainerListEntry,
	request: Option<&str>,
	expected_hash: Option<&str>,
) -> Option<serde_json::Value> {
	let request = request?;
	if entry.labels.get(CREATE_REQUEST_LABEL).map(String::as_str) != Some(request) {
		return None;
	}
	let hash = expected_hash?;
	if !not_started_yet(&entry.state) {
		return None;
	}
	if entry.labels.get(CONFIG_HASH_LABEL).map(String::as_str) != Some(hash) {
		return None;
	}
	Some(serde_json::json!({ "Id": entry.id }))
}

/// The warning for a create that timed out and left no container under its
/// name. The daemon may still create it after this error; a later `up` keeps a
/// container left under this name only if it is still what the service asks
/// for, and replaces it otherwise.
fn warn_create_may_still_land(container_name: &str) {
	tracing::warn!(
		"{container_name}: the Podman socket did not answer the create, and the container is not there yet. The daemon may still create it after this error; a later `up` keeps a container left under this name only if it is still what the service asks for, and replaces it otherwise"
	);
}

impl Engine {
	/// Start a container. The start is sent once. After a timed-out start I watch
	/// the container through `SLOW_SOCKET_PAUSES`, and I report success only when
	/// it shows that the start landed. If it has not started after the whole
	/// watch, the timeout is the answer; I do not send the start again.
	pub(in crate::backends::engine) async fn start_surviving_timeout(
		&self,
		container_name: &str,
	) -> std::result::Result<(), PodmanError> {
		let path = format!(
			"{API_PREFIX}/containers/{}/start",
			urlencoded(container_name)
		);
		let timeout = match self.client.post_empty_ok(&path).await {
			Ok(()) => return Ok(()),
			Err(e) if e.is_timeout() => e,
			Err(e) => return Err(e),
		};
		// The request may still be on its way through a busy daemon, so I watch
		// the container for a while before giving up on it.
		for pause in SLOW_SOCKET_PAUSES {
			tokio::time::sleep(pause).await;
			match self
				.container_entry(ContainerTarget::Name(container_name))
				.await
			{
				Ok(Some(entry)) if has_started(&entry.state) => {
					tracing::warn!(
						"{container_name}: the Podman socket did not answer the start, but the container is {}, so the start landed",
						entry.state
					);
					return Ok(());
				}
				// Not started yet: keep watching.
				Ok(Some(_)) => {}
				// The container is gone, or its state cannot be read.
				_ => return Err(timeout),
			}
		}
		let watched: u64 = SLOW_SOCKET_PAUSES.iter().map(Duration::as_secs).sum();
		tracing::warn!(
			"{container_name}: the Podman socket did not answer the start and the container has not started after {watched} s; the start is not sent again, because a second start could run a job twice"
		);
		Err(timeout)
	}

	/// Whether a container the listing shows is the one this call created. It
	/// must pass `created_response` (this call's request label, not started, same
	/// config hash) and record an image id equal to the one the service's image
	/// resolves to now. The image is looked up only after the cheap checks pass.
	/// An unresolvable image or a failed lookup is not adopted.
	async fn adoptable(
		&self,
		entry: &ContainerListEntry,
		request: Option<&str>,
		expected_hash: Option<&str>,
		image: &str,
	) -> Option<serde_json::Value> {
		let response = created_response(entry, request, expected_hash)?;
		if entry.image_id.is_empty() {
			return None;
		}
		match self.image_id(image).await {
			Ok(Some(id)) if id == entry.image_id => Some(response),
			_ => None,
		}
	}

	/// Create a container, sending the create again only when the first one did
	/// not land. The request label is made once per call and carried by every
	/// send. A spec that cannot carry the label is sent as it is, and nothing is
	/// adopted for it, because a listed container could not be shown to come
	/// from this call.
	pub(in crate::backends::engine) async fn create_surviving_timeout<S: serde::Serialize>(
		&self,
		container_name: &str,
		spec: &S,
		expected_hash: Option<&str>,
		image: &str,
	) -> std::result::Result<serde_json::Value, PodmanError> {
		let request = create_request_id();
		match with_request_label(spec, &request) {
			Some(body) => {
				self.create_with_request(
					container_name,
					&body,
					Some(&request),
					expected_hash,
					image,
				)
				.await
			}
			// This spec cannot carry the label: send it as it is and adopt nothing.
			None => {
				self.create_with_request(container_name, spec, None, expected_hash, image)
					.await
			}
		}
	}

	/// The create of `create_surviving_timeout`, with the request label already
	/// in `spec` when there is one. It sends `spec` as it is given and adopts a
	/// listed container only when `request` matches that container's label. The
	/// resend, the 409 and the last look follow the rules of the outer function.
	pub(super) async fn create_with_request<S: serde::Serialize>(
		&self,
		container_name: &str,
		spec: &S,
		request: Option<&str>,
		expected_hash: Option<&str>,
		image: &str,
	) -> std::result::Result<serde_json::Value, PodmanError> {
		let mut last = match self.post_create(spec).await {
			Ok(created) => return Ok(created),
			Err(e) if e.is_timeout() => e,
			Err(e) => return Err(e),
		};
		for pause in SLOW_SOCKET_PAUSES {
			match self
				.container_entry(ContainerTarget::Name(container_name))
				.await
			{
				Ok(Some(entry)) => {
					return match self.adoptable(&entry, request, expected_hash, image).await {
						Some(response) => {
							tracing::warn!(
								"{container_name}: the Podman socket did not answer the create, but the container exists, so the create landed"
							);
							Ok(response)
						}
						None => Err(last),
					};
				}
				Ok(None) => {}
				Err(_) => {
					warn_create_may_still_land(container_name);
					return Err(last);
				}
			}
			tracing::warn!(
				"{container_name}: the Podman socket did not answer the create and the container does not exist; sending it again"
			);
			tokio::time::sleep(pause).await;
			match self.post_create(spec).await {
				Ok(created) => return Ok(created),
				Err(e) if e.is_timeout() => last = e,
				// The first create landed while I was waiting, so the container
				// exists now. Adopt it only when it is the one this call made.
				Err(e) if e.is_already_exists() => {
					return match self
						.container_entry(ContainerTarget::Name(container_name))
						.await
					{
						Ok(Some(entry)) => self
							.adoptable(&entry, request, expected_hash, image)
							.await
							.ok_or(e),
						_ => Err(e),
					};
				}
				Err(e) => return Err(e),
			}
		}
		// The last attempt timed out too: one last look at the listing.
		match self
			.container_entry(ContainerTarget::Name(container_name))
			.await
		{
			Ok(Some(entry)) => self
				.adoptable(&entry, request, expected_hash, image)
				.await
				.ok_or(last),
			_ => {
				warn_create_may_still_land(container_name);
				Err(last)
			}
		}
	}

	/// One `POST /containers/create`, with no retry of its own.
	async fn post_create<S: serde::Serialize>(
		&self,
		spec: &S,
	) -> std::result::Result<serde_json::Value, PodmanError> {
		self.client
			.post_json::<_, serde_json::Value>(&format!("{API_PREFIX}/containers/create"), spec)
			.await
	}
}

#[cfg(all(test, unix))]
mod tests;

#[cfg(all(test, unix))]
mod create_tests;

#[cfg(all(test, unix))]
mod recovery_tests;
