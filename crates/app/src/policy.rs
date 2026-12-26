//! The one place that decides whether a request may run (MCP-2).

use raptor_sql::Literal;

use crate::{Actor, Command, ProfileId, Refusal, Request, RunPart, run::Planned};

/// What a request wants to run.
pub(crate) struct Asked<'a> {
    pub profile: &'a ProfileId,
    pub schema: Option<&'a str>,
    pub text: &'a str,
    pub part: RunPart,
    pub values: &'a [(String, Literal)],
}

/// What the gate needs to know about statements and where they are to run.
pub(crate) struct Circumstances {
    /// The profile does not allow writes.
    pub read_only: bool,
    /// The statements with their values, or why these do not fit.
    pub planned: Result<Vec<Planned>, Refusal>,
}

/// Every command passes here before anything else happens. `look_up` is called
/// only to run statements.
pub(crate) fn check(
    request: &Request,
    look_up: impl FnOnce(Asked<'_>) -> Circumstances,
) -> Result<(), Refusal> {
    // Both act for a person at this Mac. A front end that does not gets rules
    // of its own here.
    match request.actor {
        Actor::User | Actor::Cli => {}
    }
    match &request.command {
        // They belong to the window's tabs.
        Command::File(_) if request.actor != Actor::User => Err(Refusal::NotAllowed),
        Command::Run { profile, current_schema, text, part, values, approved, .. } => {
            let schema = current_schema.as_deref();
            let asked = Asked { profile, schema, text, part: *part, values };
            let Circumstances { read_only, planned } = look_up(asked);
            check_statements(text, &planned?, read_only, approved)
        }
        // The rest reads, stops work, or changes only the app's own settings and
        // files that the user has chosen.
        _ => Ok(()),
    }
}

/// Whether all of these statements may run (RUN-1, SEC-3), judged by the text with
/// the values in it (PAR-5). Asked again once their session is open, because its
/// settings can change what they mean.
pub(crate) fn check_statements(
    text: &str,
    planned: &[Planned],
    read_only: bool,
    approved: &[String],
) -> Result<(), Refusal> {
    if let Some(Planned { span, facts, .. }) =
        planned.iter().find(|p| read_only && !p.facts.allowed_when_read_only())
    {
        return Err(Refusal::ReadOnlyProfile { kind: facts.kind, span: *span });
    }
    // An approval is for one exact text, so that it can never cover another.
    let unsafe_ones = planned
        .iter()
        .filter(|p| p.facts.affects_every_row && !approved.iter().any(|a| a == p.text(text)));
    let (spans, texts): (Vec<_>, Vec<_>) =
        unsafe_ones.map(|p| (p.span, p.text(text).to_owned())).unzip();
    if spans.is_empty() { Ok(()) } else { Err(Refusal::NeedsConfirmation { spans, texts }) }
}

#[cfg(test)]
mod tests {
    use raptor_db::Limits;
    use raptor_sql::mysql::MySql;

    use super::*;
    use crate::TabId;

    fn run(text: &str, read_only: bool, approved: &[&str]) -> Result<(), Refusal> {
        run_with(text, &[], read_only, approved)
    }

    fn run_with(
        text: &str,
        values: &[(&str, Literal)],
        read_only: bool,
        approved: &[&str],
    ) -> Result<(), Refusal> {
        let command = Command::Run {
            tab: TabId(1),
            profile: ProfileId("p".into()),
            current_schema: None,
            text: text.into(),
            part: RunPart::All,
            values: values.iter().map(|(name, v)| (name.to_string(), v.clone())).collect(),
            approved: approved.iter().map(|text| text.to_string()).collect(),
        };
        let request = Request { actor: Actor::User, command, limits: Limits::default() };
        check(&request, |run| Circumstances {
            read_only,
            planned: crate::run::plan(
                &MySql::default(),
                run.text,
                run.part,
                run.values,
                &|_, _| Default::default(),
            ),
        })
    }

    #[test]
    fn a_read_only_profile_refuses_everything_that_may_write() {
        for text in ["SELECT 1", "SHOW TABLES", "USE shop", "SET @a = 1"] {
            assert_eq!(run(text, true, &[]), Ok(()), "{text}");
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
            // Approving does not help, and neither does harmless company.
            for sql in [text.to_owned(), format!("SELECT 1; {text}")] {
                let result = run(&sql, true, &[text]);
                let Err(Refusal::ReadOnlyProfile { span, .. }) = result else {
                    panic!("{sql}: {result:?}");
                };
                assert_eq!(&sql[span.range()], text);
                assert_eq!(run(&sql, false, &[]), Ok(()), "{text}");
            }
        }
    }

    #[test]
    fn changing_every_row_needs_a_yes_for_exactly_that() {
        let text = "DELETE FROM a; SELECT 1; UPDATE b SET x = 1";
        let refused = |approved: &[&str]| match run(text, false, approved) {
            Err(Refusal::NeedsConfirmation { spans, .. }) => {
                spans.iter().map(|span| &text[span.range()]).collect()
            }
            Ok(()) => vec![],
            other => panic!("{other:?}"),
        };
        let (first, second) = ("DELETE FROM a", "UPDATE b SET x = 1");
        assert_eq!(refused(&[]), [first, second]);
        assert_eq!(refused(&[first]), [second]);
        assert_eq!(refused(&["DELETE FROM b", "delete from a", second]), [first]);
        assert_eq!(refused(&[second, first]), [""; 0]);
    }

    #[test]
    fn the_filled_text_is_what_counts() {
        let one = |value: &str| [(":a", Literal::Text(value.into()))];
        let text = "DELETE FROM t WHERE a = :a";
        assert!(matches!(run(text, true, &[]), Err(Refusal::NeedsValues { .. })));
        assert!(matches!(
            run_with(text, &one("x"), true, &[]),
            Err(Refusal::ReadOnlyProfile { span, .. }) if span.start == 0
        ));
        // A value cannot take the condition away.
        assert_eq!(run_with(text, &one("' OR 1 -- "), false, &[]), Ok(()));

        // An approval is for one value, and not for the text with the placeholder.
        let text = "SELECT 1; UPDATE t SET a = :a";
        let sent = "UPDATE t SET a = 'x'";
        let refused = Refusal::NeedsConfirmation {
            spans: vec![raptor_sql::Span::new(10, text.len())],
            texts: vec![sent.into()],
        };
        for approved in [&[][..], &["UPDATE t SET a = :a"], &["UPDATE t SET a = 'y'"]] {
            assert_eq!(run_with(text, &one("x"), false, approved), Err(refused.clone()));
        }
        assert_eq!(run_with(text, &one("x"), false, &[sent]), Ok(()));
        assert!(!format!("{refused:?}").contains("UPDATE"));
    }
}
