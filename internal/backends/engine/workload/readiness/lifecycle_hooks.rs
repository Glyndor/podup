//! Lifecycle hooks: run a hook's command inside a container via the libpod
//! `/exec` round trip and surface its exit code as a result.
//!
//! Lifted out of `engine::mod` so the engine module stays under the 500-line
//! hard cap enforced by the org's `line-limit` reusable, and so the
//! `pre_start`/`post_start`/`pre_stop` plumbing stays in one file rather
//! than a single 90-line method on `Engine`. The method is still on `Engine`
//! so call sites do not change.

use std::io::Write;

use futures_util::StreamExt;

use crate::compose::types::LifecycleHook;
use crate::engine::write_frame;
use crate::engine::Engine;
use crate::error::{ComposeError, Result};
use crate::libpod::types::exec::{ExecCreateConfig, ExecStartConfig};
use crate::libpod::{LogOutput, API_PREFIX};

impl Engine {
	/// Run the service's `post_start` hooks inside a running container.
	///
	/// The hooks write their output to the terminal, so the caller closes
	/// its progress row before calling this.
	pub(in crate::backends::engine) async fn run_post_start_hooks(
		&self,
		container_name: &str,
		service: &crate::compose::types::Service,
	) -> Result<()> {
		if service.post_start.is_empty() {
			return Ok(());
		}
		let budget = crate::engine::lifecycle::stop_deadline(self.grace_period_secs(service));
		let run = async {
			for hook in &service.post_start {
				self.run_lifecycle_hook(container_name, hook).await?;
			}
			Ok(())
		};
		match budget {
			Some(limit) => tokio::time::timeout(limit, run)
				.await
				.map_err(|_| hook_timeout(container_name, limit))?,
			None => run.await,
		}
	}

	pub(in crate::backends::engine) async fn run_lifecycle_hook(
		&self,
		container_name: &str,
		hook: &LifecycleHook,
	) -> Result<()> {
		self.run_lifecycle_hook_within(container_name, hook, None)
			.await
	}

	/// As [`Self::run_lifecycle_hook`], but the complete exec operation, including
	/// creation, output and inspection, is bounded by `budget`. The client's read
	/// timeout bounds the wait for the response head only: a stream's body is not
	/// cut by it, so the hook's own command is what ends the read. `budget` is the
	/// ceiling that stops a hook that never returns from holding the caller
	/// forever. `None` leaves the operation uncapped, which is what a `-1` grace
	/// asks for. A hook that runs past its budget is abandoned with a warning, and
	/// the error it returns is the caller's to decide: the `pre_stop` callers ignore
	/// it, and the `post_start` caller fails the service with it.
	pub(in crate::backends::engine) async fn run_lifecycle_hook_within(
		&self,
		container_name: &str,
		hook: &LifecycleHook,
		budget: Option<std::time::Duration>,
	) -> Result<()> {
		let run = self.run_lifecycle_hook_unbounded(container_name, hook);
		match budget {
			Some(limit) => tokio::time::timeout(limit, run)
				.await
				.map_err(|_| hook_timeout(container_name, limit))?,
			None => run.await,
		}
	}

	/// Test-only counter of the frames a hook's output loop has decoded, so a
	/// test can observe that output arrived without changing a production
	/// signature. `increment` adds one and the call returns the running total.
	#[cfg(all(test, unix))]
	pub(in crate::backends::engine) fn hook_test_frame_count(increment: bool) -> usize {
		std::thread_local! {
			static COUNT: std::cell::Cell<usize> =
				const { std::cell::Cell::new(0) };
		}
		COUNT.with(|count| {
			if increment {
				count.set(count.get() + 1);
			}
			count.get()
		})
	}

	/// The operation itself, with no deadline: exec creation, the output loop and
	/// the exit-code inspection. [`Self::run_lifecycle_hook_within`] bounds it.
	async fn run_lifecycle_hook_unbounded(
		&self,
		container_name: &str,
		hook: &LifecycleHook,
	) -> Result<()> {
		let cmd = hook.command.to_exec();
		let env: Vec<String> = {
			let m = hook.environment.to_map();
			m.into_iter()
				.filter_map(|(k, v)| v.map(|v| format!("{k}={v}")))
				.collect()
		};

		let exec_cfg = ExecCreateConfig {
			cmd: Some(cmd),
			user: hook.user.clone(),
			privileged: hook.privileged,
			working_dir: hook.working_dir.clone(),
			env: if env.is_empty() { None } else { Some(env) },
			attach_stdout: Some(true),
			attach_stderr: Some(true),
			..Default::default()
		};

		let path = format!(
			"{API_PREFIX}/containers/{}/exec",
			crate::libpod::urlencoded(container_name)
		);
		let resp: crate::libpod::types::exec::ExecCreateResponse = self
			.client
			.post_json(&path, &exec_cfg)
			.await
			.map_err(ComposeError::Podman)?;
		let exec_id = resp.id;

		let start_cfg = ExecStartConfig {
			detach: false,
			tty: false,
		};
		let start_path = format!(
			"{API_PREFIX}/exec/{}/start",
			crate::libpod::urlencoded(&exec_id)
		);
		let resp = self
			.client
			.post_json_stream(&start_path, &start_cfg)
			.await
			.map_err(ComposeError::Podman)?;

		let mut stream = crate::libpod::parse_multiplexed(resp.into_body());
		// Lock both stdout and stderr per frame, symmetric with the rest of
		// the engine: holding either lock across the await loop would stall any
		// concurrent log emission, including the tracing subscriber that
		// writes to stderr. The previous code held stdout's lock for the
		// whole stream, which serialised the hook behind any other writer for
		// its entire lifetime (#1369). Flush after each frame so output
		// stays prompt.
		// The loop ends only when the hook's command ends, so it is raced against
		// the budget: a hook that never returns is abandoned instead of holding
		// the caller forever.
		let drained = async {
			while let Some(msg) = stream.next().await {
				let msg = msg.map_err(ComposeError::Podman)?;
				#[cfg(all(test, unix))]
				Self::hook_test_frame_count(true);
				match msg {
					LogOutput::StdOut { message } => {
						let mut out = std::io::stdout().lock();
						if let Err(e) = write_hook_frame(&mut out, &message) {
							tracing::debug!("lifecycle hook output was not shown: {e}");
						}
					}
					LogOutput::StdErr { message } => {
						let mut err = std::io::stderr().lock();
						if let Err(e) = write_hook_frame(&mut err, &message) {
							tracing::debug!("lifecycle hook output was not shown: {e}");
						}
					}
				}
			}
			Ok::<(), ComposeError>(())
		};
		drained.await?;

		// A hook that exits non-zero must surface as an error (matching
		// `Engine::run`): otherwise a failing `post_start` readiness/init step is
		// silently treated as success and dependents start against a container
		// that never initialised. `pre_stop` callers deliberately ignore the Err.
		let inspect_path = format!(
			"{API_PREFIX}/exec/{}/json",
			crate::libpod::urlencoded(&exec_id)
		);
		let inspect: crate::libpod::types::exec::ExecInspect = self
			.client
			.get_json(&inspect_path)
			.await
			.map_err(ComposeError::Podman)?;
		if let Some(code) = inspect.exit_code {
			if code != 0 {
				return Err(ComposeError::Build(format!(
					"lifecycle hook exited with status {code}"
				)));
			}
		}

		Ok(())
	}
}

/// Write one frame of a hook's output and flush it. Hook output is best effort:
/// whether the hook succeeded depends on its exit code, not on the output being
/// shown, so a failed write is returned for the caller to log and does not fail
/// the hook.
fn write_hook_frame<W: Write>(out: &mut W, bytes: &[u8]) -> std::io::Result<()> {
	write_frame(out, bytes).and_then(|()| out.flush())
}

/// The timeout error of a hook that outlives its budget. Warns, then returns the
/// error the caller sees.
fn hook_timeout(container_name: &str, limit: std::time::Duration) -> ComposeError {
	tracing::warn!(
		"lifecycle hook in {container_name} did not finish within {:.1}s; abandoned",
		limit.as_secs_f64()
	);
	ComposeError::Build(format!(
		"lifecycle hook in {container_name} did not finish within {:.1}s",
		limit.as_secs_f64()
	))
}

#[cfg(all(test, unix))]
#[path = "lifecycle_hooks_tests.rs"]
mod tests;
