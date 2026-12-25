//! The one place that decides whether a request may run (MCP-2).

use raptor_sql::StatementFacts;

use crate::{Actor, Command, ProfileId, Refusal, Request};

/// What the gate needs to know about a statement and where it is to run.
pub(crate) struct Circumstances {
    /// The profile does not allow writes.
    pub read_only: bool,
    /// What the statement can do.
    pub facts: StatementFacts,
}

/// Every command passes here before anything else happens. `look_up` is called
/// only for a statement.
pub(crate) fn check(
    request: &Request,
    look_up: impl FnOnce(&ProfileId, &str) -> Circumstances,
) -> Result<(), Refusal> {
    // Both act for a person at this Mac. A front end that does not gets rules
    // of its own here.
    match request.actor {
        Actor::User | Actor::Cli => {}
    }
    match &request.command {
        // They belong to the window's tabs.
        Command::File(_) if request.actor != Actor::User => Err(Refusal::NotAllowed),
        Command::RunStatement { profile, text, confirmed, .. } => {
            let Circumstances { read_only, facts } = look_up(profile, text);
            if read_only && !facts.allowed_when_read_only() {
                return Err(Refusal::ReadOnlyProfile(facts.kind));
            }
            if facts.affects_every_row && !confirmed {
                return Err(Refusal::NeedsConfirmation);
            }
            Ok(())
        }
        // Each milestone opens what it builds.
        Command::FetchRows { .. } | Command::CloseResult { .. } => Err(Refusal::NotAllowed),
        // The rest reads, stops work or changes only the app's own settings.
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use raptor_db::Limits;
    use raptor_sql::{Language, mysql::MySql};

    use super::*;
    use crate::TabId;

    fn run(text: &str, read_only: bool, confirmed: bool) -> Result<(), Refusal> {
        let command = Command::RunStatement {
            tab: TabId(1),
            profile: ProfileId("p".into()),
            text: text.into(),
            confirmed,
        };
        let request = Request { actor: Actor::User, command, limits: Limits::default() };
        check(&request, |_, text| Circumstances {
            read_only,
            facts: MySql::default().inspect(text),
        })
    }

    #[test]
    fn a_read_only_profile_refuses_everything_that_may_write() {
        for text in ["SELECT 1", "SHOW TABLES", "USE shop", "SET @a = 1"] {
            assert_eq!(run(text, true, false), Ok(()), "{text}");
        }
        for text in [
            "UPDATE t SET a = 1 WHERE id = 1",
            "DROP TABLE t",
            "CALL p()",
            "SET GLOBAL max_connections = 1",
            "KILL 5",
            "SET SESSION TRANSACTION READ WRITE",
            "START TRANSACTION READ WRITE",
            "nonsense",
        ] {
            // Confirming does not help.
            let result = run(text, true, true);
            assert!(matches!(result, Err(Refusal::ReadOnlyProfile(_))), "{text}");
            assert_eq!(run(text, false, false), Ok(()), "{text}");
        }
    }

    #[test]
    fn changing_every_row_needs_a_yes() {
        for text in ["DELETE FROM t", "UPDATE t SET a = 1"] {
            assert_eq!(run(text, false, false), Err(Refusal::NeedsConfirmation));
            assert_eq!(run(text, false, true), Ok(()));
        }
    }
}
