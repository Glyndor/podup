//! Reads one shape of the worst case with the reader, or with the library in
//! use, and prints one line: the time, the peak resident memory, and the outcome.
//!
//! Usage: `worst_case <shape> <new|old>`.

use std::fmt::Display;
use std::hint::black_box;
use std::io::Write;
use std::mem::size_of;
use std::process::ExitCode;
use std::time::Instant;

use podup_yaml::document::Node;
use podup_yaml::error::Mark;
use podup_yaml::limits::Limits;
use podup_yaml::value::Value;

/// The shapes that can be measured.
const SHAPES: [&str; 8] = [
	"maps_at_ceiling",
	"maps_over",
	"flat_1m",
	"flat_16m",
	"alias_512k",
	"tag_prefix",
	"deep_block",
	"compose_64k",
];

/// The text of a shape, or `None` for a name that is not one.
fn input(shape: &str) -> Option<String> {
	Some(match shape {
		"maps_at_ceiling" => maps(99),
		"maps_over" => maps(100),
		"flat_1m" => flat(262_143),
		"flat_16m" => flat(4_194_303),
		"alias_512k" => format!("a: &a {}\nb: [{}]\n", "x".repeat(500_000), "*a,".repeat(32)),
		"tag_prefix" => format!(
			"%TAG !p! !{}\n---\n{}",
			"x".repeat(65_536),
			"- !p!a 1\n".repeat(1_000)
		),
		"deep_block" => format!("{}a", "- ".repeat(1_000_000)),
		"compose_64k" => compose_64k(),
		_ => return None,
	})
}

/// A compose file of about 64 KiB: one anchored base, then 300 services that
/// merge it, each with a map of four, a flow list of two and a comment line.
fn compose_64k() -> String {
	let services: String = (0..300)
		.map(|index| {
			format!(
				"  s{index}:\n    <<: *base\n    image: example.org/app/s{index}:1\n    environment:\n      ALPHA: \"a{index}\"\n      BRAVO: \"b{index}\"\n      CHARLIE: \"c{index}\"\n      DELTA: \"d{index}\"\n    ports: [\"{index}:80\", \"{index}:443\"]\n    # {index} merges the base\n"
			)
		})
		.collect();
	format!("x-base: &base\n  image: busybox\n  restart: always\nservices:\n{services}")
}

/// One anchored sequence of 6,666 mappings, replayed `aliases` times.
fn maps(aliases: usize) -> String {
	format!(
		"a: &a [{}]\nb: [{}]\n",
		"{a},".repeat(6_666),
		"*a,".repeat(aliases)
	)
}

/// A flow sequence of `items` mappings.
fn flat(items: usize) -> String {
	format!("[{}]", "{a},".repeat(items))
}

/// The peak resident memory of this process so far, in kB, or `unknown` where
/// `/proc/self/status` does not report it.
fn peak_kb() -> String {
	std::fs::read_to_string("/proc/self/status")
		.ok()
		.and_then(|status| {
			status
				.lines()
				.find_map(|line| line.strip_prefix("VmHWM:"))
				.map(|rest| rest.trim().trim_end_matches("kB").trim().to_owned())
		})
		.unwrap_or_else(|| "unknown".to_owned())
}

/// `ok`, or the error the reader or the library gave.
fn describe<T, E: Display>(result: &Result<T, E>) -> String {
	match result {
		Ok(_) => "ok".to_owned(),
		Err(error) => error.to_string(),
	}
}

/// Print the usage and the shapes on stderr, and return the usage exit status.
fn usage() -> ExitCode {
	let mut err = std::io::stderr().lock();
	let _ = writeln!(err, "usage: worst_case <shape> <new|old>");
	let _ = writeln!(err, "shapes: {}", SHAPES.join(" "));
	ExitCode::from(2)
}

fn main() -> ExitCode {
	let arguments: Vec<String> = std::env::args().skip(1).collect();
	let (shape, reader) = match arguments.as_slice() {
		[shape, reader] if matches!(reader.as_str(), "new" | "old") => {
			(shape.as_str(), reader.as_str())
		}
		_ => return usage(),
	};
	let Some(text) = input(shape) else {
		return usage();
	};
	let started = Instant::now();
	let (outcome, elapsed) = if reader == "new" {
		let result = podup_yaml::de::value_from_str(&text, Limits::compose());
		let elapsed = started.elapsed();
		let outcome = describe(&result);
		black_box(&result);
		(outcome, elapsed)
	} else {
		let result = podup_yaml::from_str::<podup_yaml::Value>(&text);
		let elapsed = started.elapsed();
		let outcome = describe(&result);
		black_box(&result);
		(outcome, elapsed)
	};
	let mut out = std::io::stdout().lock();
	let _ = writeln!(
		out,
		"shape={shape} reader={reader} input_bytes={} outcome={outcome} ms={:.1} peak_kb={} value_size={} node_mark_size={}",
		text.len(),
		elapsed.as_secs_f64() * 1000.0,
		peak_kb(),
		size_of::<Value>(),
		size_of::<(Node, Mark)>(),
	);
	ExitCode::SUCCESS
}
