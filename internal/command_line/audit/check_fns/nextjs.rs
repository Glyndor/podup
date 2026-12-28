//! A Next.js server on a published port with no ingress filter of the `nextjs` pack.
//! Informational: it is reported as Low and never as a failure, because the
//! server may sit behind something the file does not show.
//! Recognized from the build context only: `next` in the `dependencies` of its
//! `package.json`, or a command of `next start` or `node server.js` with a
//! `.next` folder in the context. An image without a build is not read.

use std::fs::File;
use std::io::Read;
use std::path::Path;

use podup::compose::types::{PackChoice, Service};

use super::super::HostContext;
use super::dev_server::started;
use super::{finding, Finding};

/// The largest `package.json` read; a bigger one is not read at all.
const PACKAGE_LIMIT: u64 = 256 * 1024;

/// Whether the service selects the `nextjs` pack of the ingress filter.
fn declares_nextjs(service: &Service) -> bool {
	matches!(
		service.ingress.as_ref().and_then(|spec| spec.pack.as_ref()),
		Some(PackChoice::Named(pack)) if pack.name == "nextjs"
	)
}

/// Opens `path` without waiting on a pipe and keeps the handle only when it is
/// a regular file. A FIFO, a device or a directory, or a link to one, is refused
/// on the descriptor that was opened, so the read below cannot block on it.
fn open_regular(path: &Path) -> Option<File> {
	#[cfg(unix)]
	let file = {
		use std::os::unix::fs::OpenOptionsExt;
		std::fs::OpenOptions::new()
			.read(true)
			.custom_flags(libc::O_NONBLOCK)
			.open(path)
			.ok()?
	};
	#[cfg(not(unix))]
	let file = File::open(path).ok()?;
	file.metadata().ok()?.is_file().then_some(file)
}

/// Whether `package.json` in `dir` lists `next` as a dependency with a version
/// string. A missing, broken, oversized or non-regular file, or a `next` entry
/// that is not a non-empty string, counts as not listing it.
fn package_lists_next(dir: &Path) -> bool {
	let Some(file) = open_regular(&dir.join("package.json")) else {
		return false;
	};
	let mut text = Vec::new();
	if file.take(PACKAGE_LIMIT + 1).read_to_end(&mut text).is_err()
		|| text.len() as u64 > PACKAGE_LIMIT
	{
		return false;
	}
	serde_json::from_slice::<serde_json::Value>(&text)
		.ok()
		.and_then(|json| {
			json.get("dependencies")?
				.get("next")?
				.as_str()
				.map(str::to_owned)
		})
		.is_some_and(|version| !version.is_empty())
}

/// Whether the command starts a built Next.js server in `dir`.
fn serves_built_next(service: &Service, dir: &Path) -> bool {
	let serves = started(service).iter().any(|words| {
		let [first, second, ..] = words.as_slice() else {
			return false;
		};
		let program = first.rsplit('/').next().unwrap_or(first);
		matches!(
			(program, second.as_str()),
			("next", "start") | ("node", "server.js")
		)
	});
	serves && dir.join(".next").is_dir()
}

/// Finds a Next.js server published on the host with no `nextjs` pack filter.
pub fn check_nextjs_without_ingress_filter(name: &str, host: &HostContext<'_>) -> Vec<Finding> {
	let service = host.written;
	let Some(build) = service.build.as_ref() else {
		return Vec::new();
	};
	if service.ports.is_empty() || declares_nextjs(service) {
		return Vec::new();
	}
	let dir = host.base_dir.join(build.context());
	if !package_lists_next(&dir) && !serves_built_next(service, &dir) {
		return Vec::new();
	}
	let reason = "serves Next.js on a published port with no ingress filter of the nextjs pack: \
		a filter in front of it is one `x-podup-ingress` on this service, with `policy: ./ingress.policy`, \
		`port:` the port the app listens on, `publish: \"127.0.0.1:<host port>\"`, and \
		`pack: {name: nextjs, version: \"1.0.0\", digest: <the digest in docs/ingress-nextjs.md>}`";
	vec![finding(name, "nextjs_without_ingress_filter", reason)]
}

#[cfg(test)]
#[path = "tests/nextjs_tests.rs"]
mod tests;
