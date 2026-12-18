//! Shared hiring logic used by the server, the worker and the desktop app:
//! reading resumes, reading job descriptions, scoring, and duplicate merging.
//! Nothing here touches a database or the network.

pub mod dedupe;
pub mod extract;
pub mod models;
pub mod parse;
pub mod scoring;
pub mod skills;

pub use models::*;
