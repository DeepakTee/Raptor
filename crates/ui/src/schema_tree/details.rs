//! A closer look at one object: comment, details and definition.

use std::sync::Arc;

use gpui_kit::{
    base::FocusTrapElement as _,
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{
    Command, EventKind, IntrospectScope, IntrospectStep, ProfileId,
    catalog::{CatalogSnapshot, ObjectKind, ObjectName},
};

use crate::{
    backend::Backend,
    controls::{TextButton, floating},
    theme::ActiveLook as _,
};

gpui_kit::actions!(
    raptor_details,
    [
        /// Closes the panel.
        Dismiss
    ]
);

const CONTEXT: &str = "Details";

/// Binds its keys. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Dismiss, Some(CONTEXT))]);
}

/// The user is done.
pub struct Closed;

/// The panel.
pub struct Details {
    profile: ProfileId,
    schema: String,
    object: ObjectName,
    /// The column that the user asked for.
    column: Option<String>,
    lines: Vec<(SharedString, SharedString)>,
    source: Option<SharedString>,
    /// Why there is no definition.
    problem: Option<SharedString>,
    loading: bool,
    close: FocusHandle,
    focus: FocusHandle,
}

impl EventEmitter<Closed> for Details {}

impl Details {
    /// Opens it, and reads the definition if that is not known.
    pub fn new(
        profile: ProfileId,
        schema: String,
        object: ObjectName,
        column: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let close = cx.focus_handle();
        close.focus(window, cx);
        let mut this = Self {
            profile,
            schema,
            object,
            column,
            lines: Vec::new(),
            source: None,
            problem: None,
            loading: false,
            close,
            focus: cx.focus_handle(),
        };
        this.look(cx);
        if this.source.is_none() && this.object.kind != ObjectKind::Table {
            this.load(cx);
        }
        this
    }

    /// The definition, once it is there.
    pub fn source(&self) -> Option<&str> {
        self.source.as_deref()
    }

    /// Everything else.
    pub fn lines(&self) -> &[(SharedString, SharedString)] {
        &self.lines
    }

    /// Why there is no definition.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        let command = Command::Refresh {
            profile: self.profile.clone(),
            step: IntrospectStep::Source,
            scope: IntrospectScope::Object {
                schema: self.schema.clone(),
                object: self.object.clone(),
            },
        };
        let this = cx.weak_entity();
        Backend::send(cx, command, move |event, cx| {
            let _ = this.update(cx, |this, cx| {
                match event {
                    EventKind::Finished { .. } => {
                        this.look(cx);
                        if this.source.is_none() {
                            let why = "The server does not show the definition to this user.";
                            this.problem = Some(why.into());
                        }
                    }
                    EventKind::Failed(error) => this.problem = Some(error.to_string().into()),
                    _ => return,
                }
                this.loading = false;
                cx.notify();
            });
        });
    }

    fn look(&mut self, cx: &App) {
        let Some(catalog) = Backend::service(cx).catalog(&self.profile) else { return };
        let found = describe(&catalog, &self.schema, &self.object, self.column.as_deref());
        (self.lines, self.source) = found.unwrap_or_default();
    }
}

type Described = (Vec<(SharedString, SharedString)>, Option<SharedString>);

fn describe(
    catalog: &Arc<CatalogSnapshot>,
    schema: &str,
    name: &ObjectName,
    column: Option<&str>,
) -> Option<Described> {
    let object = catalog.schema(schema)?.object(name)?;
    let mut lines: Vec<(SharedString, SharedString)> = Vec::new();
    let mut add = |name: &str, value: &str| {
        if !value.is_empty() {
            lines.push((name.to_owned().into(), value.to_owned().into()));
        }
    };
    if let Some(column) = column.and_then(|name| object.columns().find(|c| c.name() == name)) {
        let null = if column.is_nullable() { "" } else { " not null" };
        add("Column", &format!("{}, {}{null}", column.name(), column.type_name()));
        add("Column default", column.default().unwrap_or_default());
        add("Column comment", column.comment());
    }
    add("Comment", object.comment());
    add("Table", object.parent().unwrap_or_default());
    add("Returns", object.returns().unwrap_or_default());
    let columns = object.columns().len();
    if columns > 0 {
        add("Columns", &columns.to_string());
    }
    for key in object.referenced_by() {
        let table = key.table();
        add("Referenced by", &format!("{}.{}", table.schema().name(), table.name()));
    }
    // Also those that this version does not know (CAT-6).
    for (name, value) in object.extra().into_iter().flatten() {
        add(name, value);
    }
    Some((lines, object.source().map(|text| text.to_owned().into())))
}

/// What the user calls it.
pub fn kind_name(kind: ObjectKind) -> &'static str {
    match kind {
        ObjectKind::Table => "Table",
        ObjectKind::View => "View",
        ObjectKind::Procedure => "Procedure",
        ObjectKind::Function => "Function",
        ObjectKind::Trigger => "Trigger",
    }
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let look = cx.look().clone();
        let colors = look.theme.colors;
        let title = format!("{} {}.{}", kind_name(self.object.kind), self.schema, self.object.name);
        let this = cx.weak_entity();
        let close = TextButton::new("close", "Close").focus(&self.close).on_click(move |_, cx| {
            let _ = this.update(cx, |_, cx| cx.emit(Closed));
        });
        let copy = self.source.clone().map(|text| {
            TextButton::new("copy", "Copy Definition").on_click(move |_, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
            })
        });
        floating(cx)
            .id("details")
            .key_context(CONTEXT)
            .role(Role::Dialog)
            .aria_label(title.clone())
            .w(px(600.))
            .max_h(window.viewport_size().height - px(80.))
            .p_4()
            .gap_3()
            .on_action(cx.listener(|_, _: &Dismiss, _, cx| cx.emit(Closed)))
            .child(div().child(title))
            .child(
                div()
                    .id("lines")
                    .flex()
                    .flex_col()
                    .gap_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(self.lines.iter().map(|(name, value)| {
                        div()
                            .flex()
                            .gap_3()
                            .child(
                                div()
                                    .w(px(120.))
                                    .flex_shrink_0()
                                    .text_color(colors.muted)
                                    .child(name.clone()),
                            )
                            .child(div().min_w_0().child(value.clone()))
                    }))
                    .when(self.loading, |lines| {
                        lines.child(div().text_color(colors.muted).child("Reading the definition…"))
                    })
                    .when_some(self.problem.clone(), |lines, text| {
                        lines.child(div().text_color(colors.error).child(text))
                    })
                    .when_some(self.source.clone(), |lines, text| {
                        lines.child(
                            div()
                                .pt_2()
                                .font_family(look.code_font.clone())
                                .text_size(look.code_size)
                                .child(text),
                        )
                    }),
            )
            .child(div().flex().justify_end().gap_2().children(copy).child(close))
            .focus_trap("details", &self.focus)
    }
}
