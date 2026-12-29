//! Interpolation options must reach every external base without changing ordinary config.

#[path = "compose_interpolation/config.rs"]
mod config;
#[path = "compose_interpolation/external.rs"]
mod external;
#[path = "compose_interpolation/project_env.rs"]
mod project_env;
#[path = "compose_interpolation/project_name.rs"]
mod project_name;

#[path = "compose_interpolation/review_tests.rs"]
mod review_tests;

#[path = "compose_interpolation/bom_config.rs"]
mod bom_config;
