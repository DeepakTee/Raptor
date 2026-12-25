//! Measures the whole app in a window on the screen: launch with 10 tabs, idle
//! memory with the large schema, typing in 2,000 lines, and scrolling 100,000
//! rows. The window must stay visible, so do not touch the Mac for a minute:
//! `cargo run --release -p raptor-ui --features profiler --example measure_window`
//! With `-- frames` it only types and scrolls.

use std::{
    cell::Cell,
    path::{Path, PathBuf},
    process::Command as Program,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, AsyncApp, Entity, Focusable as _, Keystroke,
    PlatformInput, ScrollDelta, ScrollEvent, Window, point,
    profiler::{self, FrameEvent, FrameTimingCollector},
    px,
};
use raptor_app::{
    Actor, Command, EventKind, FileCommand, FileEvent, KeepText, Limits, LocalService, Profile,
    ProfileId, Request, Secret, SecretKind, Service as _, SessionState, TabState, ValueKind,
    catalog::test_support::{large, snapshot},
    samples::{SampleAnswer, SampleRows, SampleServer},
};
use raptor_ui::{
    actions::{FocusResults, Run},
    backend::Backend,
    status::Link,
    workspace::Workspace,
};

const QUERY: &str = "SELECT * FROM orders";
const ROWS: usize = 100_000;
const LAUNCHES: usize = 10;

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let [mode, root, started] = &arguments[..] {
        let started = Duration::from_micros(started.parse().expect("a time"));
        return app(mode.clone(), root.into(), UNIX_EPOCH + started);
    }
    let root = tempfile::tempdir().expect("a folder");
    prepare(root.path());
    let own = std::env::current_exe().expect("this program");
    let run = |mode: &str| {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).expect("a clock").as_micros();
        let output = Program::new(&own).arg(mode).arg(root.path()).arg(now.to_string()).output();
        let output = output.expect("a round");
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8_lossy(&output.stdout).into_owned()
    };
    let launches = (0..LAUNCHES).map(|_| {
        let time = run("launch").trim().parse().expect("a time");
        std::thread::sleep(Duration::from_millis(300));
        Duration::from_micros(time)
    });
    if arguments == ["frames"] {
        return print!("{}", run("work"));
    }
    // The memory needs no frames, so it comes first.
    print!("{}", run("memory"));
    show("Launch, 10 tabs, process start to second frame", launches.collect());
    print!("{}", run("work"));
}

fn show(name: &str, mut times: Vec<Duration>) {
    times.sort_unstable();
    let at = |part: usize| times[(times.len() - 1) * part / 100].as_secs_f64() * 1000.;
    println!(
        "{name}: median {:.2} ms, 95% {:.2} ms, 99% {:.2} ms, worst {:.2} ms ({})",
        at(50),
        at(95),
        at(99),
        at(100),
        times.len()
    );
}

/// Leaves a session with 10 tabs, as an earlier start would.
fn prepare(root: &Path) {
    let service = LocalService::new(SampleServer::default().setup(root).expect("folders"));
    let ask = |command: FileCommand| {
        let events = service.events();
        let command = Command::File(command);
        service.submit(Request { actor: Actor::User, command, limits: Limits::default() });
        let mut answer = None;
        while let Some(event) = events.next_blocking() {
            match event.kind {
                EventKind::File(event) => answer = Some(event),
                EventKind::Finished { .. } => break,
                EventKind::Failed(error) => panic!("{error}"),
                _ => {}
            }
        }
        answer
    };
    let mut session = SessionState { active: 9, ..SessionState::default() };
    for tab in 0..10 {
        let Some(FileEvent::Opened(file)) = ask(FileCommand::NewScratch) else { panic!("no file") };
        let text = "SELECT id, name FROM customers WHERE id = 1;\n".repeat(200 * (tab + 1));
        let keep =
            KeepText { path: file.path.clone(), text, format: file.format, based_on: file.stamp };
        ask(FileCommand::Keep(keep));
        session.tabs.push(TabState { file: file.path, cursor: 100, ..TabState::default() });
    }
    ask(FileCommand::SaveSession(Box::new(session)));
}

fn rows() -> SampleAnswer {
    let columns: Vec<_> = (0..12).map(|ix| format!("column_{ix}")).collect();
    let kinds = [ValueKind::Integer, ValueKind::Text, ValueKind::Temporal, ValueKind::Decimal];
    let columns: Vec<_> =
        columns.iter().enumerate().map(|(ix, name)| (name.as_str(), kinds[ix % 4])).collect();
    let row = |row: usize| {
        let value = |column: usize| match column % 4 {
            0 => Some((row * 7919).to_string()),
            1 => (!row.is_multiple_of(5)).then(|| format!("Example of row {row}")),
            2 => Some(format!("2026-12-{:02} 10:{:02}:00", row % 28 + 1, row % 60)),
            _ => Some(format!("{}.{:02}", row % 1000, row % 100)),
        };
        (0..12).map(value).collect()
    };
    let rows = SampleRows::new(&columns, (0..ROWS).map(row).collect());
    SampleAnswer { results: vec![rows], ..SampleAnswer::default() }
}

fn app(mode: String, root: PathBuf, started: SystemTime) {
    let server = SampleServer::default();
    let service = Arc::new(LocalService::new(server.setup(&root).expect("folders")));
    gpui_kit::application().with_assets(raptor_ui::Assets).run(move |cx| {
        gpui_kit::init(cx);
        raptor_ui::init(service, cx);
        let opened = move |view: Entity<Workspace>, cx: &mut App| {
            cx.activate(true);
            let window = cx.windows()[0];
            if mode != "memory" {
                let seen = Rc::new(Cell::new(false));
                let mark = seen.clone();
                let _ = cx.update_window(window, |_, window, _| {
                    window.on_next_frame(move |_, _| mark.set(true));
                });
                cx.spawn(async move |cx| {
                    pause(cx, 5000).await;
                    if !seen.get() {
                        eprintln!("The window is hidden, so macOS draws no frames.");
                        std::process::exit(1);
                    }
                })
                .detach();
            }
            if mode == "launch" {
                // The callback comes before a frame, so the first one is over by the second.
                let _ = cx.update_window(window, |_, window, _| {
                    window.on_next_frame(move |window, _| {
                        window.on_next_frame(move |_, cx| {
                            println!("{}", started.elapsed().expect("a clock").as_micros());
                            cx.quit();
                        });
                    });
                });
                return;
            }
            cx.spawn(async move |cx| {
                work(view, server, window, mode == "memory", cx).await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        };
        raptor_ui::open_window(opened, cx);
    });
}

async fn pause(cx: &AsyncApp, ms: u64) {
    cx.background_executor().timer(Duration::from_millis(ms)).await;
}

fn memory() -> String {
    let id = std::process::id().to_string();
    let output = Program::new("/usr/bin/footprint").arg(id).output().expect("macOS has it");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    let line = text.lines().find(|line| line.contains("Footprint:")).unwrap_or("unknown");
    line.split("Footprint:").last().unwrap_or(line).trim().to_owned()
}

async fn work(
    view: Entity<Workspace>,
    server: SampleServer,
    window: AnyWindowHandle,
    only_memory: bool,
    cx: &mut AsyncApp,
) {
    let schemas = large();
    let table = {
        let catalog = snapshot(schemas.clone());
        let schema = catalog.schemas().next().expect("a schema");
        schema.objects().next().expect("a table").name().to_string()
    };
    server.with(|state| state.schemas = schemas);
    let mut profile = Profile::new("large", "mysql", "127.0.0.1", 3306);
    profile.default_schema = Some("app_0".into());
    let id = ProfileId(profile.id.clone());
    let secrets = vec![(SecretKind::DatabasePassword, Secret::from(""))];
    let command = Command::SaveProfile { profile: Box::new(profile), secrets };
    cx.update(|cx| Backend::send(cx, command, |_, _| {}));
    pause(cx, 500).await;
    cx.update(|cx| view.update(cx, |view, cx| view.choose(id, cx)));
    while view.read_with(cx, |view, _| view.status().link != Link::On) {
        pause(cx, 50).await;
    }
    // The server's own copy would not be in the app's memory.
    server.with(|state| state.schemas = Default::default());
    pause(cx, 5000).await;
    if only_memory {
        return println!("Idle memory with 5,000 tables and 10 tabs: {}", memory());
    }

    let editor = view.read_with(cx, |view, cx| view.editor(cx)).expect("an editor");
    let statement = format!(
        "SELECT a.id, count(*), 'text' -- note\nFROM {table} a\nWHERE a.id = 1\nLIMIT 10;\n"
    );
    let middle = statement.len() * 250;
    let _ = cx.update_window(window, |_, window, cx| {
        editor.update(cx, |editor, cx| {
            editor.replace_all(statement.repeat(500), window, cx);
            editor.select(middle..middle, cx);
        });
        editor.read(cx).focus_handle(cx).focus(window, cx);
    });
    pause(cx, 1000).await;
    let _ = cx.update_window(window, |_, window, cx| {
        let every = window.refresh_interval(cx).unwrap_or_default();
        println!("Has the focus: {}, display refresh {every:.2?}", window.is_window_active());
    });
    profiler::set_trace_enabled(true);
    let mut frames = FrameTimingCollector::new();
    let mut handler = Vec::new();
    for letter in
        format!("select * from {table} b where b.id = 1 and b.id = 2 and ").repeat(6).chars()
    {
        let key = Keystroke {
            key: if letter == ' ' { "space".into() } else { letter.to_string() },
            key_char: Some(letter.to_string()),
            ..Keystroke::default()
        };
        let start = Instant::now();
        let _ = cx.update_window(window, |_, window, cx| window.dispatch_keystroke(key, cx));
        handler.push((start, start.elapsed()));
        pause(cx, 43).await;
    }
    let events = frames.collect_unseen();
    // Each key with the first frame after it. A frame that is due to the
    // suggestions comes later.
    let drawn = frames_of(&events);
    let together = handler.iter().filter_map(|(start, taken)| {
        let frame = drawn.iter().find(|frame| frame.start >= *start)?;
        Some(*taken + (frame.submitted - frame.start))
    });
    show("Typing, key to frame submitted, without the wait for the display", together.collect());
    show("  of which the key", handler.iter().map(|(_, taken)| *taken).collect());

    server.with(|state| state.answers.insert(QUERY.into(), rows()));
    let _ = cx.update_window(window, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.results().update(cx, |results, cx| results.set_limit(None, cx));
        });
        editor.update(cx, |editor, cx| editor.replace_all(QUERY.into(), window, cx));
        window.dispatch_action(Box::new(Run), cx);
    });
    while view.read_with(cx, |view, cx| {
        let grid = view.results().read(cx).grid().cloned();
        grid.is_none_or(|grid| grid.read(cx).rows(cx) < ROWS)
    }) {
        pause(cx, 50).await;
    }
    let _ = cx.update_window(window, |_, window, cx| {
        window.dispatch_action(Box::new(FocusResults), cx);
    });
    pause(cx, 1000).await;
    for step in [300., 300., 2400., 2400.] {
        let _ = frames.collect_unseen();
        let scrolling = Rc::new(Cell::new(true));
        let on = scrolling.clone();
        let _ = cx.update_window(window, |_, window, cx| scroll(window, cx, 1200, step, on));
        while scrolling.get() {
            pause(cx, 5).await;
        }
        let drawn = frames_of(&frames.collect_unseen());
        let gaps: Vec<_> =
            drawn.windows(2).map(|pair| pair[1].submitted - pair[0].submitted).collect();
        let ours = drawn.iter().map(|frame| frame.end - frame.start).collect();
        let theirs = drawn.iter().map(|frame| frame.submitted - frame.end).collect();
        let size = cx.update_window(window, |_, window, _| window.viewport_size());
        println!("Scroll {step} px a frame, window {:?}", size.expect("a window"));
        show("  drawing, by the app", ours);
        show("  submitting, with the wait for the graphics system", theirs);
        let slow = gaps.iter().filter(|gap| **gap > Duration::from_micros(17_500)).count();
        show("  between frames", gaps);
        println!("  frames later than 60 per second allow: {slow}");
        pause(cx, 500).await;
    }
}

fn scroll(window: &mut Window, cx: &mut App, left: usize, step: f32, on: Rc<Cell<bool>>) {
    on.set(left > 0);
    if left == 0 {
        return;
    }
    let size = window.viewport_size();
    let event = ScrollEvent {
        position: point(size.width * 0.6, size.height * 0.8),
        delta: ScrollDelta::Pixels(point(px(0.), px(-step))),
        ..Default::default()
    };
    window.dispatch_event(PlatformInput::Scroll(event), cx);
    window.on_next_frame(move |window, cx| scroll(window, cx, left - 1, step, on));
    window.refresh();
}

/// When the app began to draw, when it was done, and when macOS had the frame.
struct Frame {
    start: Instant,
    end: Instant,
    submitted: Instant,
}

fn frames_of(events: &[FrameEvent]) -> Vec<Frame> {
    let (mut found, mut drawn) = (Vec::new(), None);
    for event in events {
        match event {
            FrameEvent::Draw(frame) => drawn = Some((frame.draw_start, frame.draw_end)),
            FrameEvent::Present(present) => {
                let submitted = present.present_end;
                found.extend(drawn.take().map(|(start, end)| Frame { start, end, submitted }));
            }
        }
    }
    found
}
