//! `podup-egress <rules-file>`: the proxy podup places next to a service that declares where it may connect. It
//! reads its rules once, serves until it is told to stop, and writes one log line for each connection.

use std::io::Write;
use std::process::ExitCode;

use podup_egress::rules::Rules;

fn main() -> ExitCode {
	let mut arguments = std::env::args_os().skip(1);
	let (Some(path), None) = (arguments.next(), arguments.next()) else {
		return fail(2, "usage: podup-egress <rules-file>");
	};
	let text = match std::fs::read_to_string(&path) {
		Ok(text) => text,
		Err(error) => return fail(2, &format!("cannot read the rules file: {error}")),
	};
	let rules = match Rules::parse(&text) {
		Ok(rules) => rules,
		Err(error) => return fail(2, &error.to_string()),
	};
	match podup_egress::serve::run(rules, std::io::stdout()) {
		Ok(()) => ExitCode::SUCCESS,
		Err(error) => fail(1, &format!("cannot serve: {error}")),
	}
}

/// Says why on the standard error and gives the exit code.
fn fail(code: u8, message: &str) -> ExitCode {
	let _ = writeln!(std::io::stderr(), "podup-egress: {message}");
	ExitCode::from(code)
}
