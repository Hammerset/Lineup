//! Phase 0 spike entry point: run both probes against the same token, print
//! each probe's grouped inbox, then a diff report comparing coverage,
//! interpretation, and quota cost.

use anyhow::Result;
use pr_inbox_core::github::quota::Quota;
use pr_inbox_core::github::{self, graphql, rest};
use pr_inbox_core::{auth, print};

fn main() -> Result<()> {
    let token = auth::token_from_env()?;
    let client = github::client();

    eprintln!("Probe A — GraphQL search-led...");
    let mut qa = Quota::start("A graphql-search");
    let a = graphql::run(&client, &token, &mut qa)?;
    let qa = qa.finish();

    eprintln!("Probe B — REST notifications-led...");
    let mut qb = Quota::start("B notifications");
    let b = rest::run(&client, &token, &mut qb)?;
    let qb = qb.finish();

    print::print_grouped("PROBE A — GraphQL search-led", &a);
    print::print_grouped("PROBE B — notifications-led", &b);

    let report = print::diff(&a, &b);
    print::print_diff(&report, &qa, &qb);
    Ok(())
}
