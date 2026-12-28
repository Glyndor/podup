use super::*;

fn vars(pairs: &[(&str, &str)]) -> HashMap<String, String> {
	pairs
		.iter()
		.map(|(k, v)| (k.to_string(), v.to_string()))
		.collect()
}

mod budgets;
mod dotenv;
mod dotenv_encoding;
mod dotenv_links;
mod dotenv_unreadable;
mod env_files;
mod expansion;
mod file_values;
mod modifiers;
mod process_layer;
