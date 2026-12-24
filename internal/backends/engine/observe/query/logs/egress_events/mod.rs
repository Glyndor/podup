//! `egress events`: the connections the outbound proxies refused or could not
//! make, read from the logs of the proxy containers. Where the report is
//! incomplete it says so with a record of its own.

mod record;

use std::collections::VecDeque;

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

/// Where the records go.
type Sink<'a> = dyn FnMut(&Record) -> Result<()> + Send + 'a;

/// One proxy container being read.
struct Proxy {
	/// The service the proxy serves.
	service: String,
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
				Some(Ok(_)) => {}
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

/// The `(proxy service, owner)` pairs to read, in the order of the file.
fn selected_proxies<'a>(
	file: &'a ComposeFile,
	profiles: &[String],
	services: &[String],
) -> Result<Vec<(&'a str, &'a str)>> {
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

impl Engine {
	/// Print the connections the project's egress proxies refused or could not
	/// make. Only `follow`, `since` and `until` of `opts` are used.
	///
	/// # Errors
	///
	/// A bad window, an unknown service, a project that declares no egress, a
	/// failed Podman request, a failed write, or a log that ended before it was
	/// complete.
	pub async fn egress_events(
		&self,
		file: &ComposeFile,
		profiles: &[String],
		services: &[String],
		json: bool,
		opts: LogsOptions,
	) -> Result<()> {
		let mut header = !json;
		self.read_egress(file, profiles, services, &opts, &mut |record: &Record| {
			if std::mem::take(&mut header) {
				crate::ui::print_bold_header(&Record::table_header())?;
			}
			let line = if json { record.json()? } else { record.row() };
			crate::ui::outln!("{line}")?;
			Ok(())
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
		validate_log_filters(opts)?;
		validate_events_since(opts.since.as_deref())?;
		let selected = selected_proxies(file, profiles, services)?;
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
				let container = entry
					.names
					.first()
					.map_or(entry.id.as_str(), |n| n.trim_start_matches('/'))
					.to_string();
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
				lost |= self.egress_step(step, &proxies, opts, sink).await?;
			}
		} else {
			// One proxy after another, each log as it holds its lines: `time`
			// does not sort a log, so nothing is interleaved by it.
			for mut feed in feeds {
				while let Some(step) = feed.next().await {
					lost |= self.egress_step(step, &proxies, opts, sink).await?;
				}
			}
		}
		if lost {
			return Err(ComposeError::StreamTruncated(
				"egress events: a proxy log ended before it was complete".to_string(),
			));
		}
		Ok(())
	}

	/// Hand on one step; true when output was lost.
	async fn egress_step(
		&self,
		step: Step,
		proxies: &[Proxy],
		opts: &LogsOptions,
		sink: &mut Sink<'_>,
	) -> Result<bool> {
		let (proxy, error) = match step {
			Step::Record(record) => {
				sink(&record)?;
				return Ok(false);
			}
			Step::Ended { proxy, error } => (&proxies[proxy], error),
		};
		let follow = opts.follow && proxy.running;
		let still_running = if follow {
			self.container_still_running(&proxy.container).await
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
			return Ok(false);
		};
		sink(&Record::gap(
			&self.project,
			&proxy.service,
			reason,
			None,
			None,
		))?;
		Ok(lost)
	}
}

#[cfg(all(test, unix))]
mod tests;
