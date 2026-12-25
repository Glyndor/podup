//! `podup-ingress <policy-file>`: the filter podup places in front of a service that asks for one. It reads its
//! policy once and serves until it is told to stop.

use std::io::Write;
use std::process::ExitCode;

use podup_ingress::policy::{Policy, Source, SourceKind, MAX_FILE_BYTES};

fn main() -> ExitCode {
	let mut arguments = std::env::args_os().skip(1);
	let (Some(path), None) = (arguments.next(), arguments.next()) else {
		return fail(2, "usage: podup-ingress <policy-file>");
	};
	let file = match std::fs::File::open(&path) {
		Ok(file) => file,
		Err(error) => return fail(2, &format!("cannot read the policy file: {error}")),
	};
	let text = match read_policy(file) {
		Ok(text) => text,
		Err(error) => return fail(2, &format!("cannot read the policy file: {error}")),
	};
	let source = Source {
		name: "policy",
		text: &text,
		kind: SourceKind::File,
	};
	let policy = match Policy::compose(&[source]) {
		Ok(policy) => policy,
		Err(error) => return fail(2, &error.to_string()),
	};
	match podup_ingress::serve::run(policy, std::io::stdout()) {
		Ok(()) => ExitCode::SUCCESS,
		Err(error) => fail(1, &format!("cannot serve: {error}")),
	}
}

/// Says why on the standard error and gives the exit code.
fn fail(code: u8, message: &str) -> ExitCode {
	let _ = writeln!(std::io::stderr(), "podup-ingress: {message}");
	ExitCode::from(code)
}

/// Reads the policy file, refusing one longer than `MAX_FILE_BYTES`.
fn read_policy(file: std::fs::File) -> Result<String, String> {
	use std::io::Read;
	let mut bytes = Vec::new();
	file.take(MAX_FILE_BYTES as u64 + 1)
		.read_to_end(&mut bytes)
		.map_err(|error| error.to_string())?;
	if bytes.len() > MAX_FILE_BYTES {
		return Err("the policy file is too large".to_string());
	}
	String::from_utf8(bytes).map_err(|_| "the policy file is not text".to_string())
}
