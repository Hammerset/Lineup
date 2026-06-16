//! PR Inbox core: auth + GitHub client + normalization + view model.
//! Runs without the desktop UI so it can later run server-side for a team tier.

pub mod auth;
pub mod github;
pub mod inbox;
pub mod model;
pub mod print;
pub mod view;
