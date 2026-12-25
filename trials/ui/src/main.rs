//! `raptor-ui-trial`: opens the trial window.
//! `--measure`: types and scrolls by itself, prints timings and quits.

use std::time::Duration;

use ::gpui::profiler::FrameTimingCollector;
use gpui_kit::*;
use raptor_ui_trial::{PopupKind, Trial, engine};

fn main() {
    let measure = std::env::args().any(|a| a == "--measure");
    let work = std::env::args().any(|a| a == "--work");
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            raptor_ui_trial::init(cx);
            if !measure {
                cx.activate(true);
            }
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1300.), px(900.)),
                    cx,
                ))),
                ..Default::default()
            };
            let opened = gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| Trial::new(engine::document(2_000), PopupKind::Ours, window, cx))
            });
            cx.spawn(async move |cx| {
                let (window, trial) = opened.await.expect("window opens");
                cx.update_window(window, |_, window, cx| {
                    if measure {
                        window.set_window_title("Click here, then hands off for 60 seconds");
                    }
                    trial.update(cx, |trial, cx| {
                        trial.underline(9, 7..13, cx);
                        trial.editor.update(cx, |editor, cx| {
                            editor.focus(window, cx);
                            let line = if measure || work { 1_000 } else { 7 };
                            editor.set_cursor_position(Position::new(line, 0), window, cx);
                        });
                    });
                })
                .expect("window is open");
                if work {
                    cpu_work(window, cx).await;
                    cx.update(|cx| cx.quit());
                }
                if measure {
                    for _ in 0..5 {
                        if run(window, cx).await {
                            break;
                        }
                    }
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}

use gpui_kit::component::input::Position;

const QUERY: &str =
    "SELECT c.name, o.total FROM orders o JOIN customers c WHERE o.status = 'paid' ";

fn keystroke(ch: char) -> Keystroke {
    Keystroke {
        modifiers: Modifiers {
            shift: ch.is_uppercase(),
            ..Default::default()
        },
        key: if ch == ' ' {
            "space".into()
        } else {
            ch.to_lowercase().to_string()
        },
        key_char: Some(ch.to_string()),
    }
}

/// Main-thread work per key without waiting for the display, so it also runs
/// while the window is hidden. Leaves out submission to the GPU.
async fn cpu_work(window: AnyWindowHandle, cx: &mut AsyncApp) {
    for gap in [0, 43] {
        let (mut handler, mut draw) = (vec![], vec![]);
        for ch in QUERY.chars().cycle().take(1_200) {
            cx.background_executor()
                .timer(Duration::from_millis(gap))
                .await;
            cx.update_window(window, |_, window, cx| {
                window.draw(cx).clear(cx); // anything left over, such as a caret blink
                let start = std::time::Instant::now();
                window.dispatch_keystroke(keystroke(ch), cx);
                handler.push(start.elapsed().as_nanos() as u64);
            })
            .expect("window is open");
            cx.update_window(window, |_, window, cx| {
                let start = std::time::Instant::now();
                window.draw(cx).clear(cx);
                draw.push(start.elapsed().as_nanos() as u64);
            })
            .expect("window is open");
        }
        println!("CPU work, {gap} ms between keys");
        let sum: Vec<u64> = handler.iter().zip(&draw).map(|(a, b)| a + b).collect();
        print_quantiles("  key handler", handler);
        print_quantiles("  draw", draw);
        print_quantiles("  both", sum);
    }
}

/// Returns whether the window kept the focus, without which the numbers mean nothing.
async fn run(window: AnyWindowHandle, cx: &mut AsyncApp) -> bool {
    let pause = |cx: &AsyncApp, ms| cx.background_executor().timer(Duration::from_millis(ms));
    let active = |cx: &mut AsyncApp| {
        cx.update_window(window, |_, window, _| window.is_window_active())
            .unwrap_or(false)
    };
    for _ in 0..18_000 {
        if active(cx) {
            break;
        }
        pause(cx, 100).await;
    }
    pause(cx, 1_500).await;
    if !active(cx) {
        println!("INVALID: the window did not stay active");
        return false;
    }
    ::gpui::profiler::set_trace_enabled(true);

    // Typing. Dispatch-to-submit latency comes from gpui's own input histogram.
    let mut frames = FrameTimingCollector::new();
    let mut handler = Vec::new();
    for ch in QUERY.chars().cycle().take(700) {
        if !active(cx) {
            println!("INVALID: lost focus while typing");
            return false;
        }
        let key = keystroke(ch);
        let started = std::time::Instant::now();
        cx.update_window(window, |_, window, cx| window.dispatch_keystroke(key, cx))
            .expect("window is open");
        handler.push(started.elapsed().as_nanos() as u64);
        // 43 ms is not a multiple of any refresh interval, so keys land at every phase of it.
        pause(cx, 43).await;
    }
    cx.update_window(window, |_, window, cx| {
        println!("window active: {}, refresh interval: {:?}", window.is_window_active(), window.refresh_interval(cx));
        let snapshot = window.input_latency_snapshot();
        let h = &snapshot.latency_histogram;
        println!("key press to frame submitted, including the wait for the display's next refresh (n={}):", h.len());
        println!("  p50 {:.2} ms  p95 {:.2} ms  p99 {:.2} ms  max {:.2} ms", ms(h.value_at_quantile(0.5)), ms(h.value_at_quantile(0.95)), ms(h.value_at_quantile(0.99)), ms(h.max()));
    })
    .expect("window is open");
    let work = report("typing", &frames.collect_unseen());
    print_quantiles("  key handler", handler.clone());
    if work.len() >= handler.len() {
        // Frames and keys are one to one apart from caret blinks, so add worst to worst.
        let (h95, w95) = (quantile(&handler, 0.95), quantile(&work, 0.95));
        println!(
            "  handler p95 + frame p95 (no display wait): {:.2} ms",
            ms(h95 + w95)
        );
    }

    // Scrolling: a wheel event for every frame.
    for step in [300., 2_400.] {
        cx.update_window(window, |_, window, cx| scroll(window, cx, 0, 1_200, step))
            .expect("window is open");
        let _ = frames.collect_unseen();
        let started = std::time::Instant::now();
        while SCROLLING.load(std::sync::atomic::Ordering::Relaxed) {
            pause(cx, 5).await;
        }
        println!(
            "scroll {step} px per frame over {:.1} s",
            started.elapsed().as_secs_f32()
        );
        report("scroll", &frames.collect_unseen());
        pause(cx, 1_000).await;
        let _ = frames.collect_unseen();
    }
    println!("window still active at the end: {}", active(cx));
    active(cx)
}

/// So that caret blinks after the scroll are not counted as slow frames.
static SCROLLING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn scroll(window: &mut Window, cx: &mut App, done: usize, total: usize, step: f32) {
    SCROLLING.store(done < total, std::sync::atomic::Ordering::Relaxed);
    if done == total {
        return;
    }
    let event = ScrollEvent {
        position: point(px(600.), px(700.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-step))),
        ..Default::default()
    };
    window.dispatch_event(PlatformInput::Scroll(event), cx);
    window.on_next_frame(move |window, cx| scroll(window, cx, done + 1, total, step));
    window.refresh();
}

fn ms(nanos: u64) -> f64 {
    nanos as f64 / 1e6
}

fn quantile(values: &[u64], q: f64) -> u64 {
    let mut values = values.to_vec();
    values.sort_unstable();
    values
        .get(((values.len() as f64 * q) as usize).min(values.len().saturating_sub(1)))
        .copied()
        .unwrap_or(0)
}

fn print_quantiles(name: &str, values: Vec<u64>) {
    println!(
        "{name}: p50 {:.2} ms  p95 {:.2} ms  p99 {:.2} ms  max {:.2} ms (n={})",
        ms(quantile(&values, 0.5)),
        ms(quantile(&values, 0.95)),
        ms(quantile(&values, 0.99)),
        ms(quantile(&values, 1.0)),
        values.len()
    );
}

/// Returns each frame's main-thread work, from the refresh signal to submission.
fn report(name: &str, events: &[::gpui::profiler::FrameEvent]) -> Vec<u64> {
    use ::gpui::profiler::FrameEvent::{Draw, Present};
    let (mut work, mut gaps, mut pending, mut last) = (vec![], vec![], None, None);
    for event in events {
        match event {
            Draw(frame) => pending = Some(*frame),
            Present(present) => {
                let Some(frame) = pending.take() else {
                    continue;
                };
                work.push(
                    present
                        .present_end
                        .duration_since(frame.draw_start)
                        .as_nanos() as u64,
                );
                if let Some(last) = last.replace(present.present_end) {
                    gaps.push(present.present_end.duration_since(last).as_nanos() as u64);
                }
            }
        }
    }
    print_quantiles(&format!("  {name}: draw and submit"), work.clone());
    if name == "scroll" {
        print_quantiles("  gap between frames", gaps.clone());
        let over = |limit: f64| gaps.iter().filter(|g| ms(**g) > limit).count();
        println!(
            "  gaps over 12.5 ms: {}  over 17.5 ms (below 60 fps): {}  over 25 ms: {}",
            over(12.5),
            over(17.5),
            over(25.0)
        );
    }
    work
}
