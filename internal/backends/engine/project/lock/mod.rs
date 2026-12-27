//! Per-project advisory lock for mutating commands.
//!
//! Lifecycle commands (`up`, `down`, `start`, `stop`, `rm`, `kill`, `pause`,
//! `unpause`, `restart`, `run`, `build`) force-delete and recreate containers.
//! Two such commands running concurrently against the same project can
//! interleave their delete/create steps and race. [`Engine::lock_project`]
//! serializes them with a `flock(2)` advisory lock on a per-user, per-project
//! lock file; the lock is released when the returned guard is dropped.

// libc FFI (flock) is needed here; each block carries a soundness comment.
#![allow(unsafe_code)]

pub(in crate::backends::engine) mod staging;
pub use staging::is_safe_project_name;
pub(crate) use staging::reject_dangerous_secret_mode;

use crate::error::{ComposeError, Result};

use crate::engine::Engine;

/// Guard holding a held project lock. Dropping it releases the lock (the OS
/// drops the `flock` when the underlying file descriptor is closed).
#[must_use = "the project lock is released as soon as this guard is dropped"]
pub struct ProjectLock {
	// Never read: the descriptor is held so the `flock` lasts until the guard is dropped.
	#[allow(dead_code)]
	file: std::fs::File,
}

impl Engine {
	/// Acquire the exclusive project lock, blocking until it is available.
	///
	/// Held for the duration of a mutating command so concurrent `podup`
	/// processes operating on the same project cannot race container
	/// create/delete. On non-unix platforms this is a best-effort no-op
	/// (the lock file is created but not `flock`ed).
	pub fn lock_project(&self) -> Result<ProjectLock> {
		acquire_project_lock(&self.project)
	}
}

/// Acquire the exclusive lock of `project`, blocking until it is available.
///
/// A free function so that a caller can run it on a blocking thread with an
/// owned copy of the project name.
pub(in crate::backends::engine) fn acquire_project_lock(project: &str) -> Result<ProjectLock> {
	let file = open_project_lock(project)?;
	acquire(&file)?;
	Ok(ProjectLock { file })
}

/// Take the exclusive lock of `project` if it is free, without waiting. `None`
/// when another process holds it, so a caller that waits polls this function.
pub(in crate::backends::engine) fn try_acquire_project_lock(
	project: &str,
) -> Result<Option<ProjectLock>> {
	let file = open_project_lock(project)?;
	if try_acquire(&file)? {
		Ok(Some(ProjectLock { file }))
	} else {
		Ok(None)
	}
}

/// The lock file of `project`, opened for locking under the staging base.
fn open_project_lock(project: &str) -> Result<std::fs::File> {
	if !staging::is_safe_project_name(project) {
		return Err(ComposeError::Unsupported(format!(
			"unsafe project name '{project}'; refusing to create a lock file"
		)));
	}
	let base = staging::staging_base()?;
	let path = base.join(format!("{project}.lock"));
	open_lock_file(&path)
}

#[cfg(unix)]
fn open_lock_file(path: &std::path::Path) -> Result<std::fs::File> {
	use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
	// O_NOFOLLOW so a link at the lock path is refused rather than followed to
	// whatever it names, and O_NONBLOCK so a FIFO with no reader fails the open
	// instead of blocking it forever before the flock is even tried. The
	// descriptor then has to be a regular file of this user.
	let file = std::fs::OpenOptions::new()
		.write(true)
		.create(true)
		.truncate(false)
		.mode(0o600)
		.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
		.open(path)
		.map_err(ComposeError::Io)?;
	let meta = file.metadata().map_err(ComposeError::Io)?;
	// SAFETY: geteuid takes no arguments and cannot fail.
	let euid = unsafe { libc::geteuid() };
	if !meta.file_type().is_file() || meta.uid() != euid {
		return Err(ComposeError::Io(std::io::Error::new(
			std::io::ErrorKind::InvalidInput,
			format!(
				"{} is not a regular file owned by this user; remove it to take the project lock",
				path.display()
			),
		)));
	}
	Ok(file)
}

#[cfg(not(unix))]
fn open_lock_file(path: &std::path::Path) -> Result<std::fs::File> {
	std::fs::OpenOptions::new()
		.write(true)
		.create(true)
		.truncate(false)
		.open(path)
		.map_err(ComposeError::Io)
}

#[cfg(unix)]
fn acquire(file: &std::fs::File) -> Result<()> {
	use std::os::unix::io::AsRawFd;
	if try_acquire(file)? {
		return Ok(());
	}
	tracing::info!("waiting for project lock held by another podup process...");
	let fd = file.as_raw_fd();
	// SAFETY: `fd` is a valid, open file descriptor owned by `file` for the
	// duration of this call; flock only takes the fd and a flag and touches no
	// caller memory.
	let rc = unsafe { libc::flock(fd, libc::LOCK_EX) };
	if rc != 0 {
		return Err(ComposeError::Io(std::io::Error::last_os_error()));
	}
	Ok(())
}

/// Take the lock of `file` if it is free, without waiting: `Ok(false)` when
/// another process holds it.
#[cfg(unix)]
fn try_acquire(file: &std::fs::File) -> Result<bool> {
	use std::os::unix::io::AsRawFd;
	let fd = file.as_raw_fd();
	// SAFETY: `fd` is a valid, open file descriptor owned by `file` for the
	// duration of this call; flock only takes the fd and a flag and touches no
	// caller memory.
	let rc = unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) };
	if rc == 0 {
		return Ok(true);
	}
	let err = std::io::Error::last_os_error();
	if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
		return Ok(false);
	}
	Err(ComposeError::Io(err))
}

#[cfg(not(unix))]
fn try_acquire(_file: &std::fs::File) -> Result<bool> {
	Ok(true)
}

#[cfg(not(unix))]
fn acquire(_file: &std::fs::File) -> Result<()> {
	Ok(())
}

#[cfg(all(test, unix))]
#[path = "lock_tests.rs"]
mod tests;
