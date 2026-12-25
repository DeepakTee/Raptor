//! The line at the bottom: connection, age of the schema and messages.

use std::time::{Duration, SystemTime};

use gpui_kit::{
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::Profile;

use crate::{
    actions::{RefreshSchema, StopConnecting},
    controls::TextButton,
    theme::{ActiveLook as _, TINT},
};

/// How the current tab's connection is doing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Link {
    /// Not connected.
    #[default]
    Off,
    /// Logging in.
    Connecting,
    /// Connected, and reading the schema.
    Loading,
    /// Connected.
    On,
    /// It did not work, or broke, and why.
    Broken(SharedString),
}

/// What the line shows.
#[derive(Clone, Debug, Default)]
pub struct Status {
    /// The current tab's profile.
    pub profile: Option<Profile>,
    /// Its connection.
    pub link: Link,
    /// The current tab's schema.
    pub schema: Option<String>,
    /// When the schema was read.
    pub refreshed: Option<SystemTime>,
    /// Reading it again has failed.
    pub stale: bool,
    /// The current tab has a transaction that is not committed.
    pub transaction: bool,
    /// About the result, on the right.
    pub result: SharedString,
}

impl Status {
    /// The left part, as a sentence.
    pub fn sentence(&self) -> String {
        let Some(profile) = &self.profile else { return "No connection".into() };
        let name = &profile.name;
        match &self.link {
            Link::Off => format!("{name}: not connected"),
            Link::Connecting => format!("Connecting to {name}…"),
            Link::Loading => format!("Connected to {name}, loading the schema…"),
            Link::On => match &self.schema {
                Some(schema) => format!("Connected to {name}, schema {schema}"),
                None => format!("Connected to {name}"),
            },
            Link::Broken(why) => format!("{name}: {why}"),
        }
    }

    /// How old the schema is, in words.
    pub fn age(&self, now: SystemTime) -> Option<String> {
        self.profile.as_ref()?;
        let age = now.duration_since(self.refreshed?).unwrap_or_default();
        let age = words(age);
        Some(if self.stale {
            format!("Schema may be out of date, read {age}")
        } else {
            format!("Schema read {age}")
        })
    }
}

/// A time span in words, such as `2 hours ago`.
pub(crate) fn words(age: Duration) -> String {
    let (count, unit) = match age.as_secs() {
        0..60 => return "just now".into(),
        s @ 60..3600 => (s / 60, "minute"),
        s @ 3600..86_400 => (s / 3600, "hour"),
        s => (s / 86_400, "day"),
    };
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

/// Draws the line.
pub fn status_bar(status: &Status, cx: &App) -> impl IntoElement + use<> {
    let look = cx.look();
    let colors = look.theme.colors;
    let label = status.profile.as_ref().and_then(|p| p.color.as_deref());
    let label = label.and_then(|name| look.theme.labels.get(name));
    let broken = matches!(status.link, Link::Broken(_));
    let sentence = status.sentence();
    let button = |id: &'static str, label: &'static str, action: fn() -> Box<dyn Action>| {
        TextButton::new(id, label)
            .small()
            .on_click(move |window, cx| window.dispatch_action(action(), cx))
    };
    div()
        .id("status")
        .test_support()
        .role(Role::Status)
        .aria_label(sentence.clone())
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_between()
        .gap_4()
        .h(px(28.))
        .px_3()
        .border_t_1()
        .border_color(colors.line)
        .bg(colors.panel)
        .text_color(colors.muted)
        // A light tint over the panel, so that the text stays readable.
        .when_some(label, |this, label| {
            // Muted text would be too faint on it.
            this.border_color(label)
                .text_color(colors.text)
                .child(div().absolute().inset_0().bg(label.opacity(TINT)))
        })
        .relative()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .min_w_0()
                .when_some(label, |this, label| {
                    this.child(div().flex_shrink_0().size(px(8.)).rounded_full().bg(label))
                })
                .child(
                    div()
                        .truncate()
                        .text_color(if broken { colors.error } else { colors.text })
                        .child(sentence),
                )
                .when(matches!(status.link, Link::Connecting | Link::Loading), |this| {
                    this.child(button("stop-connecting", "Stop", || Box::new(StopConnecting)))
                })
                .when(status.profile.as_ref().is_some_and(|p| p.read_only), |this| {
                    this.child(div().flex_shrink_0().child("Read-only"))
                })
                .when(status.transaction, |this| {
                    let text = "Transaction open";
                    this.child(div().flex_shrink_0().text_color(colors.warning).child(text))
                }),
        )
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .items_center()
                .gap_4()
                .child(status.result.clone())
                .children(status.age(SystemTime::now()).map(|age| {
                    div().when(status.stale, |this| this.text_color(colors.warning)).child(age)
                }))
                .when(status.stale && status.profile.is_some(), |this| {
                    let refresh: fn() -> Box<dyn Action> = || Box::new(RefreshSchema);
                    this.child(button("refresh-stale", "Refresh Schema", refresh))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::{Duration, Link, Profile, Status, SystemTime};

    #[test]
    fn the_line_reads_like_a_sentence() {
        let mut status = Status::default();
        assert_eq!(status.sentence(), "No connection");
        assert_eq!(status.age(SystemTime::now()), None);
        status.profile = Some(Profile::new("local-dev", "mysql", "127.0.0.1", 3306));
        assert_eq!(status.sentence(), "local-dev: not connected");
        status.link = Link::On;
        status.schema = Some("shop".into());
        assert_eq!(status.sentence(), "Connected to local-dev, schema shop");
        let now = SystemTime::now();
        for (seconds, expected) in [
            (5, "Schema read just now"),
            (60, "Schema read 1 minute ago"),
            (7300, "Schema read 2 hours ago"),
            (200_000, "Schema read 2 days ago"),
        ] {
            status.refreshed = Some(now - Duration::from_secs(seconds));
            assert_eq!(status.age(now).unwrap(), expected);
        }
        status.stale = true;
        assert!(status.age(now).unwrap().contains("out of date"));
    }
}
