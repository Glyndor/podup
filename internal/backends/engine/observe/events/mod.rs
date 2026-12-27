//! `events` streams Podman events scoped to the project (`docker compose
//! events`). Filters the libpod event stream by the `podup.project` label;
//! when a list of services is supplied the feed is narrowed client-side
//! (libpod ANDs its label filters, so this is the only way to OR them).

use futures_util::StreamExt;
use serde_json::Value;

use crate::compose::types::ComposeFile;
use crate::error::{ComposeError, Result};
use crate::libpod::{urlencoded, API_PREFIX};

use crate::engine::Engine;

/// Options for [`Engine::stream_events_with_options`], mirroring `docker
/// compose events`: `--since`, `--until`, `--filter`, and the `SERVICE...`
/// positional.
///
/// `#[non_exhaustive]` since 4.0.0, so a new flag can be added in a minor
/// release without breaking every external caller that built the struct with
/// a literal. Construct it via [`EventsOptions::new`] or the `with_*` builders
/// below; a struct literal is refused outside this crate, which is what buys
/// the room to grow.
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct EventsOptions {
	/// Only events at or after this timestamp/relative time (`--since`).
	pub since: Option<String>,
	/// Only events up to this timestamp/relative time (`--until`).
	pub until: Option<String>,
	/// Extra `KEY=VALUE` event filters (`--filter`, e.g. `event=start`).
	pub filters: Vec<String>,
	/// Restrict the stream to these services' containers. Empty means "every
	/// container in the project", matching `docker compose events` without
	/// a positional. Filtering runs client-side on the parsed event (see
	/// [`Engine::stream_events_with_options`]) because libpod ANDs its
	/// `label=` filters, so two services would match nothing.
	pub services: Vec<String>,
}

impl EventsOptions {
	/// Every `docker compose events` flag, in CLI order. A constructor rather
	/// than a struct literal because the type is `#[non_exhaustive]`, so the
	/// next flag to land is not a breaking change for anyone building one.
	/// `services` defaults to "every service": the positional landed after
	/// this signature was published, and a caller that has not opted into it
	/// keeps watching the whole project.
	pub fn new(since: Option<String>, until: Option<String>, filters: Vec<String>) -> Self {
		Self {
			since,
			until,
			filters,
			services: Vec::new(),
		}
	}

	/// Only events at or after this timestamp/relative time (`--since`).
	/// Builder-style.
	#[must_use]
	pub fn with_since(mut self, since: Option<String>) -> Self {
		self.since = since;
		self
	}

	/// Only events up to this timestamp/relative time (`--until`).
	/// Builder-style.
	#[must_use]
	pub fn with_until(mut self, until: Option<String>) -> Self {
		self.until = until;
		self
	}

	/// Extra `KEY=VALUE` event filters (`--filter`, e.g. `event=start`).
	/// Builder-style.
	#[must_use]
	pub fn with_filters(mut self, filters: Vec<String>) -> Self {
		self.filters = filters;
		self
	}

	/// Restrict the stream to these services' containers. Builder-style.
	/// Empty clears the filter (the whole project feed).
	#[must_use]
	pub fn with_services(mut self, services: Vec<String>) -> Self {
		self.services = services;
		self
	}
}

impl Engine {
	/// Stream events for this project's containers, with `docker compose
	/// events`-style `--since`, `--until`, and `--filter` options. With `json`,
	/// each event is printed as a compact JSON line; otherwise as
	/// `TYPE ACTION NAME`.
	///
	/// # Errors
	///
	/// A transport failure always returns the underlying error, whatever was
	/// asked for. Beyond that, whether a *clean* ending is an error depends on
	/// what the caller asked for:
	///
	/// - **`since` and `until` both set, both already elapsed**: the window
	///   closes on its own, so a clean ending is what was asked for. Returns
	///   `Ok(())`.
	/// - **anything else**: the feed is unbounded and libpod never ends it, so
	///   any ending means the stream was lost. Returns
	///   [`ComposeError::StreamTruncated`](crate::ComposeError::StreamTruncated).
	///
	/// Also returns `Err` if a `--filter` is malformed or the stream cannot be
	/// opened.
	///
	/// A window needs **both** ends to close, and both must already have
	/// elapsed. Measured against Podman 6.2.0 (2026-11-22): `since` and `until` together
	/// close the feed, whether absolute or relative (a past relative window is
	/// `--since 2h --until -1h`, or `since=30s&until=-1s` on the wire); either one
	/// alone leaves it open, as does any `until` in the future. A relative time
	/// counts back from now, so `--until 5m` is five minutes ago: alone it
	/// follows indefinitely, and `--until -5m` alone does too.
	pub async fn stream_events_with_options(&self, json: bool, opts: &EventsOptions) -> Result<()> {
		validate_events_since(opts.since.as_deref())?;
		let filters = build_event_filters(&self.project, &opts.filters)?;
		let mut path = format!(
			"{API_PREFIX}/events?stream=true&filters={}",
			urlencoded(&filters.to_string()),
		);
		if let Some(since) = &opts.since {
			let since = crate::engine::query::absolute_since(since);
			path.push_str(&format!("&since={}", urlencoded(&since)));
		}
		if let Some(until) = &opts.until {
			let until = crate::engine::query::absolute_bound(until);
			path.push_str(&format!("&until={}", urlencoded(&until)));
		}
		let resp = self
			.client
			.get_stream(&path)
			.await
			.map_err(ComposeError::Podman)?;
		let mut stream = crate::libpod::parse_json_lines::<Value, _>(resp.into_body());
		// Whether a clean end was expected is decided by what was asked for, not
		// by the shape of the end.
		//
		// The other streaming commands re-check the container they followed
		// (#1169, #1204, #1242). An events feed is project-scoped and follows no
		// single container, so there is nothing to re-check. What the client
		// asked for answers it instead, at no API cost.
		//
		// Keying on the request rather than on `Err` versus a clean `None`
		// matters: a closed window ends the feed *cleanly*, so an unbounded feed
		// reaching `None` is the same anomaly as one reaching `Err`, and the
		// previous code exited 0 for both.
		//
		// A window needs BOTH ends to close. Measured against 6.2.0 with curl,
		// no podup involved, `stream=true`:
		//
		//   since + until, both past, absolute   closes
		//   since + until, relative past window  closes (since=30s, until=-1s)
		//   until alone, past                    stays open
		//   since alone, past                    stays open
		//
		// So `--until` on its own does not bound anything, whatever the user
		// meant by it, and treating it as intent-to-bound would call an unbounded
		// feed bounded. A future `until` never closes either, with or without
		// `since`.
		let bounded = opts.since.is_some() && opts.until.is_some();
		if opts.until.is_some() && opts.since.is_none() {
			tracing::warn!(
				"events: --until without --since does not bound the feed; libpod keeps it open. \
				 Pass both to bound a window."
			);
		}
		// No header on the machine path: `--format json` is what a parser reads.
		if !json {
			crate::ui::print_bold_header(&events_header())?;
		}
		let mut broke: Option<crate::libpod::PodmanError> = None;
		while let Some(event) = stream.next().await {
			match event {
				Ok(value) => {
					if event_in_services(&value, &opts.services) {
						crate::ui::outln!("{}", format_event(&value, json))?;
					}
				}
				Err(e) => {
					tracing::warn!("events: stream ended early [{}]: {e}", e.stream_end_kind());
					broke = Some(e);
					break;
				}
			}
		}
		// A transport failure is never expected, whatever was asked for. Intent
		// says whether an *ending* was expected; it cannot make a severed socket
		// expected. Reading it as "bounded means always fine" inverted the whole
		// point of #1104 on the scriptable path: `--until` with `--format json`
		// is what a script uses, and it would have truncated its window and
		// reported success, while the interactive unbounded form got the strict
		// check.
		if let Some(e) = broke {
			return Err(ComposeError::Podman(e));
		}
		if bounded {
			return Ok(());
		}
		// An unbounded feed that ended cleanly still lost its connection: libpod
		// does not end one, so reaching here at all is the anomaly.
		Err(ComposeError::StreamTruncated(
			"events stream ended on its own: an unbounded feed only ends when the client stops it"
				.to_string(),
		))
	}

	/// Like [`Engine::stream_events_with_options`], but rejects an unknown
	/// `SERVICE` name with `service 'X' not found` before any request goes
	/// out. The CLI's `events [SERVICE...]` calls this entry point; library
	/// callers that already validated their own names can keep using
	/// [`Engine::stream_events_with_options`].
	///
	/// # Errors
	///
	/// In addition to the errors documented on
	/// [`Engine::stream_events_with_options`], returns
	/// [`ComposeError::ServiceNotFound`](crate::ComposeError::ServiceNotFound)
	/// when a name in `opts.services` is not a service of `file`. The check
	/// runs before the libpod request so a typo cannot open a feed that
	/// streams forever with no output (#2014).
	pub async fn stream_service_events(
		&self,
		file: &ComposeFile,
		json: bool,
		opts: &EventsOptions,
	) -> Result<()> {
		for svc in &opts.services {
			if !file.services.contains_key(svc) {
				return Err(ComposeError::ServiceNotFound(svc.clone()));
			}
		}
		self.stream_events_with_options(json, opts).await
	}
}

/// Reject a `--since` written as a negative relative duration. The
/// matcher is lifted out to [`since_validation`] so this file
/// stays under the source-line budget; the contract is unchanged
/// (#1896).
#[path = "since_validation.rs"]
mod since_validation;

pub(in crate::backends::engine) use since_validation::validate_events_since;

/// Per-event service filter (`docker compose events SERVICE...`). Lives
/// in its own module for the same reason [`since_validation`] does:
/// keeping this file under the 500-line source budget. The filter is a
/// pure function so it is unit-tested without a fake socket (#2014).
#[path = "service_filter.rs"]
mod service_filter;

pub(in crate::backends::engine) use service_filter::event_in_services;

/// Build the libpod events `filters` object: always scope to this project's
/// `podup.project` label, then merge each user `KEY=VALUE` predicate (appending
/// to that key's value array). Pure so the merge is unit-tested.
///
/// A predicate with no `=` is an error rather than a skip. Dropping it scoped
/// the stream to the whole project instead: `events --filter garbage` printed
/// everything, which a caller reads as "these all matched". docker compose
/// errors on a malformed filter too.
fn build_event_filters(project: &str, user_filters: &[String]) -> Result<Value> {
	use serde_json::{Map, Value};
	let mut map: Map<String, Value> = Map::new();
	map.insert(
		"label".to_string(),
		Value::Array(vec![Value::String(format!("podup.project={project}"))]),
	);
	for f in user_filters {
		let Some((key, value)) = f.split_once('=') else {
			return Err(ComposeError::Unsupported(format!(
				"malformed events filter {f:?}: expected KEY=VALUE (e.g. event=start)"
			)));
		};
		match map
			.entry(key.to_string())
			.or_insert_with(|| Value::Array(Vec::new()))
		{
			Value::Array(arr) => arr.push(Value::String(value.to_string())),
			other => *other = Value::Array(vec![Value::String(value.to_string())]),
		}
	}
	Ok(Value::Object(map))
}

/// Rewrite a libpod-native event into the docker-compat shape podup has
/// always exposed: `status` becomes `Action`, and the two verbs the
/// docker-compat handler rewrote (`Type == "image" && Action ==
/// "remove" -> `delete`; `Action == "died" -> `die`) carry over. The
/// `died` rewrite also copies `Actor.Attributes.containerExitCode`
/// into `Actor.Attributes.exitCode` alongside; `containerExitCode`
/// stays in place so a caller reading either key still finds its
/// value (#1914).
///
/// The compat handler in `pkg/api/handlers/compat/events.go`
/// (read at Podman v5.7.0, not re-read for 6.2.0) does exactly this and nothing more; this mirrors
/// it line for line. A wider rewrite (e.g. promoting `remove -> delete`
/// for every `Type`, or copying `exitCode` on every event that
/// carries `containerExitCode`) would diverge from the docker-compat
/// JSON a script already parses, and would add fields that no
/// docker-compat event ever published (#1914).
///
/// Pure so the rewrite is unit-tested without a live socket.
fn rename_event(value: &Value) -> Value {
	let mut out = value.clone();
	if let Some(obj) = out.as_object_mut() {
		// The verb lives in `status` on libpod and in `Action` on docker-
		// compat. Read whichever is there so the compat handler's two rules
		// (which check `Action`) apply to libpod-shaped input too.
		let action = obj
			.get("Action")
			.or_else(|| obj.get("status"))
			.and_then(Value::as_str)
			.map(str::to_owned);
		let typ = obj.get("Type").and_then(Value::as_str).unwrap_or("");
		if let Some(action) = action {
			if typ == "image" && action == "remove" {
				// Compat rule 1: image removal is `delete`, on both keys.
				obj.insert("Action".to_string(), Value::String("delete".to_string()));
				obj.insert("status".to_string(), Value::String("delete".to_string()));
			} else if action == "died" {
				// Compat rule 2: a container death is `die`, on both keys,
				// and the libpod `containerExitCode` is copied into the
				// docker-compat `exitCode` alongside.
				obj.insert("Action".to_string(), Value::String("die".to_string()));
				obj.insert("status".to_string(), Value::String("die".to_string()));
				if let Some(actor) = obj.get_mut("Actor").and_then(Value::as_object_mut) {
					if let Some(attrs) = actor.get_mut("Attributes").and_then(Value::as_object_mut)
					{
						if let Some(code) = attrs.get("containerExitCode").cloned() {
							attrs.entry("exitCode".to_string()).or_insert(code);
						}
					}
				}
			} else {
				// No compat rule applies. The verb still lands under `Action`
				// so a `--format json` consumer that parses `Action` finds
				// it; the libpod `status` key stays too, so a script keyed
				// on either shape still reads its value.
				obj.insert("Action".to_string(), Value::String(action));
			}
		}
	}
	out
}

/// Render one event. `json` emits the raw object as a compact line; otherwise a
/// `TYPE ACTION NAME` summary, tolerant of both the docker-compat shape
/// (`Type`/`Action`/`Actor.Attributes.name`) and the libpod-native one
/// (`status`/`id`).
fn format_event(value: &Value, json: bool) -> String {
	if json {
		// The `--format json` consumer is parsing this line by line, so a
		// serialisation failure cannot propagate up as an `Err` without
		// truncating the NDJSON stream. Surface the cause at `debug` (the
		// operator who runs with `RUST_LOG=debug` sees why one row is
		// missing), drop the row, and let the stream continue (#1366).
		//
		// The same docker-compat shape is honoured on the JSON path: verbs
		// are rewritten in a clone of the object so the wire bytes still
		// carry `Action=die` and `Action=delete` (and the libpod-style
		// `status=...` is preserved alongside, for callers that keyed on
		// it). Exit-code renaming is applied below in [`rename_event`].
		return match crate::engine::to_query_json("events row", &rename_event(value)) {
			Ok(s) => crate::ui::escape_json(&s).into_owned(),
			Err(e) => {
				tracing::debug!("events: dropping unserialisable row: {e}");
				String::new()
			}
		};
	}
	let typ = value.get("Type").and_then(Value::as_str).unwrap_or("");
	let action_raw = value
		.get("Action")
		.or_else(|| value.get("status"))
		.and_then(Value::as_str)
		.unwrap_or("");
	// Mirror the docker-compat events handler: `Type == "image" &&
	// Action == "remove" -> delete` (a container removal stays
	// `remove`); `Action == "died" -> die`; anything else passes
	// through. The exit-code copy lives in [`rename_event`] and is
	// irrelevant on the table path (the table does not render
	// `Actor.Attributes`) (#1914).
	let action = if typ == "container" && action_raw == "died" && killed_for_memory(value) {
		"die (oom)"
	} else if typ == "image" && action_raw == "remove" {
		"delete"
	} else {
		match action_raw {
			"died" => "die",
			other => other,
		}
	};
	let name = value
		.pointer("/Actor/Attributes/name")
		.or_else(|| value.get("id"))
		.and_then(Value::as_str)
		.unwrap_or("");
	// libpod sends `time` (seconds) alongside `timeNano`; seconds is the one the
	// column needs. An event without it renders the field blank rather than
	// inventing "now", which would be a timestamp that looks real and is not.
	let time = value.get("time").and_then(Value::as_i64);
	format_event_line(
		time,
		typ,
		action,
		name,
		crate::ui::stdout_colored() && !json,
	)
}

/// Libpod sends `oomKilled` as the string `"true"`; accept a boolean too.
fn killed_for_memory(value: &Value) -> bool {
	matches!(
		value.pointer("/Actor/Attributes/oomKilled"),
		Some(Value::String(flag)) if flag == "true"
	) || value.pointer("/Actor/Attributes/oomKilled") == Some(&Value::Bool(true))
}
/// Render an event's timestamp in the reader's own time zone, with the offset
/// that applied at that instant.
///
/// The calendar arithmetic used to live here as its own civil-from-days walk.
/// It moved to `crate::timestamp`, which already held the inverse for parsing:
/// the two halves are one thing, and a round-trip test between them only means
/// something while neither can be edited without the other in view.
pub(crate) fn format_event_time(unix_secs: i64) -> String {
	crate::timestamp::format_local(unix_secs)
}

/// Display width of the `TIME` column.
///
/// `YYYY-MM-DD HH:MM:SS -05:00` is twenty-six. It was nineteen while the column
/// rendered UTC and said nothing about it; adding the offset without widening
/// truncated every row to `...19:00:0…`, which the tests caught. The two belong
/// in one edit: a width that describes a format it no longer holds is the same
/// class of bug as the `stats` header that had drifted off its own columns.
const TIME_WIDTH: usize = 26;

/// Display width of the `TYPE` column. `container` is the longest type libpod
/// emits (`network`, `volume`, `image`, `secret`, `pod` are all shorter).
const TYPE_WIDTH: usize = 9;

/// Display width of the `ACTION` column. `health_status` is the longest verb
/// seen on the feed.
const ACTION_WIDTH: usize = 14;

/// The header `events` prints once, before the first event.
///
/// Fixed widths, not content-sized like every other table here: rows arrive over
/// time, so there is nothing to measure up front. `events` was the only stream
/// with no header and no padding at all: three fields joined by single spaces,
/// so `NAME` sat in a different column on every line and nothing named what the
/// fields were.
fn events_header() -> String {
	format!(
		"{:<TIME_WIDTH$} {:<TYPE_WIDTH$} {:<ACTION_WIDTH$} {}",
		"TIME", "TYPE", "ACTION", "NAME"
	)
}

/// Join an event's three fields, tinting the two that carry meaning.
///
/// A `--follow` stream is a wall of near-identical lines; `ACTION` is what
/// distinguishes a `start` from a `die`, and `NAME` is which container it
/// happened to. The type (`container`, `network`) repeats on almost every line
/// and is dimmed so it stops competing.
fn format_event_line(
	time: Option<i64>,
	typ: &str,
	action: &str,
	name: &str,
	colour: bool,
) -> String {
	use crate::ui::{fit_cell, identity_style, paint, Style};
	// `fit_cell` pads *and* escapes. The escaping is not incidental here: an
	// event's actor name comes from outside podup, this line painted it raw, and
	// every other table in the binary has run cells through `sanitize_cell` since
	// the colour work landed. A `\x1b[` in a container name repainted the
	// reader's terminal and desynchronised podup's own resets for every line
	// after it.
	// Dimmed like the type: on a `--follow` wall of lines the seconds are what
	// the eye needs, and the repeated date should not compete with the action.
	let time_cell = fit_cell(&time.map(format_event_time).unwrap_or_default(), TIME_WIDTH);
	let typ_cell = fit_cell(typ, TYPE_WIDTH);
	let action_cell = fit_cell(action, ACTION_WIDTH);
	let name_cell = fit_cell(name, 0);
	let time_out = paint(Style::new().dimmed(), &time_cell, colour);
	let typ_out = paint(Style::new().dimmed(), &typ_cell, colour);
	let action_out = match crate::ui::action_or_status_style(action) {
		Some(style) => paint(style, &action_cell, colour),
		None => action_cell,
	};
	let name_out = paint(
		identity_style(&name_cell),
		&name_cell,
		colour && !name_cell.is_empty(),
	);
	format!("{time_out} {typ_out} {action_out} {name_out}")
		.trim_end()
		.to_string()
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "compat_rewrite_tests.rs"]
mod compat_rewrite_tests;

#[cfg(test)]
#[path = "event_colour_tests.rs"]
mod event_colour_tests;

#[cfg(test)]
#[path = "event_json_tests.rs"]
mod event_json_tests;

/// Whether an events feed that ended did so because it was asked to.
///
/// The four other streaming commands re-check the container they followed. An
/// events feed follows none, so the discriminator is intent, which the client
/// knows without an API call.
#[cfg(test)]
#[cfg(unix)]
#[path = "stream_end_tests.rs"]
mod stream_end_tests;
