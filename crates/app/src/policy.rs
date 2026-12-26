//! The one place that decides whether a request may run (MCP-2).

use raptor_db::Explains;
use raptor_sql::{Literal, NoPlan, StatementKind};

use crate::{Actor, Command, ProfileId, Refusal, Request, RunPart, TabId, run::Planned};

/// What a request wants to run or to explain.
pub(crate) struct Asked<'a> {
    pub tab: TabId,
    pub profile: &'a ProfileId,
    pub schema: Option<&'a str>,
    pub text: &'a str,
    pub part: RunPart,
    pub values: &'a [(String, Literal)],
    pub purpose: Purpose,
}

/// What a statement is sent for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// What it returns.
    Run,
    /// Its plan, without running it.
    Explain,
    /// Its plan, measured while it runs.
    Measure,
}

/// What the gate needs to know about statements and where they are to run.
pub(crate) struct Circumstances {
    /// The profile does not allow writes.
    pub read_only: bool,
    pub plans: Plans,
    /// The statements with their values, or why these do not fit.
    pub planned: Result<Vec<Planned>, Refusal>,
}

/// What can be had of plans in a session.
#[derive(Clone, Copy)]
pub(crate) struct Plans {
    /// The plans that this kind of database shows.
    pub explains: Explains,
    /// See [`raptor_db::Capabilities::guards_every_plan`].
    pub guards_every: bool,
    /// The session has a transaction open.
    pub in_transaction: bool,
}

/// Every command passes here before anything else happens. `look_up` is called
/// only to run or explain statements.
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
        Command::Run { tab, profile, current_schema, text, part, values, approved } => {
            let schema = current_schema.as_deref();
            let (tab, part, purpose) = (*tab, *part, Purpose::Run);
            let asked = Asked { tab, profile, schema, text, part, values, purpose };
            let Circumstances { read_only, planned, .. } = look_up(asked);
            check_statements(text, &planned?, read_only, approved)
        }
        Command::Explain {
            tab,
            profile,
            current_schema,
            text,
            part,
            values,
            measured,
            approved,
        } => {
            let schema = current_schema.as_deref();
            let purpose = if *measured { Purpose::Measure } else { Purpose::Explain };
            let (tab, part) = (*tab, *part);
            let asked = Asked { tab, profile, schema, text, part, values, purpose };
            let Circumstances { read_only, plans, planned } = look_up(asked);
            check_plan(text, &planned?, read_only, plans, *measured, approved)
        }
        // Its statement is made only once the session is open, and passes
        // `check_statements` then (NAV-1).
        Command::FollowKey { .. } => Ok(()),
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

/// Whether the plan of a statement may be shown. If it is to be measured, the
/// statement runs, and is judged for that (EXP-5). Otherwise nothing of it may run
/// (EXP-4). Asked again like [`check_statements`].
pub(crate) fn check_plan(
    text: &str,
    planned: &[Planned],
    read_only: bool,
    plans: Plans,
    measured: bool,
    approved: &[String],
) -> Result<(), Refusal> {
    let explains = plans.explains;
    // Without a statement there is nothing to send.
    let Some(first) = planned.first() else { return Ok(()) };
    let no_plan = |why, planned: &Planned| Err(Refusal::NoPlan { why, span: planned.span });
    if explains == Explains::Nothing {
        return no_plan(NoPlan::NotSupported, first);
    }
    if let Some(second) = planned.get(1) {
        return no_plan(NoPlan::Several, second);
    }
    let found = match &first.explainable {
        Some(Ok(found)) => found,
        Some(Err(why)) => return no_plan(*why, first),
        // It was planned for something else.
        None => return no_plan(NoPlan::Unclear, first),
    };
    let facts = found.facts;
    if measured {
        if !read_only && explains == Explains::MeasuresQueries && !found.is_query {
            return no_plan(NoPlan::MeasuresQueries, first);
        }
        return check_statements(text, planned, read_only, approved);
    }
    // Some servers run functions while they plan, so a write could hide there.
    if read_only && facts.kind != StatementKind::Read {
        return Err(Refusal::ReadOnlyProfile { kind: facts.kind, span: first.span });
    }
    if !found.may_run {
        return Ok(());
    }
    // The user decides about functions, but only where the server cannot write.
    let guarded = plans.guards_every || (found.is_query && !plans.in_transaction);
    let own = first.text(text);
    match () {
        () if !(found.only_unknown && guarded) => no_plan(NoPlan::MayRun, first),
        () if approved.iter().any(|a| a == own) => Ok(()),
        () => Err(Refusal::MayRunFunctions { span: first.span, text: own.into() }),
    }
}

#[cfg(test)]
mod tests {
    use raptor_db::Limits;
    use raptor_sql::mysql::MySql;

    use super::*;
    use crate::TabId;

    /// What MySQL and PostgreSQL can do outside of a transaction.
    fn plans(explains: Explains) -> Plans {
        let guards_every = explains == Explains::MeasuresAll;
        Plans { explains, guards_every, in_transaction: false }
    }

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
            plans: plans(Explains::MeasuresQueries),
            planned: crate::run::plan(
                &MySql::default(),
                run.text,
                run.part,
                run.values,
                &|_, _| Default::default(),
                run.purpose,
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

    fn explain(text: &str, read_only: bool, measured: bool, yes: &[&str]) -> Result<(), Refusal> {
        explain_on(&MySql::default(), Explains::MeasuresQueries, text, read_only, measured, yes)
    }

    fn explain_on(
        language: &dyn raptor_sql::Language,
        explains: Explains,
        text: &str,
        read_only: bool,
        measured: bool,
        approved: &[&str],
    ) -> Result<(), Refusal> {
        let command = Command::Explain {
            tab: TabId(1),
            profile: ProfileId("p".into()),
            current_schema: None,
            text: text.into(),
            part: RunPart::All,
            values: Vec::new(),
            measured,
            approved: approved.iter().map(|text| text.to_string()).collect(),
        };
        let request = Request { actor: Actor::User, command, limits: Limits::default() };
        check(&request, |run| Circumstances {
            read_only,
            plans: plans(explains),
            planned: crate::run::plan(
                language,
                run.text,
                run.part,
                run.values,
                &|_, _| Default::default(),
                run.purpose,
            ),
        })
    }

    fn why(result: Result<(), Refusal>) -> NoPlan {
        match result {
            Err(Refusal::NoPlan { why, .. }) => why,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_read_only_profile_explains_only_reads() {
        for text in ["SELECT * FROM t", "EXPLAIN ANALYZE SELECT 1"] {
            assert_eq!(explain(text, true, false, &[]), Ok(()), "{text}");
            assert_eq!(explain(text, true, true, &[]), Ok(()), "{text}");
        }
        for text in [
            "DELETE FROM t WHERE a = 1",
            "EXPLAIN DELETE FROM t",
            "INSERT INTO t VALUES (1)",
            "SELECT 1 FOR UPDATE",
            "SELECT wipe()",
        ] {
            for measured in [false, true] {
                let result = explain(text, true, measured, &[text]);
                assert!(matches!(result, Err(Refusal::ReadOnlyProfile { .. })), "{text}");
            }
        }
        // This changes the session, which is no read.
        assert!(explain("SELECT 1 INTO @a", true, false, &[]).is_err());
    }

    #[test]
    fn a_plan_is_for_one_statement_that_does_not_run() {
        for text in ["DELETE FROM t", "EXPLAIN ANALYZE DELETE FROM t", "SELECT 1", ""] {
            assert_eq!(explain(text, false, false, &[]), Ok(()), "{text}");
        }
        for (text, expected) in [
            ("SELECT 1; DELETE FROM t", NoPlan::Several),
            ("DROP TABLE t", NoPlan::WrongKind),
            ("CALL p()", NoPlan::WrongKind),
            ("SELECT @a := 1", NoPlan::MayRun),
            ("SELECT wipe(@a := 1)", NoPlan::MayRun),
            ("UPDATE t SET a = wipe()", NoPlan::MayRun),
            ("SELECT /*!99999 a, */ 1", NoPlan::Unclear),
        ] {
            assert_eq!(why(explain(text, false, false, &[])), expected, "{text}");
        }
        let nothing =
            explain_on(&MySql::default(), Explains::Nothing, "SELECT 1", false, false, &[]);
        assert_eq!(why(nothing), NoPlan::NotSupported);
    }

    #[test]
    fn unknown_functions_need_a_yes_for_exactly_that() {
        let text = "SELECT wipe(1)";
        let asked = |text: &str| {
            Err(Refusal::MayRunFunctions {
                span: raptor_sql::Span::new(0, text.len()),
                text: text.into(),
            })
        };
        for approved in [&[][..], &["SELECT wipe(2)"], &["select wipe(1)"]] {
            assert_eq!(explain(text, false, false, approved), asked(text));
        }
        assert_eq!(explain(text, false, false, &[text]), Ok(()));
        assert!(!format!("{:?}", asked(text)).contains("wipe"));
        // A read-only profile stays as it is, whatever is approved.
        let refused = explain(text, true, false, &[text]);
        assert!(matches!(refused, Err(Refusal::ReadOnlyProfile { .. })));

        // PostgreSQL can also keep the plan of a write from writing.
        let postgres = raptor_sql::postgres::Postgres::default();
        let explain = |text, approved: &[&str]| {
            explain_on(&postgres, Explains::MeasuresAll, text, false, false, approved)
        };
        let write = "UPDATE t SET a = wipe()";
        assert_eq!(explain(write, &[]), asked(write));
        assert_eq!(explain(write, &[write]), Ok(()));
        assert_eq!(why(explain("SELECT nextval('s')", &["SELECT nextval('s')"])), NoPlan::MayRun);
    }

    #[test]
    fn nobody_is_asked_where_the_server_could_write() {
        let (text, language) = ("SELECT wipe(1)", MySql::default());
        let planned = crate::run::plan(
            &language,
            text,
            RunPart::All,
            &[],
            &|_, _| Default::default(),
            Purpose::Explain,
        );
        let planned = planned.unwrap();
        let open = Plans { in_transaction: true, ..plans(Explains::MeasuresQueries) };
        assert_eq!(
            why(check_plan(text, &planned, false, open, false, &[text.into()])),
            NoPlan::MayRun
        );
        let open = Plans { in_transaction: true, ..plans(Explains::MeasuresAll) };
        assert_eq!(check_plan(text, &planned, false, open, false, &[text.into()]), Ok(()));
    }

    #[test]
    fn a_measured_statement_is_judged_as_itself() {
        let postgres = raptor_sql::postgres::Postgres::default();
        let measure = |text: &str, approved: &[&str]| {
            explain_on(&postgres, Explains::MeasuresAll, text, false, true, approved)
        };
        for text in ["DELETE FROM t", "EXPLAIN (ANALYZE) DELETE FROM t"] {
            let refused = measure(text, &[]);
            assert!(matches!(refused, Err(Refusal::NeedsConfirmation { .. })), "{text}");
            assert_eq!(measure(text, &[text]), Ok(()));
        }
        assert_eq!(measure("DELETE FROM t WHERE a = 1", &[]), Ok(()));
        assert_eq!(measure("SELECT wipe()", &[]), Ok(()));
        assert_eq!(why(measure("DROP TABLE t", &[])), NoPlan::WrongKind);
        // MySQL has nothing to measure there.
        for text in ["DELETE FROM t", "INSERT INTO t SELECT 1"] {
            assert_eq!(why(explain(text, false, true, &[text])), NoPlan::MeasuresQueries);
        }
    }
}
