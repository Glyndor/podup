use super::*;

/// The measured table of `RUST_LOG` values and what they show.
const TABLE: &str = include_str!("filter_oracle.tsv");

/// The levels of the table's masks, in column order.
const LEVELS: [Level; 5] = [
	Level::ERROR,
	Level::WARN,
	Level::INFO,
	Level::DEBUG,
	Level::TRACE,
];

/// The names of `LEVELS`, for messages.
const LEVEL_NAMES: [&str; 5] = ["ERROR", "WARN", "INFO", "DEBUG", "TRACE"];

/// Decode a value cell of the measured table.
fn decode(cell: &str) -> Option<String> {
	match cell {
		"<unset>" => None,
		"<empty>" => Some(String::new()),
		_ => {
			let mut out = String::new();
			let mut chars = cell.chars();
			while let Some(ch) = chars.next() {
				if ch != '\\' {
					out.push(ch);
					continue;
				}
				match chars.next() {
					Some('t') => out.push('\t'),
					Some('n') => out.push('\n'),
					Some(other) => out.push(other),
					None => out.push('\\'),
				}
			}
			Some(out)
		}
	}
}

/// Whether an event with `target` is shown at `level`, for a probe that may
/// carry the `service` field.
fn shown(filter: &LogFilter, level: &Level, target: &str, has_service: bool) -> bool {
	let has_field = |name: &str| has_service && name == "service";
	filter.enabled(level, target, &has_field)
}

#[test]
fn the_measured_table_holds() {
	let mut lines = TABLE.lines();
	let header: Vec<&str> = lines.next().unwrap().split('\t').collect();
	let probes = &header[3..];
	assert_eq!(probes.len(), 11, "the table has 11 probes");

	let mut checked = 0;
	let mut mismatches: Vec<String> = Vec::new();
	for line in lines {
		let cols: Vec<&str> = line.split('\t').collect();
		assert_eq!(cols.len(), 14, "bad row: {line}");
		let raw_value = cols[0];
		let floor = cols[1];
		let source = cols[2];
		let value = decode(raw_value);
		let filter = LogFilter::from_env_value(value.as_deref(), floor);

		if let Some(text) = &value {
			let parses = LogFilter::parse(text).is_some();
			if parses != (source == "env") {
				mismatches.push(format!(
					"value={raw_value:?} floor={floor:?}: source {source} but parse is_some={parses}"
				));
			}
		}

		for (probe_index, probe) in probes.iter().enumerate() {
			let (target, has_service) = match probe.strip_suffix("+service") {
				Some(stripped) => (stripped, true),
				None => (*probe, false),
			};
			let mask = cols[3 + probe_index];
			if mask.chars().count() != LEVELS.len() {
				mismatches.push(format!(
					"value={raw_value:?} probe={probe}: bad mask {mask:?}"
				));
				continue;
			}
			for (level_index, level) in LEVELS.iter().enumerate() {
				let want = mask.chars().nth(level_index).is_some_and(|c| c != '-');
				let got = shown(&filter, level, target, has_service);
				if got != want {
					mismatches.push(format!(
						"value={raw_value:?} floor={floor:?} probe={probe} level={} expected={want} got={got}",
						LEVEL_NAMES[level_index]
					));
				}
			}
		}
		checked += 1;
	}

	assert!(checked >= 150, "only {checked} lines were checked");
	assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

#[test]
fn a_directive_for_one_module_raises_only_that_module() {
	let filter = LogFilter::from_env_value(
		Some("warn,podup::backends::engine::host_files::watch=info"),
		"warn",
	);
	assert!(shown(
		&filter,
		&Level::INFO,
		"podup::backends::engine::host_files::watch::rules",
		false
	));
	assert!(!shown(&filter, &Level::INFO, "podup::ui", false));
	assert!(shown(&filter, &Level::WARN, "podup::ui", false));
	assert!(shown(
		&filter,
		&Level::WARN,
		"podup::backends::engine::host_files::watch::rules",
		false
	));
}

#[test]
fn a_value_that_does_not_parse_falls_back_to_the_floor() {
	let warn_floor = LogFilter::from_env_value(Some("podup=nope"), "warn");
	assert!(shown(&warn_floor, &Level::WARN, "podup::ui", false));
	assert!(!shown(&warn_floor, &Level::INFO, "podup::ui", false));

	let info_floor = LogFilter::from_env_value(Some("podup=nope"), "info");
	assert!(shown(&info_floor, &Level::INFO, "podup::ui", false));
	assert!(!shown(&info_floor, &Level::DEBUG, "podup::ui", false));

	assert!(LogFilter::parse("warn,podup=nope").is_none());
}

#[test]
fn podup_off_shows_nothing() {
	let filter = LogFilter::from_env_value(Some("podup=off"), "warn");
	assert!(!shown(&filter, &Level::ERROR, "podup", false));
	assert!(!shown(&filter, &Level::ERROR, "podup::ui", false));
	assert!(!shown(&filter, &Level::ERROR, "other::crate", false));
}

#[test]
fn an_unset_variable_uses_the_floor() {
	let filter = LogFilter::from_env_value(None, "info");
	assert!(shown(&filter, &Level::INFO, "podup", false));
	assert!(!shown(&filter, &Level::DEBUG, "podup", false));
}

#[test]
fn a_piece_that_would_split_a_character_is_invalid() {
	assert!(LogFilter::parse(" \u{e9}=info").is_none());
}

#[test]
fn the_most_verbose_level_is_reported() {
	assert_eq!(LogFilter::parse("").unwrap().max_level(), LevelFilter::OFF);
	assert_eq!(
		LogFilter::parse("warn,podup=debug").unwrap().max_level(),
		LevelFilter::DEBUG
	);
	assert_eq!(
		LogFilter::parse("podup").unwrap().max_level(),
		LevelFilter::TRACE
	);
}

/// A later directive for the same target replaces the earlier one.
#[test]
fn a_later_directive_for_the_same_target_replaces_the_earlier() {
	assert_eq!(
		LogFilter::parse("podup=debug,podup=warn")
			.unwrap()
			.max_level(),
		LevelFilter::WARN
	);
}

/// A directive on a field counts towards the most verbose level.
#[test]
fn a_field_directive_counts_towards_the_most_verbose_level() {
	assert_eq!(
		LogFilter::parse("[{service}]=debug").unwrap().max_level(),
		LevelFilter::DEBUG
	);
}

/// A filter made only of `off` reports the off level.
#[test]
fn off_alone_reports_off() {
	assert_eq!(
		LogFilter::parse("podup=off").unwrap().max_level(),
		LevelFilter::OFF
	);
}

/// A floor that does not parse leaves the warnings shown and the info hidden.
#[test]
fn a_floor_that_does_not_parse_leaves_the_warnings() {
	let filter = LogFilter::from_env_value(None, "podup=nope");
	assert!(shown(&filter, &Level::WARN, "podup::ui", false));
	assert!(!shown(&filter, &Level::INFO, "podup::ui", false));
}

/// A target that is not ASCII matches by its prefix, at its own level only.
#[test]
fn a_target_outside_ascii_matches_by_prefix() {
	let filter = LogFilter::parse("\u{e9}=info").unwrap();
	assert!(shown(&filter, &Level::INFO, "\u{e9}::x", false));
	assert!(!shown(&filter, &Level::DEBUG, "\u{e9}::x", false));
	assert!(!shown(&filter, &Level::INFO, "podup", false));
}

/// A field directive applies only to events that carry that field.
#[test]
fn a_field_directive_applies_only_to_events_that_carry_the_field() {
	let filter = LogFilter::parse("podup=error,podup[{service}]=debug").unwrap();
	assert!(shown(&filter, &Level::DEBUG, "podup::ui", true));
	assert!(!shown(&filter, &Level::DEBUG, "podup::ui", false));
	assert!(shown(&filter, &Level::ERROR, "podup::ui", false));
}
