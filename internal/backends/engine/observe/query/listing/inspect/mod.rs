//! Container inspection commands: `top`, `port`, and the single-service
//! `attach` command.
//!
//! The multi-service log-attach subsystem (`attach_logs`,
//! `attach_logs_with_options`, `attach_logs_with`, the `AttachOutcome` /
//! `AttachOptions` / `AttachSummary` types and the abort-path plumbing) lives
//! in `attach.rs`; this file keeps the smaller surface that doesn't share
//! those types.

mod attach_stream;
mod helpers;

use futures_util::StreamExt;

use crate::compose::types::ComposeFile;
use crate::error::{ComposeError, Result};
use crate::libpod::{urlencoded, API_PREFIX};

use crate::backends::engine::observe::query::Engine;
use crate::backends::engine::project::replicas::{order_replicas, resolve_replica_name};
use attach_stream::write_attach_frame;
use helpers::{dedup_preserving_order, is_running_status, parse_port_proto, process_table};

// The two pure helpers `images` and `ps` reach for: the age renderer for
// their CREATED cells and the image-reference splitter for the `images`
// table. Both live outside this folder, so the folder edge re-exports them
// and a caller never has to name `helpers` to get one.
pub(in crate::backends::engine::observe::query) use helpers::{humanize_age, split_repo_tag};

impl Engine {
	/// Display running processes in each service container (`docker compose top`).
	///
	/// If `target_services` is empty, all services are queried.
	pub async fn top(&self, file: &ComposeFile, target_services: &[String]) -> Result<()> {
		self.top_with_options(file, target_services, false).await
	}

	/// `top` with `docker compose top`-style options: `--format json` emits a
	/// structured array of `{Container, Titles, Processes}` instead of the table.
	pub async fn top_with_options(
		&self,
		file: &ComposeFile,
		target_services: &[String],
		json: bool,
	) -> Result<()> {
		let names: Vec<String> = if target_services.is_empty() {
			file.services.keys().cloned().collect()
		} else {
			for name in target_services {
				if !file.services.contains_key(name) {
					return Err(crate::error::ComposeError::ServiceNotFound(name.clone()));
				}
			}
			// Deduplicate repeated positionals (`top web web`) preserving order, so
			// a service's process block is not rendered twice and we avoid redundant
			// `/top` API calls, matching docker compose top.
			dedup_preserving_order(target_services)
		};

		// Resolve every selected service's running replicas in a single
		// `/containers/json` round-trip, the same bulk path `logs`/`port`/
		// `exec`/`cp` already share (#1445). The per-service
		// `running_replica_names` helper used to sit here, costing one
		// listing GET per service: 40 services meant 40 GETs for a single
		// `podup top` (#1742). A service absent from the bulk map yields no
		// names; matching the per-service helper's "no fallback to static
		// names" contract (#1250).
		let live_by_service = self.live_project_running_replicas_sorted().await?;

		let mut json_rows: Vec<serde_json::Value> = Vec::new();
		for name in &names {
			// Only running containers are asked for their process list, so a
			// stopped replica is skipped before the call rather than after it
			// fails: `/top` answers a non-running container with an HTTP 500, and
			// the rule below (that a non-404 must surface) is deliberate and
			// stays. Measured against `docker compose top` v5.1.3 on the same
			// Podman socket: it omits a stopped service, prints the rest and exits
			// 0 (#1250).
			let containers: &[String] = live_by_service.get(name).map(Vec::as_slice).unwrap_or(&[]);
			for container_name in containers {
				let path = format!(
					"{API_PREFIX}/containers/{}/top?ps_args=-ef",
					urlencoded(container_name),
				);
				match self
					.client
					.get_json::<crate::libpod::types::container::TopResponse>(&path)
					.await
				{
					Ok(result) if json => json_rows.push(serde_json::json!({
						"Container": container_name,
						"Titles": result.titles,
						"Processes": result.processes,
					})),
					Ok(result) => {
						// The container name is the only navigation aid when several
						// are listed, so it carries the same identity colour it has in
						// `ps` and `logs` rather than being merely bold.
						crate::ui::print_identity_header(container_name)?;
						let titles = result.titles.clone().unwrap_or_default();
						let processes = result.processes.clone().unwrap_or_default();
						Self::print_process_table(&titles, &processes)?;
					}
					// A container removed between the listing above and this call
					// (404) is tolerated; any other failure (an unreachable socket,
					// a container that died in that same window) is a real error
					// that must surface with a non-zero exit instead of being
					// swallowed into a warning.
					Err(e) if e.is_status(404) => {
						tracing::debug!("top {container_name}: {e}")
					}
					Err(e) => return Err(ComposeError::Podman(e)),
				}
			}
		}
		if json {
			crate::ui::outln!("{}", crate::engine::to_pretty_json("top.row", &json_rows)?)?;
		}
		Ok(())
	}

	/// Render one container's process list.
	///
	/// On `ui::Table` rather than the hand-rolled aligner it replaces: cells are
	/// escaped and columns sized in one place, so `top` stops being a third
	/// layout dialect that has to be fixed separately every time. The escaping
	/// is not incidental: these cells hold a process `argv` read out of a
	/// container, which is attacker-controlled.
	///
	/// The bookkeeping columns are dimmed so the command line is what the eye
	/// lands on. Before this, `top` styled its two header lines and left every
	/// process row flat, which on a busy container is the whole output.
	fn print_process_table(titles: &[String], processes: &[Vec<String>]) -> Result<()> {
		if let Some(table) = process_table(titles, processes) {
			table.print()?;
		}
		Ok(())
	}

	/// Print the public port for a given private port of a service container.
	///
	/// `proto` should be `"tcp"` or `"udp"`. Prints `HOST:PORT` to stdout.
	pub async fn port(
		&self,
		file: &ComposeFile,
		service_name: &str,
		private_port: &str,
		proto: &str,
	) -> Result<()> {
		self.port_with_index(file, service_name, private_port, proto, None)
			.await
	}

	/// Like [`Engine::port`] but targets a specific replica via `--index`
	/// (1-based); `None` uses the first replica.
	pub async fn port_with_index(
		&self,
		file: &ComposeFile,
		service_name: &str,
		private_port: &str,
		proto: &str,
		index: Option<u32>,
	) -> Result<()> {
		let (port, proto) = parse_port_proto(private_port, proto)?;

		let service = file
			.services
			.get(service_name)
			.ok_or_else(|| crate::error::ComposeError::ServiceNotFound(service_name.into()))?;
		// Resolve against the containers Podman actually has, not the static
		// compose replica count: a service scaled purely via CLI `--scale` has no
		// `scale:` in the file, so the static count is 1 and would target the
		// never-created un-indexed base name. Falls back to the static names
		// when nothing is running yet. One-off `run` containers are not replicas,
		// so they are left out of the names `--index` counts.
		let live = match self.live_service_replicas().await?.remove(service_name) {
			Some(names) if !names.is_empty() => names,
			_ => self.replica_names(service_name, service),
		};
		let base = self.container_name(service_name, service);
		let container_name = resolve_replica_name(service_name, &base, &live, index)?;

		let path = format!(
			"{API_PREFIX}/containers/{}/json",
			urlencoded(&container_name),
		);
		let info = match self
			.client
			.get_json::<crate::libpod::types::container::ContainerInspect>(&path)
			.await
		{
			Ok(info) => info,
			// Translate a missing container into a friendly not-found rather than
			// surfacing a raw podman 404.
			Err(e) if e.is_status(404) => {
				return Err(crate::error::ComposeError::ServiceNotFound(format!(
					"{service_name} (no running container '{container_name}')"
				)));
			}
			Err(e) => return Err(ComposeError::Podman(e)),
		};

		let key = format!("{port}/{proto}");
		let binding = info
			.network_settings
			.and_then(|ns| ns.ports.get(&key).cloned().flatten())
			.and_then(|bindings| bindings.into_iter().next());

		match binding {
			Some(b) => {
				let host = b.host_ip.as_deref().unwrap_or("0.0.0.0");
				let port = b.host_port.as_deref().unwrap_or("");
				crate::ui::outln!("{host}:{port}")?;
				Ok(())
			}
			// No binding is a failure, not an empty answer. Printing a blank line
			// and exiting 0 made `HOST=$(podup port web 80)` yield an empty string
			// with a success status, so a script cannot tell "not published" from
			// "published at ''". docker compose exits 1 with a message here.
			//
			// The variant is `StreamTruncated` rather than `Unsupported` on
			// purpose: `Unsupported` renders as `unsupported feature: ...`, the
			// label reserved for compose features podup does not implement.
			// "this service does not publish that port" is not such a feature,
			// it is a property of the running service, and labelling it
			// `unsupported feature:` read as a podup limitation. The variant
			// renders the sentence verbatim under the CLI's own prefix (#1697).
			None => Err(ComposeError::PortNotPublished(format!(
				"{service_name} publishes no host port for {port}/{proto}"
			))),
		}
	}

	/// The state Podman reports for `container`, or an empty string when it
	/// reports none.
	async fn container_status(&self, container: &str) -> Result<String> {
		let path = format!("{API_PREFIX}/containers/{}/json", urlencoded(container));
		let info = self
			.client
			.get_json::<crate::libpod::types::container::ContainerInspect>(&path)
			.await
			.map_err(ComposeError::Podman)?;
		Ok(info.state.and_then(|s| s.status).unwrap_or_default())
	}

	/// The replica `attach` follows when no `--index` is given, with its status:
	/// the lowest-numbered running one. When none runs it is the lowest-numbered
	/// one, so the caller reports that container as not running. A replica that
	/// was removed after the listing is skipped. A service with no replica at all
	/// is an error.
	async fn default_replica(
		&self,
		service_name: &str,
		base: &str,
		live: &[String],
	) -> Result<(String, String)> {
		let mut first = None;
		for name in order_replicas(base, live) {
			let status = match self.container_status(&name).await {
				Ok(status) => status,
				Err(ComposeError::Podman(e)) if e.is_status(404) => continue,
				Err(e) => return Err(e),
			};
			if is_running_status(&status) {
				return Ok((name, status));
			}
			if first.is_none() {
				first = Some((name, status));
			}
		}
		first.ok_or_else(|| {
			ComposeError::Unsupported(format!(
				"attach: no running container for service '{service_name}'"
			))
		})
	}

	/// Attach to a single service container's output (`docker compose attach`).
	///
	/// Streams the first replica's stdout/stderr (follow) to this process's
	/// stdout/stderr with no prefix, until the container stops. podup never
	/// attaches STDIN (it allocates no TTY), so this is output-only.
	pub async fn attach(&self, file: &ComposeFile, service_name: &str) -> Result<()> {
		self.attach_with_index(file, service_name, None).await
	}

	/// Like [`Engine::attach`] but targets a specific replica via `--index`
	/// (1-based); `None` follows the lowest-numbered running replica. This is
	/// what lets `attach` reach a scaled service's later replicas.
	pub async fn attach_with_index(
		&self,
		file: &ComposeFile,
		service_name: &str,
		index: Option<u32>,
	) -> Result<()> {
		let service = file
			.services
			.get(service_name)
			.ok_or_else(|| ComposeError::ServiceNotFound(service_name.into()))?;
		// Replicas are numbered from one, so index 0 is refused here, before the
		// daemon is asked anything.
		if index == Some(0) {
			return Err(ComposeError::ReplicaIndex {
				service: service_name.to_string(),
				index: 0,
			});
		}
		// Resolve against the containers Podman actually has so a service scaled at
		// runtime (`up --scale=3` => `…-1`/`…-2`/`…-3`) attaches to a real replica
		// instead of the unsuffixed base name, which would 404. The replicas are
		// numbered by their number, as `exec` and `cp` number them, and one-off
		// `run` containers are not replicas.
		let live = self
			.live_service_replicas()
			.await?
			.remove(service_name)
			.unwrap_or_default();
		let base = self.container_name(service_name, service);
		let (container, status) = match index {
			Some(i) => {
				let container = resolve_replica_name(service_name, &base, &live, index)?;
				// The replica was listed a moment ago: one removed since is a missing
				// replica, the same error an `--index` out of range gives.
				let status = match self.container_status(&container).await {
					Ok(status) => status,
					Err(ComposeError::Podman(e)) if e.is_status(404) => {
						return Err(ComposeError::ReplicaIndex {
							service: service_name.to_string(),
							index: i,
						})
					}
					Err(e) => return Err(e),
				};
				(container, status)
			}
			None => self.default_replica(service_name, &base, &live).await?,
		};

		// `docker compose attach` errors when the target is not running. Without
		// this check the libpod logs endpoint replays the *entire* history of a
		// stopped container and then ends the stream, so `attach` would print the
		// whole log and exit 0. Inspect the state first and fail closed otherwise.
		if !is_running_status(&status) {
			let shown = if status.is_empty() {
				"unknown"
			} else {
				&status
			};
			return Err(ComposeError::Unsupported(format!(
				"cannot attach to {container}: container is not running (state: {shown})"
			)));
		}

		let path = format!(
			"{API_PREFIX}/containers/{}/logs?{}",
			urlencoded(&container),
			attach_log_query(),
		);
		// A service that exists in the compose file but has no created container
		// answers 404 here; surface a friendly "service X is not running" instead
		// of leaking a raw libpod HTTP 404, mirroring the ServiceNotFound a service
		// absent from compose gets.
		let resp = match self.client.get_stream(&path).await {
			Ok(r) => r,
			Err(e) if e.is_status(404) => {
				return Err(ComposeError::NotRunning(service_name.into()))
			}
			Err(e) => return Err(ComposeError::Podman(e)),
		};
		// The libpod `/logs` endpoint always frames the body with 8-byte
		// multiplexed headers (stdout/stderr channel byte + payload length +
		// payload), including for containers that were started with a TTY.
		// The Docker compat handler used raw bytes for TTY containers, so
		// parsing by `is_tty` here is the docker-compat shape; on libpod it
		// strips a leading `\x01` (the channel byte for stdout) from every
		// line and renders the stream unreadable. The raw path is still used
		// for the hijacked attach/exec stream in
		// `attach.rs`, which goes to `/attach_websocket`, not `/logs`.
		let mut stream = crate::libpod::parse_multiplexed(resp.into_body());
		// The two streams are locked once, for the whole attach: stdout is ours
		// exclusively here, and stderr is locked per frame by the tracing
		// subscriber, so holding it across the loop would starve the log lines
		// a reader expects to see next to the output.
		let mut out = std::io::stdout().lock();
		let mut err = std::io::stderr().lock();
		while let Some(msg) = stream.next().await {
			match msg {
				Ok(frame) => {
					// The payload is bytes, not text: what the container
					// printed is what the caller gets. A write that fails is a
					// failed attach, not a line to drop.
					write_attach_frame(&mut out, &mut err, frame).map_err(ComposeError::Io)?;
				}
				Err(e) => {
					// The stream ended with an error, which is two different
					// things: the container stopped and took its output down
					// with it (a finished read), or the transport died under a
					// container that keeps running (output lost). The
					// container's own state tells them apart, the same way
					// `logs` resolves it; a frame the daemon sent that does
					// not parse is a failed read either way.
					//
					// The error used to be dropped without even a warning,
					// so an attach that lost its connection to the engine
					// still reported success.
					let kind = e.stream_end_kind();
					let still_running = self.container_still_running(&container).await;
					if crate::backends::engine::observe::query::stream_lost_output(
						&e,
						false,
						still_running,
					) {
						tracing::warn!(
							"attach {container}: the stream ended before the output was \
							 complete [{kind}]: {e}"
						);
						return Err(ComposeError::Podman(e));
					}
					tracing::warn!(
						"attach {container}: the stream ended as the container stopped [{kind}]"
					);
					break;
				}
			}
		}
		Ok(())
	}
}

/// Query string for `attach`: a live-only stdout/stderr stream. `tail=0`
/// suppresses the historical log backlog so attach shows live output (matching
/// `docker compose attach`) instead of replaying the container's whole history.
fn attach_log_query() -> &'static str {
	"stdout=true&stderr=true&follow=true&tail=0"
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "attach_index_tests.rs"]
mod attach_index_tests;
