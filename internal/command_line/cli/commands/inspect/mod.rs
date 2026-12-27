//! Arguments of the commands that read and report: `config`, `egress events`,
//! `events`, `logs` and `ps`.

mod config;
mod egress_events;
mod events;
mod logs;
mod ps;

pub(crate) use config::ConfigArgs;
pub(crate) use egress_events::EgressEventsArgs;
pub(crate) use events::EventsArgs;
pub(crate) use logs::LogsArgs;
pub(crate) use ps::{PsArgs, PsFormat};
