//! The one place that decides whether a request may run (MCP-2).

use crate::{Actor, Command, Refusal, Request};

/// Every command passes here before anything else happens.
pub(crate) fn check(request: &Request) -> Result<(), Refusal> {
    match (request.actor, &request.command) {
        // They read the catalog, or stop work, and change nothing.
        (
            Actor::User | Actor::Cli,
            Command::Complete { .. } | Command::Describe { .. } | Command::Cancel { .. },
        ) => Ok(()),
        // Each milestone opens what it builds.
        _ => Err(Refusal::NotAllowed),
    }
}
