//! Arguments of `egress events`: which refusals of the egress proxies are
//! read, and how each record is rendered.

use clap::Args;

use crate::cli::OutputFormat;

#[derive(Args)]
pub(crate) struct EgressEventsArgs {
	/// Output format: aligned columns under a header (table) or one JSON object per line (json).
	#[arg(long, value_enum, default_value_t = OutputFormat::Table)]
	pub(crate) format: OutputFormat,
	/// Print the records already logged, then each new one as it arrives.
	/// Cannot be combined with --tail.
	#[arg(short = 'f', long)]
	pub(crate) follow: bool,
	/// Keep the last N refusals: a non-negative integer, or `all` for every one (the default).
	/// Notices such as gaps and skipped lines are always kept and do not count toward N.
	#[arg(short = 'n', long)]
	pub(crate) tail: Option<String>,
	/// Only records from this timestamp or relative time on, by the time the engine gave each
	/// log line (e.g. 30m, 2026-01-01T00:00:00). A relative time counts back from now: `30m` is
	/// thirty minutes ago. A negative value is refused.
	// `allow_hyphen_values` so a leading `-` reaches podup's own error rather than clap's
	// unknown-flag one. A plain comment, not a doc comment, so it stays out of `--help`.
	#[arg(long, allow_hyphen_values = true)]
	pub(crate) since: Option<String>,
	/// Only records up to this timestamp or relative time, by the time the engine gave each log
	/// line (e.g. 5m, 2026-01-01T00:00:00).
	#[arg(long, allow_hyphen_values = true)]
	pub(crate) until: Option<String>,
	/// Only these services, which must declare x-podup-egress (all the active ones when none are
	/// given).
	// A plain positional (no `trailing_var_arg`), like `events`, so the options parse in any
	// position; service names are never hyphen-prefixed, so nothing is lost.
	pub(crate) services: Vec<String>,
}
