//! The settings the project's env files and `COMPOSE_ENV_FILES` carry for the
//! tool itself.

use std::path::Path;

use clap::Parser;

use super::super::project_env::apply;
use crate::cli::Cli;

// The process environment is one value for the whole process, and the tests of
// a binary run on parallel threads. Both cases live in ONE test function so
// that no other test reads `COMPOSE_ENV_FILES` between the set and the clear.
#[test]
fn compose_env_files_are_anchored_at_the_working_directory_as_the_flag_is() {
	let abs = std::env::temp_dir().join("podup-project-env-anchor.env");
	std::env::set_var("COMPOSE_ENV_FILES", format!("prod.env,{}", abs.display()));
	let mut cli = Cli::try_parse_from(["podup", "version"]).expect("the line parses");
	apply(&mut cli);
	assert_eq!(cli.env_file.len(), 2, "{:?}", cli.env_file);
	assert!(
		Path::new(&cli.env_file[0]).is_absolute() && cli.env_file[0].ends_with("prod.env"),
		"{:?}",
		cli.env_file
	);
	assert_eq!(cli.env_file[1], abs.display().to_string());

	std::env::remove_var("COMPOSE_ENV_FILES");
	let mut unset = Cli::try_parse_from(["podup", "version"]).expect("the line parses");
	apply(&mut unset);
	assert!(unset.env_file.is_empty(), "{:?}", unset.env_file);
}
