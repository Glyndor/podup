//! Per-event watch action helpers, extracted from `mod.rs` to keep that file
//! under the source-line limit.
//!
//! The dispatch loop in `super::mod::Engine::watch` calls these through
//! `dispatch_action`; they own the per-rule I/O (sync upload, sync remove,
//! rebuild, restart, exec). Pure placement decisions stay in
//! `super::placement`; the write-back loop belongs in `super::writeback`.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;
use tracing::{debug, info, warn};

use crate::compose::types::ComposeFile;
use crate::error::{ComposeError, Result};
use crate::libpod::types::exec::{
	ExecCreateConfig, ExecCreateResponse, ExecInspect, ExecStartConfig,
};
use crate::libpod::{urlencoded, LogOutput, API_PREFIX};
use crate::ui::progress::{delegate, Stop};

use crate::engine::copy;

use super::filtering::ignore_filter::RuleFilter;
use super::filtering::uploads::Uploads;
use super::placement::{
	container_rel, join_container_path, mark_dir_ensured, mkdir_p_argv, plan_sync_placement,
	RuleShape, SyncPlacement,
};
use super::sync::has_permitted_entry;
use super::writeback::{writes_back, EffectiveMount};
use super::Engine;

/// How often a waiting action asks for the project lock again.
const LOCK_POLL: std::time::Duration = std::time::Duration::from_millis(200);
/// How long an action waits for the project lock before it says so.
const LOCK_WAIT_NOTICE: std::time::Duration = std::time::Duration::from_secs(10);

/// True when any component of `name` is not valid UTF-8. The watch sync
/// renders paths through `container_rel`, which substitutes the Unicode
/// replacement character for non-UTF-8 bytes, so two distinct host paths
/// (`<0xff>/keep.txt`, `<0xfe>/keep.txt`, `\u{FFFD}/keep.txt`) would all
/// map to the same container path and one would overwrite or delete
/// another's copy. The gate in `maybe_sync` short-circuits the whole
/// sync for such a path so the lossy mapping never runs; the per-entry
/// filter inside `sync_to_container` also drops the entry to keep an
/// upload whose sibling is unsyncable from sending a partial tar.
pub(in crate::backends::engine::host_files::watch) fn entry_is_unsyncable(name: &Path) -> bool {
	for c in name.components() {
		let std::path::Component::Normal(part) = c else {
			continue;
		};
		if part.to_str().is_none() {
			return true;
		}
	}
	false
}

impl Engine {
	// Each argument is a separate input of one sync step; a struct would only rename the list.
	#[allow(clippy::too_many_arguments)]
	pub(in crate::backends::engine::host_files::watch) async fn sync_to_container(
		&self,
		container: &str,
		root: &Path,
		changed: &Path,
		target: &str,
		ensured: &mut HashSet<(String, String)>,
		mounts: &[EffectiveMount],
		watched_root: &Path,
		filter: Option<&RuleFilter>,
	) -> Result<()> {
		let SyncPlacement {
			entry_name,
			dest_dir,
			shape,
		} = plan_sync_placement(root, changed, target);
		// Per-entry filter: any descendant of this upload whose container
		// path lands in a deeper writable bind that maps back into the
		// watched tree is dropped, otherwise the copy would re-fire the
		// watcher. The packer still walks through skipped directories so a
		// safe deeper mount below a skipped one is still copied.
		let dest_dir_owned = dest_dir.clone();
		let mounts_owned: Arc<Vec<EffectiveMount>> = Arc::new(mounts.to_vec());
		let watched_root_owned = watched_root.to_path_buf();
		let filter_owned = filter.cloned();
		let changed_owned = changed.to_path_buf();
		let entry_root = PathBuf::from(&entry_name);
		let skip: Arc<dyn Fn(&Path) -> bool + Send + Sync> = {
			let dest_dir = dest_dir_owned.clone();
			let mounts = Arc::clone(&mounts_owned);
			let watched_root = watched_root_owned.clone();
			Arc::new(move |name: &Path| {
				// The rule's own ignore and include lists, applied to every file
				// of the upload and not only to the path that raised the event:
				// a directory upload walks its whole subtree.
				if let Some(filter) = &filter_owned {
					if let Ok(rel) = name.strip_prefix(&entry_root) {
						let host = if rel.as_os_str().is_empty() {
							changed_owned.clone()
						} else {
							changed_owned.join(rel)
						};
						if filter.excludes(&host) {
							return true;
						}
					}
				}
				// Non-UTF-8 names would all map to the same lossy container
				// path (the replacement character), so an entry with one
				// would overwrite or delete another's copy. The caller
				// (`maybe_sync`) already returned an error for the changed
				// path itself, but a directory upload may still walk
				// descendants whose own components are non-UTF-8; drop those
				// here so a partial tar does not go out.
				if entry_is_unsyncable(name) {
					return true;
				}
				let entry = container_rel(name);
				let container_path = join_container_path(&SyncPlacement {
					dest_dir: dest_dir.clone(),
					entry_name: entry,
					shape,
				});
				writes_back(&mounts, &container_path, &watched_root).is_some()
			})
		};
		// When the per-entry filter rejects every archive entry, the upload
		// would be a tar with no body, the verification step would fail,
		// and the failure would stop the restart or exec of a
		// `sync+restart` / `sync+exec` action. The `mkdir` below would
		// also fire and create a directory through the bind. Probe the
		// filter with the same rules `build_sync_tar` uses: if nothing
		// survives, log at `debug!` and return success so the surrounding
		// `sync+restart` / `sync+exec` still runs its other half.
		if !has_permitted_entry(changed, Path::new(&entry_name), &*skip)? {
			debug!(
				"nothing to copy for {changed}: every entry maps back into the watched path",
				changed = changed.display()
			);
			return Ok(());
		}

		// `build_sync_tar_stream` walks the changed directory (possibly many
		// entries) and gzips it inside a `spawn_blocking` task that pipes the
		// bytes through a bounded channel to the PUT body. On an async
		// runtime, doing that on the calling task would block the executor
		// for the duration; a multi-megabyte tree turns a one-line edit into
		// a freeze that the rest of `watch`'s I/O cannot escape. Same shape
		// as the `cp` packer; only the wrapper (gzip) and the walk
		// (`sync_walk`) differ. The recorded entry list rides in
		// `PackedStream.producer` and is what `put_archive_verified` reads
		// back to confirm the upload landed.
		let packed = copy::build_sync_tar_stream_for_watch(
			changed,
			Path::new(&entry_name),
			crate::engine::copy::CpByteCounter::new().inner().clone(),
			Arc::clone(&skip),
		);

		// docker compose watch creates the sync target directory when it is
		// missing; match that so a sync to a not-yet-existing path works instead
		// of failing the archive PUT. Best-effort: if mkdir is unavailable the
		// PUT below still surfaces the real error. Run it once per (container,
		// dest) so repeated syncs to the same target skip the redundant exec.
		if mark_dir_ensured(ensured, container, &dest_dir) {
			let _ = self.watch_exec(container, mkdir_p_argv(&dest_dir)).await;
		}

		// Shared with `cp`: the same archive upload, and the same #1097 Podman-6
		// apply-then-close handling (the endpoint applies the tar then closes
		// without a response; the upload is confirmed by the entry matching what
		// was sent). `watch` used to have its own copy of this PUT, which is how
		// the two drifted apart and left sync unfixed on Podman 6.
		let uploaded_kind = crate::engine::copy::uploaded_entry_kind(changed, false);
		self.put_archive_verified(container, &dest_dir, &entry_name, packed, uploaded_kind)
			.await?;

		info!("synced {} -> {target}", changed.display());
		Ok(())
	}

	/// Mirror a host-side removal into the container.
	///
	/// Bounded: the path inside the container is computed from the rule's
	/// `path` and `target` only (no caller-supplied path), and only entries
	/// inside the target directory are issued. A removal of the target
	/// directory itself is refused; that is a different operation (the entire
	/// mapped area), not an entry delete, and would otherwise `rm -rf` the
	/// destination.
	///
	/// `placement` is the resolved container placement the dispatch loop
	/// already computed: passing it in keeps the guard upstream (which
	/// short-circuits a removal whose container path maps back into the
	/// watched tree) and the `rm` here on the same container path, so the
	/// check and the operation cannot disagree.
	///
	/// The container-side deletion is a `rm -rf` exec rather than a DELETE
	/// against the archive endpoint. libpod's archive DELETE was answered
	/// with `405 Method Not Allowed` (measured on Podman 6.2.0, 2026-11-22; the endpoint documents
	/// only GET/PUT/HEAD), and the engine contract here is "the file is
	/// gone inside the container"; both paths satisfy it. Matching docker
	/// compose's own watch handler (#17 in their tar syncer upstream), which
	/// uses `rm -rf` for the same reason.
	pub(in crate::backends::engine::host_files::watch) async fn remove_from_container(
		&self,
		container: &str,
		placement: SyncPlacement,
		removed: &Path,
	) -> Result<()> {
		let container_path = join_container_path(&placement);
		if container_path == "/" || container_path.trim() == placement.dest_dir.trim() {
			// Refuse to delete the rule's own target directory; see the
			// function-level note. A single-file rule's `dest_dir` is the
			// parent of the entry (e.g. `/app`), so this guard fires when
			// the rule target is a bare directory and the changed path is
			// the directory itself, which is what the function-level note
			// describes.
			return Err(ComposeError::Watch(format!(
				"sync: refusing to remove the rule target directory {container_path}"
			)));
		}
		// A directory rule mirrors a tree, so the removed entry can be a
		// directory: `rm -f` refuses one ("Is a directory"), the removal
		// never happened, and the directory stayed inside the container.
		// `rm -rf` removes the entry and the subtree under it, and the
		// path is bounded by the rule's `path`/`target` (the entry name is
		// relative to the rule's root and carries no `..`), so the
		// recursion cannot leave the mapped area. It also swallows the
		// missing-entry case (the entry was already gone inside the
		// container, which is fine).
		//
		// A single-file rule mirrors one file, and `rm -f` is enough
		// there: the target is a file, and a directory sitting at that
		// path is not the rule's to delete.
		let recursive = matches!(placement.shape, RuleShape::Directory);
		let argv = vec![
			"rm".to_string(),
			if recursive { "-rf" } else { "-f" }.to_string(),
			"--".to_string(),
			container_path.clone(),
		];
		self.watch_exec(container, argv)
			.await
			.map_err(|e| ComposeError::Watch(format!("sync: remove {container_path}: {e}")))?;
		info!(
			"removed {container_path} from {container} ({})",
			removed.display()
		);
		Ok(())
	}

	pub(in crate::backends::engine::host_files::watch) async fn watch_rebuild(
		&self,
		file: &ComposeFile,
		service_name: &str,
	) -> Result<()> {
		self.pull_preflight(file)?;
		let service = match file.services.get(service_name) {
			Some(s) => s,
			None => return Ok(()),
		};
		if let Some(text) = service.umask.as_deref() {
			crate::compose::types::service::umask::validate_runtime(service_name, text)?;
		}
		info!("rebuilding {service_name}");
		self.build_service(
			service_name,
			service,
			file,
			&crate::engine::BuildOptions::default(),
		)
		.await?;
		// Inline secrets/configs are materialised up front rather than in the
		// per-container path; ensure they exist before recreating the container.
		self.create_project_secrets(file).await?;
		// The rebuild recreates the containers, so it runs the same
		// initialization `up` runs: the `pre_start` steps before the
		// container exists, the `post_start` hooks inside it once it is up.
		// Every replica gets the new image, one after the other in index order so
		// the service is never down all at once, and the first failure stops the
		// walk: the replicas after it keep the code they had.
		let env = self.effective_env(service)?;
		let rebuilt = self.watched_replica_names(service_name, service).await;
		self.warn_replicas_not_rebuilt(service_name, &rebuilt).await;
		for container_name in rebuilt {
			self.recreate_service(&container_name, service_name, service, file, true, &env)
				.await?;
			self.run_post_start_hooks(&container_name, service).await?;
		}
		Ok(())
	}

	/// The entries of one rule, one per container it acts on. Each entry has
	/// its own upload record.
	pub(in crate::backends::engine::host_files::watch) async fn per_replica(
		&self,
		template: super::RuleEntry,
		service: &crate::compose::types::Service,
	) -> Vec<super::RuleEntry> {
		let declared = self.watched_replicas(&template.service_name, service);
		let running_entry = |container_name: String| super::RuleEntry {
			container_name,
			running: true,
			uploads: Arc::new(Mutex::new(Uploads::default())),
			..template.clone()
		};
		let started = match self.live_replica_ids(&template.service_name).await {
			Some(started) => started,
			// The listing failed: the rule acts on its declared names, as before.
			None => return declared.into_iter().map(running_entry).collect(),
		};
		if started.is_empty() {
			// A failed listing of the existing replicas keeps the declared names, as before.
			if self.live_service_replicas().await.is_err() {
				return declared.into_iter().map(running_entry).collect();
			}
			// No replica runs: one entry for the whole rule, not running, so it stays in
			// the session. The change is made to the replicas that run when it is acted on
			// (see `running_entries`).
			let first = declared.into_iter().next().unwrap_or_default();
			return vec![super::RuleEntry {
				container_name: first,
				running: false,
				uploads: Arc::new(Mutex::new(Uploads::default())),
				..template.clone()
			}];
		}
		let mut entries: Vec<super::RuleEntry> = started
			.iter()
			.map(|(name, id)| super::RuleEntry {
				container_name: name.clone(),
				running: true,
				uploads: Arc::new(Mutex::new(Uploads::of_container(id))),
				..template.clone()
			})
			.collect();
		// A declared replica that has no running entry may start later, and the entries
		// above do not see it. One placeholder covers it, leaving out the containers that
		// have their own entry, compared by name: a recreated one has another id.
		let missing = declared
			.iter()
			.find(|name| !started.iter().any(|(running, _)| running == *name));
		if let Some(missing) = missing {
			let covered: Vec<String> = started.iter().map(|(name, _)| name.clone()).collect();
			entries.push(super::RuleEntry {
				container_name: missing.clone(),
				running: false,
				uploads: Arc::new(Mutex::new(Uploads::with_covered(covered))),
				..template.clone()
			});
		}
		entries
	}

	/// The entries a rule of a service with no running replica acts on, as the
	/// project lists the running replicas when the change is made: one entry for
	/// each, in replica order. Each entry carries the session's upload record for
	/// its container, found by the container id, so what it uploads is remembered
	/// for the session. A replica that was replaced has a new id and starts with an
	/// empty record. Empty when none runs, and when the listing fails.
	pub(in crate::backends::engine::host_files::watch) async fn running_entries(
		&self,
		file: &ComposeFile,
		entry: &super::RuleEntry,
	) -> Vec<super::RuleEntry> {
		if file.services.get(&entry.service_name).is_none() {
			return Vec::new();
		}
		self.running_replica_entries(entry).await
	}

	/// [`Self::running_entries`] without the compose file: the entries of the
	/// replicas of the rule's service that run now, each with its session record.
	/// The overflow resync reaches the replicas this way.
	pub(in crate::backends::engine::host_files::watch) async fn running_replica_entries(
		&self,
		entry: &super::RuleEntry,
	) -> Vec<super::RuleEntry> {
		let Some(live) = self.live_replica_ids(&entry.service_name).await else {
			return Vec::new();
		};
		let Ok(mut records) = entry.uploads.lock() else {
			return Vec::new();
		};
		let uncovered: Vec<(String, String)> = live
			.into_iter()
			.filter(|(name, _)| !records.is_covered(name))
			.collect();
		uncovered
			.into_iter()
			.map(|(container_name, id)| super::RuleEntry {
				container_name,
				running: true,
				uploads: records.replica(&id),
				..entry.clone()
			})
			.collect()
	}

	/// The running replicas of `service_name` as (container name, container id),
	/// in replica order. `None` when the listing fails.
	pub(in crate::backends::engine::host_files::watch) async fn live_replica_ids(
		&self,
		service_name: &str,
	) -> Option<Vec<(String, String)>> {
		let entries = match self.project_container_entries().await {
			Ok(entries) => entries,
			Err(e) => {
				debug!("watch: listing the replicas of {service_name} failed: {e}");
				return None;
			}
		};
		let mut live: Vec<(String, String)> = entries
			.into_iter()
			.filter(|entry| {
				let one_off = entry
					.labels
					.get("podup.oneoff")
					.is_some_and(|v| v == "true");
				let service = entry.labels.get("podup.service").map(String::as_str);
				entry.state.eq_ignore_ascii_case("running")
					&& !one_off
					&& service == Some(service_name)
			})
			.filter_map(|entry| {
				let name = entry.names.first()?.trim_start_matches('/').to_string();
				Some((name, entry.id))
			})
			.collect();
		// The same replica order as `watched_replica_names`.
		live.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));
		Some(live)
	}

	/// The running containers a rule of `service` acts on as the project lists
	/// them now, in replica order. The declared names are used when the listing
	/// fails or holds no replica of the service at all, so a service scaled
	/// outside the compose file gets the action on every replica it has. When
	/// the replicas exist but are all stopped, the list is empty: a stopped
	/// replica is not recreated, and the rebuild names it in its warning.
	async fn watched_replica_names(
		&self,
		service_name: &str,
		service: &crate::compose::types::Service,
	) -> Vec<String> {
		let mut live = match self.live_running_service_replicas().await {
			Ok(mut by_service) => by_service.remove(service_name).unwrap_or_default(),
			Err(e) => {
				debug!("watch: listing the replicas of {service_name} failed: {e}");
				return self.watched_replicas(service_name, service);
			}
		};
		if live.is_empty() {
			let existing = match self.live_service_replicas().await {
				Ok(mut by_service) => by_service.remove(service_name).unwrap_or_default(),
				Err(e) => {
					debug!("watch: listing the replicas of {service_name} failed: {e}");
					return self.watched_replicas(service_name, service);
				}
			};
			if existing.is_empty() {
				return self.watched_replicas(service_name, service);
			}
			return Vec::new();
		}
		// Replica names end in their index and share the rest of the name, so
		// the shorter name is the lower index and equal lengths sort by index.
		live.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
		live
	}

	/// Names, in one line, the replicas of `service_name` that exist and are not
	/// among `rebuilt`: a stopped replica is not recreated, so it keeps the old
	/// image. A listing that fails says nothing.
	async fn warn_replicas_not_rebuilt(&self, service_name: &str, rebuilt: &[String]) {
		let mut left = match self.live_service_replicas().await {
			Ok(mut by_service) => by_service.remove(service_name).unwrap_or_default(),
			Err(e) => {
				debug!("watch: listing the replicas of {service_name} failed: {e}");
				return;
			}
		};
		left.retain(|name| !rebuilt.contains(name));
		if left.is_empty() {
			return;
		}
		// The same order as the replicas that are rebuilt.
		left.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
		warn!(
			"{service_name}: not running, so not rebuilt and left with the old image: {}",
			left.join(", ")
		);
	}

	/// The project lock for one action of a standalone watch. The guard is
	/// returned to the caller, who holds it across the action. Nothing is taken
	/// when the session holds the lock already. While another podup command holds
	/// the lock, the wait polls it and goes on until the lock is free, and says
	/// once that it is waiting; Ctrl+C ends the wait with `Interrupted`. When the
	/// lock cannot be taken at all, for example because the runtime directory is
	/// not private, the action runs without it, so the watch keeps reacting to
	/// changes, and the first such failure of the process is warned about.
	pub(in crate::backends::engine::host_files::watch) async fn action_lock(
		&self,
		per_action: bool,
	) -> Result<Option<crate::engine::ProjectLock>> {
		if !per_action {
			return Ok(None);
		}
		// A claim of its own: the session's loop is not polled during this wait.
		let mut interrupt =
			delegate(&[Stop::Interrupt]).map_err(|e| ComposeError::Watch(e.to_string()))?;
		let started = std::time::Instant::now();
		let mut told = false;
		loop {
			let project = self.project.clone();
			let taken = tokio::task::spawn_blocking(move || {
				crate::backends::engine::project::lock::try_acquire_project_lock(&project)
			})
			.await
			.map_err(|e| ComposeError::Watch(format!("project lock: {e}")))?;
			match taken {
				Ok(Some(lock)) => return Ok(Some(lock)),
				Ok(None) => {}
				Err(e) => {
					static WARNED: AtomicBool = AtomicBool::new(false);
					if !WARNED.swap(true, Ordering::Relaxed) {
						warn!("watch: running the actions without the project lock, which could not be taken: {e}");
					}
					return Ok(None);
				}
			}
			if !told && started.elapsed() >= LOCK_WAIT_NOTICE {
				told = true;
				info!(
					"watch: waiting for another podup command on project {}; Ctrl+C stops the watch",
					self.project
				);
			}
			tokio::select! {
				_ = tokio::time::sleep(LOCK_POLL) => {}
				_ = interrupt.recv() => return Err(ComposeError::Interrupted),
			}
		}
	}

	/// The containers a watch rule of `service` acts on: every replica at the
	/// scale in effect, or the single base name when that scale is zero.
	pub(in crate::backends::engine::host_files::watch) fn watched_replicas(
		&self,
		service_name: &str,
		service: &crate::compose::types::Service,
	) -> Vec<String> {
		let replicas = self.replica_names(service_name, service);
		if replicas.is_empty() {
			vec![self.first_replica_name(service_name, service)]
		} else {
			replicas
		}
	}

	/// The grace a rule's restart gives its container: `-t/--timeout` when the
	/// command has one, else what the service declares, else 10 seconds, as for
	/// every other restart.
	pub(in crate::backends::engine::host_files::watch) fn watch_grace(
		&self,
		file: &ComposeFile,
		service_name: &str,
	) -> i32 {
		// The `-t/--timeout` of the command wins over the service, as it does for
		// every other stop.
		file.services
			.get(service_name)
			.map_or(self.stop_timeout.unwrap_or(10), |service| {
				self.grace_period_secs(service)
			})
	}

	pub(in crate::backends::engine::host_files::watch) async fn watch_restart(
		&self,
		container_name: &str,
		grace: i32,
	) -> Result<()> {
		info!("restarting {container_name}");
		// Single atomic restart (no visible stopped window) instead of stop+start.
		// The container gets the grace its service declares, as `restart` does,
		// and the client waits at least that long for the answer.
		let restart_path = format!(
			"{API_PREFIX}/containers/{}/restart?timeout={}",
			urlencoded(container_name),
			crate::engine::lifecycle::stop_timeout_param(grace),
		);
		self.client
			.post_empty_ok_within(
				&restart_path,
				crate::engine::lifecycle::restart_deadline(grace)?,
			)
			.await
			.map_err(ComposeError::Podman)?;
		Ok(())
	}

	/// Run `cmd` inside `container_name` via libpod's exec endpoint, streaming its
	/// output to the current process's stdout/stderr.
	///
	/// A non-zero exit code is returned as `Err(ComposeError::Watch(...))` so a
	/// failed container-side step (e.g. `rm -f` denied) is not silently logged
	/// as done (#1897). Callers that want best-effort behaviour (the
	/// per-target `mkdir -p`) can ignore the result; others propagate it and
	/// the watch event loop logs `watch action failed` without aborting the
	/// session.
	pub(in crate::backends::engine::host_files::watch) async fn watch_exec(
		&self,
		container_name: &str,
		cmd: Vec<String>,
	) -> Result<()> {
		// Keep the joined argv before `cmd` moves into `ExecCreateConfig`, so a
		// non-zero exit can quote it in the error message.
		let cmd_display = cmd.join(" ");
		let exec_cfg = ExecCreateConfig {
			cmd: Some(cmd),
			attach_stdout: Some(true),
			attach_stderr: Some(true),
			..Default::default()
		};
		let create_path = format!(
			"{API_PREFIX}/containers/{}/exec",
			urlencoded(container_name)
		);
		let resp: ExecCreateResponse = self
			.client
			.post_json(&create_path, &exec_cfg)
			.await
			.map_err(ComposeError::Podman)?;

		let start_cfg = ExecStartConfig {
			detach: false,
			tty: false,
		};
		let start_path = format!("{API_PREFIX}/exec/{}/start", urlencoded(&resp.id));
		let start_resp = self
			.client
			.post_json_stream(&start_path, &start_cfg)
			.await
			.map_err(ComposeError::Podman)?;
		let mut stream = crate::libpod::parse_multiplexed(start_resp.into_body());

		while let Some(msg) = stream.next().await {
			// A write that fails for a reason other than a closed pipe means
			// the output cannot be delivered: the stream ends here rather
			// than looping over a sink that will not take the bytes.
			let written = match msg {
				Ok(LogOutput::StdOut { message }) => {
					crate::ui::out!("{}", String::from_utf8_lossy(&message)).is_ok()
				}
				Ok(LogOutput::StdErr { message }) => {
					crate::ui::err!("{}", String::from_utf8_lossy(&message)).is_ok()
				}
				Err(_) => break,
			};
			if !written {
				tracing::warn!("watch exec {container_name}: cannot write the output");
				break;
			}
		}

		// The stream ending does not imply the process finished cleanly; read
		// the exit code so a denied `rm -f` (or any non-zero exit) surfaces as
		// an error rather than a successful no-op (#1897). The inspect request
		// matches `Engine::exec_hook`'s shape: GET exec/json → ExecInspect.
		let inspect_path = format!("{API_PREFIX}/exec/{}/json", urlencoded(&resp.id));
		let inspect: ExecInspect = self
			.client
			.get_json(&inspect_path)
			.await
			.map_err(ComposeError::Podman)?;
		if let Some(code) = inspect.exit_code {
			if code != 0 {
				return Err(ComposeError::Watch(format!(
					"`{cmd_display}` exited with status {code}"
				)));
			}
		}
		Ok(())
	}
}

#[cfg(test)]
#[path = "actions_umask_tests.rs"]
mod actions_umask_tests;

#[cfg(all(test, unix))]
#[path = "actions_removal_tests.rs"]
mod actions_removal_tests;

#[cfg(all(test, unix))]
#[path = "actions_rebuild_tests.rs"]
mod actions_rebuild_tests;

#[cfg(all(test, unix))]
#[path = "actions_grace_tests.rs"]
mod actions_grace_tests;

#[cfg(all(test, unix))]
#[path = "replicas_tests.rs"]
mod replicas_tests;
