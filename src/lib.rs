//! Phase 0 spike core. Structured to lift into the future `core` crate:
//! auth + GitHub client + normalization must run without the desktop UI.

pub mod auth;
pub mod github;
pub mod model;
pub mod print;
