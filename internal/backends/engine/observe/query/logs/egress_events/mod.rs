//! `egress events`: the connections the outbound proxies refused or could not
//! make, read from the logs of the proxy containers. Where the report is
//! incomplete it says so with a record of its own.

mod record;

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;

use futures_util::stream::{BoxStream, StreamExt};

use crate::compose::egress::MARK;
use crate::compose::types::ComposeFile;
use crate::engine::events::validate_events_since;
use crate::engine::Engine;
use crate::error::{ComposeError, Result};
use crate::libpod::types::container::ContainerListEntry;
use crate::libpod::{urlencoded, LogOutput, PodmanError, API_PREFIX};

use super::super::options::LogsOptions;
use super::filters::validate_log_filters;
use super::stream::{log_query, stream_broke_mid_output, stream_lost_output};
use record::{Lines, Record};

const NO_EGRESS: &str = "no service declares x-podup-egress: this project has no egress proxy, so there is no egress telemetry";
const NOT_SELECTED: &str =
	"no selected service declares x-podup-egress: there is no egress telemetry for this selection";
const TAIL_WITH_FOLLOW: &str = "--tail cannot be used with --follow: a followed report is printed as its lines arrive, so the last events cannot be chosen before they are shown";

/// Where the records go.
type Sink<'a> = dyn FnMut(&Record) -> Result<()> + Send + 'a;

/// One proxy container being read.
struct Proxy {
	/// The service the proxy serves.
	service: String,
	/// The ID of the proxy's container, as the listing gave it.
	container: String,
	running: bool,
}

/// What a proxy's log yields next.
enum Step {
	Record(Record),
	Ended {
		proxy: usize,
		error: Option<PodmanError>,
	},
}

struct Feed {
	body: Option<BoxStream<'static, std::result::Result<LogOutput, PodmanError>>>,
	lines: Lines,
	ready: VecDeque<Step>,
	proxy: usize,
}

/// A record of a bounded read, with what it sorts by.
struct Placed {
	/// The service of the proxy the record came from.
	service: String,
	/// The index of the proxy in the list of proxies read.
	proxy: usize,
	/// The place of the record in that proxy's log, counted from its start.
	position: u64,
	record: Record,
}

/// The sort key of a record, compared field by field:
///
/// 1. the rank: 0 for a record with a time, or with a service that has a timed
///    record; 1 for an untimed record of a service with no timed record, so
///    such records come after every timed record of the report;
/// 2. the time, or for an untimed record its service's last time;
/// 3. the service name;
/// 4. the index of the proxy;
/// 5. whether the record has no time of its own, so that an untimed record
///    follows the timed records of its service at the same time;
/// 6. the position in that proxy's log.
type Key = (u8, u64, String, usize, bool, u64);

/// The records of a bounded read in order, and the last `tail` refusals of them
/// when one is asked for.
///
/// Refusals are the records of a connection the proxy refused or could not make.
/// `tail` keeps the last of them in the order below; the notices (gaps, skipped
/// lines, proxy errors) do not count toward it and are always kept. When refusals
/// were left out, one notice at the head of the report says how many.
///
/// The order is the key described on `Key`, so it is the same for the same logs
/// in every run. In short: time, then service name, then proxy index, then
/// position in the proxy's log. An untimed record takes its service's last time,
/// so it sorts after that service's last timed record, and a service with no
/// timed record sorts after every timed record of the report.
fn ordered(items: Vec<Placed>, project: &str, tail: Option<usize>) -> Vec<Record> {
	let mut last: BTreeMap<String, u64> = BTreeMap::new();
	for item in &items {
		if let Some(time) = item.record.time() {
			let latest = last.entry(item.service.clone()).or_insert(time);
			*latest = (*latest).max(time);
		}
	}
	let mut keyed: Vec<(Key, Record)> = items
		.into_iter()
		.map(|item| {
			let (rank, time, untimed) = match item.record.time() {
				Some(time) => (0, time, false),
				None => match last.get(&item.service) {
					Some(&time) => (0, time, true),
					None => (1, 0, true),
				},
			};
			let key = (rank, time, item.service, item.proxy, untimed, item.position);
			(key, item.record)
		})
		.collect();
	keyed.sort_by(|a, b| a.0.cmp(&b.0));
	let refusals = keyed
		.iter()
		.filter(|(_, record)| record.is_refusal())
		.count();
	let kept = tail.map_or(refusals, |tail| tail.min(refusals));
	let mut older = refusals - kept;
	let mut out = Vec::with_capacity(keyed.len() + 1);
	if older > 0 {
		let count = u64::try_from(older).unwrap_or(u64::MAX);
		out.push(Record::older_not_shown(project, count));
	}
	for (_, record) in keyed {
		if older > 0 && record.is_refusal() {
			older -= 1;
			continue;
		}
		out.push(record);
	}
	out
}

/// The number of refusals `--tail` keeps, `None` for all of them. `all` and a
/// non-negative integer are the only values that are accepted, as for `logs`.
fn tail_of(opts: &LogsOptions) -> Result<Option<usize>> {
	match opts.tail.as_deref() {
		None => Ok(None),
		Some(_) if opts.follow => Err(ComposeError::Unsupported(TAIL_WITH_FOLLOW.to_string())),
		Some("all") => Ok(None),
		Some(tail) => tail.parse::<usize>().map(Some).map_err(|_| {
			ComposeError::Unsupported(format!(
				"invalid --tail value {tail:?}: expected a non-negative integer or 'all'"
			))
		}),
	}
}

/// Writes one record: the table header before the first one when the output is
/// a table, then the record as one line.
fn print_record(
	mut out: &mut (dyn Write + Send),
	json: bool,
	header: &mut bool,
	record: &Record,
) -> Result<()> {
	let line = if json { record.json()? } else { record.row() };
	if std::mem::take(header) {
		crate::ui::print::settle(crate::ui::write_bold_header(
			&mut out,
			&Record::table_header(),
		))?;
	}
	crate::ui::print::settle(writeln!(out, "{line}"))?;
	Ok(())
}

/// The steps of one proxy's log, in the order the log holds them.
fn steps(feed: Feed) -> BoxStream<'static, Step> {
	futures_util::stream::unfold(feed, |mut feed| async move {
		loop {
			if let Some(step) = feed.ready.pop_front() {
				return Some((step, feed));
			}
			let next = feed.body.as_mut()?.next().await;
			match next {
				Some(Ok(LogOutput::StdOut { message })) => {
					let records = feed.lines.push(&message);
					feed.ready.extend(records.into_iter().map(Step::Record));
				}
				Some(Ok(LogOutput::StdErr { message })) => feed.lines.stderr(&message),
				end => {
					feed.body = None;
					let records = feed.lines.finish();
					feed.ready.extend(records.into_iter().map(Step::Record));
					feed.ready.push_back(Step::Ended {
						proxy: feed.proxy,
						error: end.and_then(std::result::Result::err),
					});
				}
			}
		}
	})
	.boxed()
}

/// A proxy service and its owner.
type Selected<'a> = Vec<(&'a str, &'a str)>;

/// The `(proxy service, owner)` pairs to read, in the order of the file.
fn selected_proxies<'a>(
	file: &'a ComposeFile,
	profiles: &[String],
	services: &[String],
) -> Result<Selected<'a>> {
	if let Some(unknown) = services.iter().find(|s| !file.services.contains_key(*s)) {
		return Err(ComposeError::ServiceNotFound(unknown.clone()));
	}
	if file
		.services
		.values()
		.all(|service| service.egress.is_none())
	{
		return Err(ComposeError::Invalid(NO_EGRESS.to_string()));
	}
	// Filtered on a copy: a proxy keeps its owner's profiles, so naming the
	// owner would not activate the proxy itself.
	let mut enabled = file.clone();
	crate::engine::retain_active_profiles_with_targets(&mut enabled, profiles, services);
	Ok(file
		.services
		.iter()
		.filter_map(|(name, service)| {
			let owner = service.unknown.get(MARK).and_then(|value| value.as_str())?;
			let wanted = enabled.services.contains_key(owner)
				&& (services.is_empty() || services.iter().any(|s| s == owner));
			wanted.then_some((name.as_str(), owner))
		})
		.collect())
}

fn label<'a>(entry: &'a ContainerListEntry, key: &str) -> Option<&'a str> {
	entry.labels.get(key).map(String::as_str)
}

/// The checks `read_egress` makes before it opens a connection, in the order it
/// makes them: the options, then the services and the proxies they select. Gives
/// back the `tail` count and the selected proxies.
fn checked<'a>(
	file: &'a ComposeFile,
	profiles: &[String],
	services: &[String],
	opts: &LogsOptions,
) -> Result<(Option<usize>, Selected<'a>)> {
	validate_log_filters(opts)?;
	validate_events_since(opts.since.as_deref())?;
	let tail = tail_of(opts)?;
	let selected = selected_proxies(file, profiles, services)?;
	Ok((tail, selected))
}

/// Runs the checks `egress_events` makes before it reads any log, without
/// contacting Podman, so that a refusal comes before a connection is opened.
/// `Engine::egress_events` makes the same checks, in the same order.
///
/// # Errors
///
/// The errors `egress_events` gives for a bad window, a bad `tail`, an unknown
/// service, or a project that declares no egress proxy.
pub fn check_egress_events(
	file: &ComposeFile,
	profiles: &[String],
	services: &[String],
	opts: &LogsOptions,
) -> Result<()> {
	checked(file, profiles, services, opts).map(|_| ())
}

impl Engine {
	/// Print the connections the project's egress proxies refused or could not
	/// make. Only `follow`, `since`, `until` and `tail` of `opts` are used.
	///
	/// A bounded read prints its records in the order described on `ordered`, and
	/// `tail` keeps the last of its refusals, announcing how many it left out. A
	/// followed read cannot be ordered: each record is printed as it arrives, so two
	/// runs over the same logs can print the same records in different orders, and
	/// `tail` is refused.
	///
	/// # Errors
	///
	/// A bad window, a `tail` with `follow`, an unknown service, a project that
	/// declares no egress, a failed Podman request, a failed write, or a log
	/// that ended before it was complete.
	pub async fn egress_events(
		&self,
		file: &ComposeFile,
		profiles: &[String],
		services: &[String],
		json: bool,
		opts: LogsOptions,
	) -> Result<()> {
		let mut out = std::io::stdout();
		self.egress_report(file, profiles, services, json, opts, &mut out)
			.await
	}

	/// The report `egress_events` prints, written to `out`.
	async fn egress_report(
		&self,
		file: &ComposeFile,
		profiles: &[String],
		services: &[String],
		json: bool,
		opts: LogsOptions,
		out: &mut (dyn Write + Send),
	) -> Result<()> {
		let mut header = !json;
		self.read_egress(file, profiles, services, &opts, &mut |record: &Record| {
			print_record(&mut *out, json, &mut header, record)
		})
		.await
	}

	async fn read_egress(
		&self,
		file: &ComposeFile,
		profiles: &[String],
		services: &[String],
		opts: &LogsOptions,
		sink: &mut Sink<'_>,
	) -> Result<()> {
		let (tail, selected) = checked(file, profiles, services, opts)?;
		if selected.is_empty() {
			tracing::warn!("{NOT_SELECTED}");
			return Ok(());
		}
		let containers = self.project_container_entries().await?;
		let mut proxies = Vec::new();
		let mut feeds = Vec::new();
		for (name, owner) in selected {
			let gap = |reason| Record::gap(&self.project, owner, reason, None, None);
			let mut found: Vec<&ContainerListEntry> = containers
				.iter()
				.filter(|entry| {
					label(entry, "podup.project") == Some(self.project.as_str())
						&& label(entry, "podup.service") == Some(name)
						&& label(entry, "podup.oneoff") != Some("true")
				})
				.collect();
			found.sort_by(|a, b| a.names.cmp(&b.names));
			if found.is_empty() {
				sink(&gap("proxy_missing"))?;
			}
			for entry in found {
				let running = entry.state == "running";
				// The log is asked for by the ID the listing gave, so a container
				// recreated under the same name since the listing is not read.
				let container = entry.id.clone();
				let follow = opts.follow && running;
				let query = log_query(&LogsOptions::new(
					follow,
					None,
					opts.since.clone(),
					opts.until.clone(),
					false,
				));
				let path = format!(
					"{API_PREFIX}/containers/{}/logs?{query}",
					urlencoded(&container)
				);
				let response = match self.client.get_stream(&path).await {
					Ok(response) => response,
					Err(e) if e.is_status(404) => {
						sink(&gap("proxy_missing"))?;
						continue;
					}
					Err(e) => return Err(ComposeError::Podman(e)),
				};
				if !running {
					sink(&gap("proxy_not_running"))?;
				}
				let whole = opts.since.is_none() && opts.until.is_none();
				feeds.push(steps(Feed {
					body: Some(crate::libpod::parse_multiplexed(response.into_body())),
					lines: Lines::new(
						&self.project,
						owner,
						opts.since.is_none(),
						running && whole,
						follow,
					),
					ready: VecDeque::new(),
					proxy: proxies.len(),
				}));
				proxies.push(Proxy {
					service: owner.to_string(),
					container,
					running,
				});
			}
		}

		let mut lost = false;
		if opts.follow {
			let mut all = futures_util::stream::select_all(feeds);
			while let Some(step) = all.next().await {
				let mut out = Vec::new();
				lost |= self.egress_step(step, &proxies, opts, &mut out).await;
				for record in &out {
					sink(record)?;
				}
			}
		} else {
			let mut items = Vec::new();
			for (proxy, mut feed) in feeds.into_iter().enumerate() {
				let mut position = 0_u64;
				while let Some(step) = feed.next().await {
					let mut out = Vec::new();
					lost |= self.egress_step(step, &proxies, opts, &mut out).await;
					for record in out {
						items.push(Placed {
							service: proxies[proxy].service.clone(),
							proxy,
							position,
							record,
						});
						position = position.saturating_add(1);
					}
				}
			}
			for record in ordered(items, &self.project, tail) {
				sink(&record)?;
			}
		}
		if lost {
			return Err(ComposeError::StreamTruncated(
				"egress events: a proxy log ended before it was complete".to_string(),
			));
		}
		Ok(())
	}

	/// Adds what one step leaves to `out`; true when output was lost.
	async fn egress_step(
		&self,
		step: Step,
		proxies: &[Proxy],
		opts: &LogsOptions,
		out: &mut Vec<Record>,
	) -> bool {
		let (proxy, error) = match step {
			Step::Record(record) => {
				out.push(record);
				return false;
			}
			Step::Ended { proxy, error } => (&proxies[proxy], error),
		};
		let follow = opts.follow && proxy.running;
		let still_running = if follow {
			self.proxy_still_running(&proxy.container).await
		} else {
			None
		};
		let lost = match &error {
			Some(e) => stream_lost_output(e, !follow, still_running),
			// A follow with no end stops only with its container.
			None => follow && opts.until.is_none() && stream_broke_mid_output(still_running),
		};
		let reason = if lost {
			"stream_ended"
		} else if follow && still_running == Some(false) {
			"proxy_not_running"
		} else {
			return false;
		};
		out.push(Record::gap(
			&self.project,
			&proxy.service,
			reason,
			None,
			None,
		));
		lost
	}

	/// Whether the proxy container with this ID is still running: `None` when the
	/// listing cannot be read, and `Some(false)` when the container is not listed.
	async fn proxy_still_running(&self, id: &str) -> Option<bool> {
		let entries = self.project_container_entries().await.ok()?;
		Some(
			entries
				.iter()
				.any(|entry| entry.id == id && entry.state == "running"),
		)
	}
}

#[cfg(all(test, unix))]
#[path = "mod_tests.rs"]
mod tests;

#[cfg(all(test, unix))]
#[path = "reads_tests.rs"]
mod reads_tests;

#[cfg(all(test, unix))]
#[path = "tail_tests.rs"]
mod tail_tests;

#[cfg(all(test, unix))]
#[path = "window_tests.rs"]
mod window_tests;
