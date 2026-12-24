//! The YAML reader and writer of podup. It re-exports `yaml_serde`, so that the
//! workspace names one crate of its own for YAML.

#![forbid(unsafe_code)]

pub use yaml_serde::*;
