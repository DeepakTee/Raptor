//! How long it takes to find and filter in 100,000 rows of 12 columns, from the
//! command to its answer, and how long a reader waits meanwhile (FND-1):
//! `cargo run --release -p raptor-app --features samples --example measure_find`

use std::time::{Duration, Instant};

use raptor_app::{
    Actor, Command, EventKind, Find, Limits, LocalService, Profile, ProfileId, Request,
    ResultHandle, RunPart, Service as _, SortBy, TabId, ValueKind,
    samples::{SampleAnswer, SampleRows, SampleServer},
};

const ROWS: usize = 100_000;
const ROUNDS: usize = 20;

struct App {
    service: LocalService,
    events: raptor_app::EventStream,
}

impl App {
    /// Does a command, and says how long that took. Reads a screen of cells now
    /// and then, as a window does, and returns the slowest time for one.
    fn time(&self, command: Command, limits: Limits) -> (Duration, Duration, Vec<EventKind>) {
        let read = match &command {
            Command::SearchResult { result, .. } | Command::FilterResult { result, .. } => {
                self.service.result(*result)
            }
            _ => None,
        };
        let (mut slowest, mut heard) = (Duration::ZERO, Vec::new());
        let start = Instant::now();
        let job = self.service.submit(Request { actor: Actor::User, command, limits });
        loop {
            while let Some(event) = self.events.try_next() {
                if event.job != job {
                    continue;
                }
                match event.kind {
                    EventKind::Finished { .. } => return (start.elapsed(), slowest, heard),
                    EventKind::Failed(error) => panic!("{error}"),
                    other => heard.push(other),
                }
            }
            if let Some(result) = &read {
                let begun = Instant::now();
                let (view, search) = (result.view(), result.search());
                for (at, column) in (0..50).flat_map(|at| (0..12).map(move |c| (at, c))) {
                    let row = view.row(50_000 + at).unwrap_or(0);
                    std::hint::black_box(result.shown(row, column, 200));
                    std::hint::black_box(search.as_ref().map(|found| found.contains(row, column)));
                }
                slowest = slowest.max(begun.elapsed());
            }
            std::thread::sleep(Duration::from_micros(50));
        }
    }

    fn show(&self, name: &str, command: impl Fn(usize) -> Command, before: Option<Command>) {
        let (mut times, mut reads, mut found) = (Vec::new(), Duration::ZERO, String::new());
        for round in 0..ROUNDS {
            if let Some(before) = &before {
                self.time(before.clone(), Limits::default());
            }
            let (time, read, heard) = self.time(command(round), Limits::default());
            times.push(time.as_secs_f64() * 1000.);
            reads = reads.max(read);
            found = match heard[..] {
                [EventKind::Searched { cells, rows, .. }] => format!("{cells} in {rows} rows"),
                [EventKind::Arranged { rows, .. }] => format!("{rows} rows"),
                _ => String::new(),
            };
        }
        times.sort_by(f64::total_cmp);
        println!(
            "{name}: median {:.1} ms, worst {:.1} ms ({found}); slowest screen read meanwhile {:.2} ms",
            times[ROUNDS / 2],
            times[ROUNDS - 1],
            reads.as_secs_f64() * 1000.
        );
    }
}

fn rows(letters: usize) -> SampleRows {
    let columns: Vec<_> = (0..12).map(|ix| format!("column_{ix}")).collect();
    let kinds = [ValueKind::Integer, ValueKind::Text, ValueKind::Temporal, ValueKind::Decimal];
    let columns: Vec<_> =
        columns.iter().enumerate().map(|(ix, name)| (name.as_str(), kinds[ix % 4])).collect();
    let more = "é lorem ipsum ".repeat(letters / 14);
    let row = |row: usize| {
        let value = |column: usize| match column % 4 {
            0 => Some((row * 7919).to_string()),
            1 => (!row.is_multiple_of(5)).then(|| format!("{more}Example of row {row}")),
            2 => Some(format!("2026-12-{:02} 10:{:02}:00", row % 28 + 1, row % 60)),
            _ => Some(format!("{}.{:02}", row % 1000, row % 100)),
        };
        (0..12).map(value).collect()
    };
    SampleRows::new(&columns, (0..ROWS).map(row).collect())
}

fn main() {
    let root = tempfile::tempdir().expect("a folder");
    let server = SampleServer::default();
    let service = LocalService::new(server.setup(root.path()).expect("folders"));
    let app = App { events: service.events(), service };
    let none = Limits { rows: None, ..Limits::default() };
    let profile = Profile::new("large", "mysql", "127.0.0.1", 3306);
    let id = ProfileId(profile.id.clone());
    let secrets = vec![(raptor_app::SecretKind::DatabasePassword, "".into())];
    app.time(Command::SaveProfile { profile: Box::new(profile), secrets }, none);
    app.time(Command::Connect { profile: id.clone() }, none);
    for (name, letters) in [("short values", 0), ("texts of 500 letters, not all ASCII", 500)] {
        let answer = SampleAnswer { results: vec![rows(letters)], ..SampleAnswer::default() };
        server.with(|state| state.answers.insert("SELECT 1".into(), answer));
        let run = Command::Run {
            tab: TabId(1),
            profile: id.clone(),
            current_schema: None,
            text: "SELECT 1".into(),
            part: RunPart::All,
            values: Vec::new(),
            approved: Vec::new(),
        };
        let (_, _, heard) = app.time(run, none);
        let started = heard.iter().find_map(|event| match event {
            EventKind::ResultStarted { result, .. } => Some(*result),
            _ => None,
        });
        measure(&app, started.expect("a result"), name);
    }
}

fn measure(app: &App, result: ResultHandle, name: &str) {
    let stored = app.service.result(result).expect("a result");
    println!("{name}: {} rows, {:.1} MB", stored.len(), stored.memory() as f64 / 1e6);
    let search = |text: &'static str| {
        move |_| Command::SearchResult { result, find: Some(Find::Text(text.into())) }
    };
    let filter = |find: Option<Find>| move |_| Command::FilterResult { result, find: find.clone() };
    let text = |text: &str| Some(Find::Text(text.into()));
    let sort = |column| {
        let by = Some(SortBy { column, descending: true });
        Command::SortResult { result, by }
    };
    let clear = Command::SearchResult { result, find: None };
    let show_all = Command::FilterResult { result, find: None };
    app.show("  search, nothing found", search("zebra"), Some(clear.clone()));
    app.show("  search, one row", search("example of row 77777"), Some(clear.clone()));
    app.show("  search, most values", search("1"), Some(clear.clone()));
    app.show("  search, not ASCII", search("é"), Some(clear.clone()));
    app.show("  filter", filter(text("e of row 7")), Some(show_all.clone()));
    app.show("  filter, most rows", filter(text("1")), Some(show_all.clone()));
    let same = Find::Same { row: 5, column: 3 };
    app.show("  filter by a value", filter(Some(same)), Some(show_all.clone()));
    app.time(sort(1), Limits::default());
    app.show("  filter, sorted by text", filter(text("1")), Some(show_all.clone()));
    app.time(show_all, Limits::default());
    app.time(Command::SortResult { result, by: None }, Limits::default());
    app.time(clear, Limits::default());
    println!("  memory with a search: {:.2} MB more", {
        let before = stored.memory();
        app.time(search("1")(0), Limits::default());
        (stored.memory() - before) as f64 / 1e6
    });
}
