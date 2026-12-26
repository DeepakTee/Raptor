//! Times reading the large schema, without the server's own time (target: 1 s).
//!
//!     testlab/lab.sh up && testlab/lab.sh load-large mysql84
//!     cargo run --release -p raptor-db --features db-tests --example measure_introspection
#![allow(dead_code)]

#[path = "../../../testlab/lab.rs"]
mod lab;

use std::time::{Duration, Instant};

use raptor_catalog::CatalogSnapshot;
use raptor_db::{
    ConnectSpec, DbError, Engine, HostPort, IntrospectScope, IntrospectStep, Limits, ResultPart,
    Route, RunId, Session, Statement, TlsMode, TlsSettings, block_on, mysql::MySqlEngine,
};

/// The time the server has spent on this session's statements so far.
const SERVER_TIME: &str = "
    SELECT CAST(SUM(SUM_TIMER_WAIT) AS UNSIGNED)
    FROM performance_schema.events_statements_summary_by_thread_by_event_name
    WHERE THREAD_ID = (SELECT THREAD_ID FROM performance_schema.threads
                       WHERE PROCESSLIST_ID = CONNECTION_ID())";

async fn server_time(session: &mut dyn Session) -> Result<Duration, DbError> {
    let (sender, receiver) = async_channel::unbounded();
    let statement = Statement {
        run: RunId(1),
        text: SERVER_TIME.into(),
        row_limit: Default::default(),
        counted: false,
    };
    session.run(statement, Limits::default(), sender).await?;
    while let Ok(part) = receiver.try_recv() {
        if let ResultPart::Rows(rows) = part {
            let text = String::from_utf8_lossy(rows.value(0, 0).unwrap_or(b"0")).into_owned();
            return Ok(Duration::from_nanos(text.parse::<u64>().unwrap_or(0) / 1000));
        }
    }
    Ok(Duration::ZERO)
}

fn main() -> Result<(), DbError> {
    let route = Route::direct(&HostPort { host: "127.0.0.1".into(), port: lab::port("MYSQL84") });
    let spec = ConnectSpec {
        user: lab::ROOT.0.into(),
        password: Some(lab::ROOT.1.into()),
        database: None,
        default_schema: None,
        tls: TlsSettings { mode: TlsMode::Verify, ca_file: Some(lab::authority()) },
        read_only: false,
        time_zone: None,
        timeout: Duration::from_secs(10),
    };
    block_on(async {
        let mut session = MySqlEngine::default().connect(&spec, route).await?;
        for round in 1..=5 {
            let before = server_time(&mut *session).await?;
            let start = Instant::now();
            let names = session.introspect(IntrospectStep::Names, IntrospectScope::AllSchemas);
            let mut catalog = CatalogSnapshot::default().apply(names.await?);
            let first = start.elapsed();
            for number in 0..5 {
                let scope = IntrospectScope::Schema(format!("large_{number}"));
                let delta = session.introspect(IntrospectStep::Structure, scope).await?;
                catalog = catalog.apply(delta);
            }
            let total = start.elapsed();
            let server = server_time(&mut *session).await? - before;
            println!(
                "{round}: names after {first:.0?}, all after {total:.0?}, server {server:.0?}, app {:.0?}",
                total.saturating_sub(server)
            );
        }
        Ok(())
    })
}
