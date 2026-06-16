//! The single entry point the UI shell consumes: fetch the queue and return it
//! grouped for display. Orchestration only — the pieces it ties together are
//! each tested in their own module.

use crate::auth;
use crate::github::{self, graphql, quota::Quota};
use crate::view::{group, Inbox};
use anyhow::Result;

/// Fetches the live queue (GraphQL search-led, the Phase 0 decision) and groups it.
pub fn fetch() -> Result<Inbox> {
    let token = auth::token_from_env()?;
    let client = github::client();
    let mut quota = Quota::start("app fetch");
    let items = graphql::run(&client, &token, &mut quota)?;
    Ok(group(&items))
}
