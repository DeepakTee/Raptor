//! Shows that an engine and a transport can be written without naming MySQL.

use std::{
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use async_trait::async_trait;
use raptor_catalog::{CatalogDelta, ObjectKind, ObjectName, SchemaChange, SchemaNames};
use raptor_db::*;

struct Nearby;

#[async_trait]
impl Transport for Nearby {
    async fn open(&self, target: &HostPort) -> Result<Route, DbError> {
        Ok(Route::direct(target))
    }
}

struct Numbers(Capabilities);

struct NumbersSession {
    route: Route,
    server: ServerInfo,
    cancelled: Arc<Cancelled>,
}

#[derive(Default)]
struct Cancelled(AtomicU64);

#[async_trait]
impl Canceller for Cancelled {
    async fn cancel(&self, run: RunId) -> Result<(), DbError> {
        self.0.store(run.0, Ordering::SeqCst);
        Ok(())
    }
}

#[async_trait]
impl Engine for Numbers {
    fn capabilities(&self) -> &Capabilities {
        &self.0
    }

    async fn connect(&self, _: &ConnectSpec, route: Route) -> Result<Box<dyn Session>, DbError> {
        Ok(Box::new(NumbersSession {
            route,
            server: ServerInfo::default(),
            cancelled: Arc::default(),
        }))
    }
}

#[async_trait]
impl Session for NumbersSession {
    fn server(&self) -> &ServerInfo {
        &self.server
    }

    fn canceller(&self) -> Arc<dyn Canceller> {
        self.cancelled.clone()
    }

    /// Returns the numbers from 1 to the one in the text.
    async fn run(
        &mut self,
        statement: Statement,
        limits: Limits,
        out: ResultSink,
    ) -> Result<RunSummary, DbError> {
        assert!(!self.route.is_tunnel());
        let failed = |text: &str| DbError::new(Stage::Statement, text);
        if self.cancelled.0.load(Ordering::SeqCst) == statement.run.0 {
            return Err(failed("Stopped.").with_kind(ErrorKind::Cancelled));
        }
        let count: u64 = statement.text.parse().map_err(|_| failed("Not a number."))?;
        let shown = count.min(limits.rows.unwrap_or(u64::MAX));
        let mut batch = RowBatch::new(1);
        for n in 1..=shown {
            batch.push([Some(n.to_string().as_bytes())]);
        }
        let columns = vec![ColumnMeta { name: "n".into(), ..ColumnMeta::default() }];
        for part in [ResultPart::Columns(columns), ResultPart::Rows(batch)] {
            out.send(part).await.map_err(|_| failed("Nobody is reading."))?;
        }
        let stopped = if shown < count { StopReason::RowLimit } else { StopReason::Complete };
        Ok(RunSummary { stopped, ..RunSummary::default() })
    }

    async fn introspect(
        &mut self,
        _: IntrospectStep,
        _: IntrospectScope,
    ) -> Result<CatalogDelta, DbError> {
        let numbers = ObjectName::new(ObjectKind::Table, "numbers");
        let schema = SchemaNames { name: "main".into(), objects: vec![numbers] };
        Ok(CatalogDelta { settings: None, changes: vec![SchemaChange::Names(vec![schema])] })
    }

    async fn ping(&mut self) -> Result<(), DbError> {
        Ok(())
    }

    async fn close(self: Box<Self>) {}
}

#[test]
fn a_different_engine_connects_runs_cancels_and_introspects() {
    pollster::block_on(async {
        let engine: Box<dyn Engine> = Box::new(Numbers(Capabilities {
            display_name: "Numbers".into(),
            default_port: 1,
            databases: false,
            schemas: false,
            foreign_keys: false,
            routines: false,
            triggers: false,
            transactions: false,
            explain: Explains::Nothing,
            guards_every_plan: false,
        }));
        let target =
            HostPort { host: "localhost".into(), port: engine.capabilities().default_port };
        let spec = ConnectSpec {
            user: "me".into(),
            password: None,
            database: None,
            default_schema: None,
            tls: TlsSettings::default(),
            read_only: false,
            time_zone: None,
            timeout: Duration::from_secs(1),
        };
        let route = Nearby.open(&target).await.unwrap();
        let mut session = engine.connect(&spec, route).await.unwrap();

        let (out, results) = async_channel::bounded(4);
        let limits = Limits { rows: Some(3), ..Limits::default() };
        let run = |id, text: &str| Statement {
            run: RunId(id),
            text: text.into(),
            row_limit: Default::default(),
            counted: false,
        };
        let summary = session.run(run(1, "10"), limits, out.clone()).await.unwrap();
        assert_eq!(summary.stopped, StopReason::RowLimit);
        assert!(matches!(results.recv().await, Ok(ResultPart::Columns(c)) if c.len() == 1));
        assert!(matches!(results.recv().await, Ok(ResultPart::Rows(r)) if r.len() == 3));

        session.canceller().cancel(RunId(2)).await.unwrap();
        let error = session.run(run(2, "10"), limits, out.clone()).await.unwrap_err();
        assert_eq!(error.kind, ErrorKind::Cancelled);
        assert!(session.run(run(3, "1"), limits, out).await.is_ok(), "the next run is unaffected");

        let delta = session.introspect(IntrospectStep::Names, IntrospectScope::AllSchemas).await;
        assert_eq!(delta.unwrap().changes.len(), 1);
    });
}
