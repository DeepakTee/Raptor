//! The schema tree: what the database of the tab in front holds.

mod details;
mod rows;

use std::{collections::HashMap, ops::Range, sync::Arc};

use gpui_kit::{
    component::menu::ContextMenuExt as _,
    prelude::{FluentBuilder as _, *},
    *,
};
use raptor_app::{
    Command, EventKind, IntrospectScope, IntrospectStep, ProfileId,
    catalog::{CatalogSnapshot, LoadStage, ObjectKind, ObjectName, ObjectView, ParameterMode},
};

use crate::{
    actions::{
        ChooseConnection, Connect, CopyName, EditConnection, Find, NewConnection, RefreshSchema,
        ShowDetails, StopConnecting,
    },
    backend::Backend,
    connections::Connections,
    controls::{InputEvent, InputState, TextButton, empty_state, field},
    status::Link,
    theme::{ActiveLook as _, CORNER, ROW},
};

pub use details::{Closed, Details};
use rows::{Group, Opened, Place, Row, Rows, Section, name_of, triggers};

gpui_kit::actions!(
    raptor_tree,
    [
        /// Moves down.
        Down,
        /// Moves up.
        Up,
        /// Opens a row, or moves into it.
        Into,
        /// Closes a row, or moves out of it.
        Out,
        /// Opens or closes a row, or shows its details.
        Toggle,
        /// Moves to the first row.
        First,
        /// Moves to the last row.
        Last,
        /// Moves a page down.
        PageDown,
        /// Moves a page up.
        PageUp,
        /// Leaves the filter for the rows.
        LeaveFilter,
        /// Empties the filter.
        ClearFilter
    ]
);

const CONTEXT: &str = "SchemaTree";
const PAGE: usize = 12;

/// Binds its keys. Call it after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    details::init(cx);
    let rows = Some("SchemaRows");
    let filter = Some("SchemaTree > Input");
    cx.bind_keys([
        KeyBinding::new("down", Down, rows),
        KeyBinding::new("up", Up, rows),
        KeyBinding::new("right", Into, rows),
        KeyBinding::new("left", Out, rows),
        KeyBinding::new("enter", Toggle, rows),
        KeyBinding::new("space", ShowDetails, rows),
        KeyBinding::new("home", First, rows),
        KeyBinding::new("end", Last, rows),
        KeyBinding::new("pagedown", PageDown, rows),
        KeyBinding::new("pageup", PageUp, rows),
        KeyBinding::new("cmd-c", CopyName, rows),
        KeyBinding::new("escape", ClearFilter, rows),
        KeyBinding::new("down", LeaveFilter, filter),
        KeyBinding::new("enter", LeaveFilter, filter),
        KeyBinding::new("escape", ClearFilter, filter),
    ]);
}

/// What the window has to do.
pub enum TreeEvent {
    /// Show the details of an object.
    Details {
        /// The connection.
        profile: ProfileId,
        /// The schema that holds it.
        schema: String,
        /// The object.
        object: ObjectName,
    },
    /// Tell the user.
    Tell(String),
}

/// What is open and selected, for each connection.
#[derive(Clone, Default)]
struct View {
    opened: Opened,
    selected: Option<Place>,
}

/// The area on the left.
pub struct SchemaTree {
    connections: Entity<Connections>,
    profile: Option<ProfileId>,
    /// The schema of the tab in front.
    current: Option<String>,
    catalog: Arc<CatalogSnapshot>,
    views: HashMap<ProfileId, View>,
    rows: Rows,
    selected: Option<usize>,
    filter: Entity<InputState>,
    scroll: UniformListScrollHandle,
    focus: FocusHandle,
}

impl EventEmitter<TreeEvent> for SchemaTree {}

impl SchemaTree {
    /// A tree for no connection yet.
    pub fn new(
        connections: Entity<Connections>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter tables"));
        cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
            if let InputEvent::Change = event {
                this.list(cx);
                this.selected = this.first_found();
                this.scroll.scroll_to_item(this.selected.unwrap_or(0), ScrollStrategy::Nearest);
            }
        })
        .detach();
        cx.observe(&connections, |this, _, cx| this.reread(cx)).detach();
        Self {
            connections,
            profile: None,
            current: None,
            catalog: Arc::default(),
            views: HashMap::new(),
            rows: Rows::default(),
            selected: None,
            filter,
            scroll: UniformListScrollHandle::new(),
            focus: cx.focus_handle(),
        }
    }

    /// Shows the schemas of a connection. `current` is the tab's schema.
    pub fn show(
        &mut self,
        profile: Option<ProfileId>,
        current: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.profile == profile && self.current == current {
            return;
        }
        let other = self.profile != profile;
        (self.profile, self.current) = (profile, current);
        if let (Some(profile), Some(schema)) = (&self.profile, &self.current) {
            let view = self.views.entry(profile.clone()).or_default();
            view.opened.set(Place::schema(schema), true);
        }
        if other {
            self.catalog = Arc::default();
            self.selected = None;
        }
        self.reread(cx);
        self.list(cx);
        cx.notify();
    }

    fn reread(&mut self, cx: &mut Context<Self>) {
        let service = Backend::service(cx);
        let catalog = self.profile.as_ref().and_then(|id| service.catalog(id)).unwrap_or_default();
        if !Arc::ptr_eq(&catalog, &self.catalog) {
            self.catalog = catalog;
            self.list(cx);
        }
        cx.notify();
    }

    fn view(&self) -> View {
        self.profile.as_ref().and_then(|id| self.views.get(id)).cloned().unwrap_or_default()
    }

    /// Makes the list of rows again, and finds the selected one in it.
    fn list(&mut self, cx: &mut Context<Self>) {
        let (view, filter) = (self.view(), self.filter.read(cx).value());
        self.rows = Rows::new(&self.catalog, &view.opened, &filter);
        let row = view.selected.and_then(|place| place.find(&self.catalog));
        self.selected = row.and_then(|row| self.rows.list.iter().position(|other| *other == row));
        cx.notify();
    }

    fn first_found(&self) -> Option<usize> {
        self.rows.list.iter().position(|row| matches!(row, Row::Object(_)))
    }

    /// What the tree shows, one line for each row, for tests.
    pub fn lines(&self) -> Vec<String> {
        let line = |(ix, row): (usize, &Row)| {
            let (_, label, detail) = self.words(*row);
            let mark = if self.selected == Some(ix) { ">" } else { "" };
            format!("{mark}{}{label} {detail}", "  ".repeat(row.depth())).trim_end().to_owned()
        };
        self.rows.list.iter().enumerate().map(line).collect()
    }

    /// How many rows there are.
    pub fn len(&self) -> usize {
        self.rows.list.len()
    }

    /// Whether there is nothing to show.
    pub fn is_empty(&self) -> bool {
        self.rows.list.is_empty()
    }

    /// The schema of the selected row, if the user is in the tree.
    fn selected_schema(&self) -> Option<String> {
        let row = *self.rows.list.get(self.selected?)?;
        Some(self.catalog.schema_by_id(row.schema())?.name().into())
    }

    // Moving and opening

    /// Shows an object, and moves the focus to it.
    pub fn reveal(
        &mut self,
        schema: &str,
        object: ObjectName,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(profile) = self.profile.clone() else { return };
        self.filter.update(cx, |filter, cx| filter.set_value("", window, cx));
        let view = self.views.entry(profile).or_default();
        view.opened.set(Place::schema(schema), true);
        view.opened.set(Place::group(schema, Group::of(object.kind)), true);
        let place = Place::object(schema, object);
        view.opened.set(place.clone(), true);
        view.selected = Some(place);
        self.list(cx);
        self.wanted(schema, cx);
        if let Some(ix) = self.selected {
            self.scroll.scroll_to_item(ix, ScrollStrategy::Center);
        }
        self.focus.focus(window, cx);
    }

    /// Loads this schema before the others, if it is not loaded.
    fn wanted(&self, schema: &str, cx: &mut Context<Self>) {
        let Some(profile) = self.profile.clone() else { return };
        let stage = self.catalog.schema(schema).map(|schema| schema.stage());
        if stage == Some(LoadStage::Names) {
            let command = Command::UseSchema { profile, schema: schema.into() };
            Backend::send(cx, command, |_, _| {});
        }
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        let ix = ix.min(self.rows.list.len().saturating_sub(1));
        let Some(row) = self.rows.list.get(ix) else { return };
        let place = Place::of(*row, &self.catalog);
        if let Some(profile) = self.profile.clone() {
            self.views.entry(profile).or_default().selected = place;
        }
        self.selected = Some(ix);
        self.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let ix = self.selected.map_or(0, |ix| ix.saturating_add_signed(by));
        self.select(ix, cx);
    }

    fn set_open(&mut self, ix: usize, open: bool, cx: &mut Context<Self>) {
        let Some(row) = self.rows.list.get(ix).copied().filter(|row| row.opens()) else { return };
        let Some(place) = Place::of(row, &self.catalog) else { return };
        let Some(profile) = self.profile.clone() else { return };
        let schema = place.schema.clone();
        self.views.entry(profile).or_default().opened.set(place, open);
        self.list(cx);
        if open {
            self.wanted(&schema, cx);
        }
    }

    fn move_in(&mut self, _: &Into, _: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.selected else { return self.select(0, cx) };
        let row = self.rows.list[ix];
        if !row.opens() {
            return;
        }
        if self.rows.open.contains(&row) {
            self.select(ix + 1, cx);
        } else {
            self.set_open(ix, true, cx);
        }
    }

    fn move_out(&mut self, _: &Out, _: &mut Window, cx: &mut Context<Self>) {
        let Some(ix) = self.selected else { return self.select(0, cx) };
        let row = self.rows.list[ix];
        // With a filter, schemas and groups stay open.
        if self.rows.open.contains(&row) {
            self.set_open(ix, false, cx);
            if !self.rows.open.contains(&row) {
                return;
            }
        }
        let above = self.rows.list[..ix].iter().rposition(|other| other.depth() < row.depth());
        if let Some(above) = above {
            self.select(above, cx);
        }
    }

    fn toggle(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(row) = self.rows.list.get(ix) else { return };
        if row.opens() {
            self.set_open(ix, !self.rows.open.contains(row), cx);
        } else {
            self.show_details(cx);
        }
    }

    fn show_details(&mut self, cx: &mut Context<Self>) {
        let Some(row) = self.selected.and_then(|ix| self.rows.list.get(ix)) else { return };
        let row = match *row {
            Row::Entry(id, Section::Triggers, ix) => {
                let table = self.catalog.object_by_id(id);
                let trigger = table.and_then(|table| triggers(table).nth(ix as usize));
                trigger.map_or(*row, |trigger| Row::Object(trigger.id()))
            }
            row => row,
        };
        let object = row.object().and_then(|id| self.catalog.object_by_id(id));
        let (Some(object), Some(profile)) = (object, self.profile.clone()) else { return };
        cx.emit(TreeEvent::Details {
            profile,
            schema: object.schema().name().into(),
            object: name_of(object),
        });
    }

    fn copy_name(&mut self, _: &CopyName, _: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.selected.and_then(|ix| self.rows.list.get(ix)) else { return };
        let label = self.words(*row).1;
        cx.write_to_clipboard(ClipboardItem::new_string(label.to_string()));
    }

    /// Reads the schema of the selected row again, or only its object.
    fn refresh(&mut self, _: &RefreshSchema, _: &mut Window, cx: &mut Context<Self>) {
        let row = self.selected.and_then(|ix| self.rows.list.get(ix)).copied();
        let connected = self.profile.as_ref().map(|id| self.connections.read(cx).state(id).link);
        let (Some(Link::On | Link::Loading), Some(profile), Some(schema), Some(row)) =
            (connected, self.profile.clone(), self.selected_schema(), row)
        else {
            // The window reads everything, or connects.
            return cx.propagate();
        };
        let object = row.object().and_then(|id| self.catalog.object_by_id(id)).map(name_of);
        let scope = match object {
            Some(object) => IntrospectScope::Object { schema, object },
            None => IntrospectScope::Schema(schema),
        };
        let command = Command::Refresh { profile, step: IntrospectStep::Structure, scope };
        let this = cx.weak_entity();
        Backend::send(cx, command, move |event, cx| {
            if let EventKind::Failed(error) = event {
                let _ = this.update(cx, |_, cx| cx.emit(TreeEvent::Tell(error.to_string())));
            }
        });
    }

    // Words and pictures

    fn object_of(&self, row: Row) -> Option<ObjectView<'_>> {
        self.catalog.object_by_id(row.object()?)
    }

    /// The icon, the name and what stands behind it.
    fn words(&self, row: Row) -> (Option<&'static str>, SharedString, SharedString) {
        let own = |text: &str| SharedString::from(text.to_owned());
        let nothing = (None, SharedString::default(), SharedString::default());
        match row {
            Row::Schema(id) => {
                let Some(schema) = self.catalog.schema_by_id(id) else { return nothing };
                let detail = match schema.stage() {
                    LoadStage::Names => "names only",
                    _ if self.current.as_deref() == Some(schema.name()) => "current",
                    _ => "",
                };
                (Some("database"), own(schema.name()), detail.into())
            }
            Row::Group(id, group) => {
                let count = self.rows.counts.get(&(id, group)).copied().unwrap_or_default();
                (None, group.label().into(), count.to_string().into())
            }
            Row::Object(_) => {
                let Some(object) = self.object_of(row) else { return nothing };
                let icon = match object.kind() {
                    ObjectKind::Table => "table-2",
                    ObjectKind::View => "eye",
                    ObjectKind::Procedure => "workflow",
                    ObjectKind::Function => "square-function",
                    ObjectKind::Trigger => "asterisk",
                };
                let detail = object.returns().or(object.parent()).unwrap_or(object.comment());
                // Of several with one name, the arguments tell which it is.
                let overloaded =
                    object.kind() == ObjectKind::Function || object.kind() == ObjectKind::Procedure;
                let name = match object.variant() {
                    "" => own(object.name()),
                    arguments if overloaded => format!("{}({arguments})", object.name()).into(),
                    _ => own(object.name()),
                };
                (Some(icon), name, own(detail))
            }
            Row::Unloaded(_) => (None, "Columns are not loaded yet".into(), "".into()),
            Row::Column(_, ix) => {
                let column = self.object_of(row).and_then(|o| o.columns().nth(ix as usize));
                let Some(column) = column else { return nothing };
                let icon = match (column.is_primary_key(), column.is_foreign_key()) {
                    (true, _) => "key-round",
                    (_, true) => "link",
                    _ => "columns-3",
                };
                let null = if column.is_nullable() { "" } else { " not null" };
                (Some(icon), own(column.name()), format!("{}{null}", column.type_name()).into())
            }
            Row::Parameter(_, ix) => {
                let parameter = self.object_of(row).and_then(|o| o.parameters().nth(ix as usize));
                let Some(parameter) = parameter else { return nothing };
                let mode = match parameter.mode {
                    ParameterMode::In => "in",
                    ParameterMode::Out => "out",
                    ParameterMode::InOut => "in and out",
                };
                let detail = format!("{} {mode}", parameter.type_name);
                (Some("at-sign"), parameter.name.into(), detail.into())
            }
            Row::Section(_, section) => {
                let count = self.object_of(row).map_or(0, |object| section.count(object));
                (None, section.label().into(), count.to_string().into())
            }
            Row::Entry(_, section, ix) => {
                let (Some(object), ix) = (self.object_of(row), ix as usize) else {
                    return nothing;
                };
                match section {
                    Section::Indexes => {
                        let Some(index) = object.indexes().nth(ix) else { return nothing };
                        let columns = index.columns().collect::<Vec<_>>().join(", ");
                        let (icon, kind) = match (index.is_primary(), index.is_unique()) {
                            (true, _) => ("key-round", "primary key: "),
                            (_, true) => ("list", "unique: "),
                            _ => ("list", ""),
                        };
                        (Some(icon), own(index.name()), format!("{kind}{columns}").into())
                    }
                    Section::ForeignKeys => {
                        let Some(key) = object.foreign_keys().nth(ix) else { return nothing };
                        let (schema, table) = key.target_name();
                        let near = schema == object.schema().name();
                        let target =
                            if near { table.to_owned() } else { format!("{schema}.{table}") };
                        let pairs = key.column_pairs();
                        let pairs = pairs.map(|(from, to)| format!("{from} → {target}.{to}"));
                        let pairs = pairs.collect::<Vec<_>>().join(", ");
                        (Some("link"), own(key.name()), pairs.into())
                    }
                    Section::Triggers => {
                        let Some(trigger) = triggers(object).nth(ix) else { return nothing };
                        (Some("asterisk"), own(trigger.name()), "".into())
                    }
                    Section::Extra => {
                        let extra = object.extra().and_then(|extra| extra.iter().nth(ix));
                        let Some((name, value)) = extra else { return nothing };
                        (Some("list"), own(name), own(value))
                    }
                }
            }
        }
    }

    fn draw_rows(
        &self,
        range: Range<usize>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let focused = self.focus.is_focused(window);
        range
            .filter_map(|ix| Some(self.draw_row(ix, *self.rows.list.get(ix)?, focused, cx)))
            .collect()
    }

    fn draw_row(&self, ix: usize, row: Row, focused: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = *cx.colors();
        let (icon, label, detail) = self.words(row);
        let selected = self.selected == Some(ix);
        let open = self.rows.open.contains(&row);
        let spoken =
            if detail.is_empty() { label.clone() } else { format!("{label}, {detail}").into() };
        let mark = if open { "icons/chevron-down.svg" } else { "icons/chevron-right.svg" };
        div()
            .id(ix)
            .test_support()
            .role(Role::TreeItem)
            .aria_label(spoken)
            .aria_level(row.depth() + 1)
            .aria_selected(selected)
            .when(row.opens(), |this| this.aria_expanded(open))
            .flex()
            .items_center()
            .gap_1()
            .w_full()
            .h(ROW)
            .pl(px(8. + 12. * row.depth() as f32))
            .pr_2()
            .when(selected, |this| this.bg(if focused { colors.selection } else { colors.hover }))
            .when(!selected, |this| this.hover(move |style| style.bg(colors.hover)))
            .child(div().flex_shrink_0().size(px(14.)).when(row.opens(), |this| {
                this.child(svg().path(mark).size(px(14.)).text_color(colors.muted))
            }))
            .children(icon.map(|icon| {
                svg()
                    .path(SharedString::from(format!("icons/{icon}.svg")))
                    .flex_shrink_0()
                    .size(px(14.))
                    .text_color(colors.muted)
            }))
            .child(
                div()
                    .flex_shrink_0()
                    .max_w(relative(0.8))
                    .truncate()
                    .when(icon.is_none(), |this| this.text_color(colors.muted))
                    .child(label),
            )
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .pl_1()
                    .text_color(if selected { colors.text } else { colors.muted })
                    .child(detail),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window, cx);
                    this.select(ix, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                this.select(ix, cx);
                if row.opens() {
                    this.toggle(ix, cx);
                }
            }))
            .context_menu(move |menu, _, _| {
                let menu = menu.menu("Copy Name", Box::new(CopyName));
                let menu = if row.object().is_some() {
                    menu.menu("Show Details", Box::new(ShowDetails))
                } else {
                    menu
                };
                menu.menu("Refresh Schema", Box::new(RefreshSchema))
            })
            .into_any_element()
    }

    /// The sentence that stands where the rows would be, and what to do.
    fn nothing(&self, cx: &App) -> Option<(SharedString, Vec<TextButton>)> {
        let act = |id: &'static str, label: &'static str, action: fn() -> Box<dyn Action>| {
            TextButton::new(id, label)
                .on_click(move |window, cx| window.dispatch_action(action(), cx))
        };
        let connections = self.connections.read(cx);
        let Some(profile) = self.profile.as_ref().and_then(|id| connections.get(id)) else {
            if !connections.is_read() {
                return Some(("".into(), vec![]));
            }
            if connections.all().is_empty() {
                let new = act("new", "New Connection", || Box::new(NewConnection)).main();
                return Some(("Connect to a database to see its tables.".into(), vec![new]));
            }
            let choose = act("choose", "Choose Connection", || Box::new(ChooseConnection)).main();
            return Some(("This tab has no connection.".into(), vec![choose]));
        };
        if self.catalog.schemas().len() > 0 {
            let nothing = self.rows.list.is_empty();
            return nothing.then(|| ("No table has this name.".into(), vec![]));
        }
        let name = &profile.name;
        let id = ProfileId(profile.id.clone());
        Some(match connections.state(&id).link {
            Link::Off => {
                let connect = act("connect", "Connect", || Box::new(Connect)).main();
                (format!("{name} is not connected.").into(), vec![connect])
            }
            link @ (Link::Connecting | Link::Loading) => {
                let stop = act("stop", "Stop", || Box::new(StopConnecting));
                let text = match link {
                    Link::Connecting => format!("Connecting to {name}…").into(),
                    _ => "Reading the schemas… You can write and run queries already.".into(),
                };
                (text, vec![stop])
            }
            Link::On => {
                let read = connections.state(&id).refreshed.is_some();
                let text = match read {
                    true => "This user sees no schemas.",
                    false => "The schemas are not read yet.",
                };
                let refresh = act("refresh", "Refresh Schema", || Box::new(RefreshSchema));
                (text.into(), vec![refresh])
            }
            Link::Broken(why) => {
                let again = act("again", "Try Again", || Box::new(Connect)).main();
                let edit = act("edit", "Edit Connection", || Box::new(EditConnection));
                (why, vec![again, edit])
            }
        })
    }

    fn clear(&mut self, _: &ClearFilter, window: &mut Window, cx: &mut Context<Self>) {
        self.filter.update(cx, |filter, cx| filter.set_value("", window, cx));
        self.list(cx);
        self.focus.focus(window, cx);
    }
}

impl Focusable for SchemaTree {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for SchemaTree {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = *cx.colors();
        let nothing = self.nothing(cx);
        let has_rows = self.catalog.schemas().len() > 0;
        let name = self.profile.as_ref().and_then(|id| self.connections.read(cx).get(id));
        let name = name.map_or("Choose Connection".into(), |profile| profile.name.clone());
        let focused = self.focus.is_focused(window);
        div()
            .id("tree")
            .key_context(CONTEXT)
            .size_full()
            .flex()
            .flex_col()
            .bg(colors.panel)
            .on_action(cx.listener(|this, _: &Find, window, cx| {
                this.filter.update(cx, |filter, cx| filter.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &LeaveFilter, window, cx| {
                this.focus.focus(window, cx);
                if let Some(ix) = this.first_found() {
                    this.select(ix, cx);
                }
            }))
            .on_action(cx.listener(Self::clear))
            .on_action(cx.listener(Self::refresh))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .gap_1()
                    .p_2()
                    .child(
                        div()
                            .id("connection")
                            .test_support()
                            .role(Role::Button)
                            .aria_label(format!("Connection: {name}"))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .h(ROW)
                            .px_2()
                            .rounded(CORNER)
                            .hover(move |style| style.bg(colors.hover))
                            .on_click(|_, window, cx| {
                                window.dispatch_action(Box::new(ChooseConnection), cx);
                            })
                            .child(div().min_w_0().truncate().child(name))
                            .child(
                                svg()
                                    .path("icons/chevrons-up-down.svg")
                                    .flex_shrink_0()
                                    .size(px(14.))
                                    .text_color(colors.muted),
                            ),
                    )
                    .when(has_rows, |top| {
                        top.child(field(&self.filter, cx).aria_label("Filter tables"))
                    }),
            )
            .child(
                div()
                    .id("rows")
                    .test_support()
                    .key_context("SchemaRows")
                    .role(Role::Tree)
                    .aria_label("Schema")
                    .track_focus(&self.focus)
                    .flex_1()
                    .min_h_0()
                    .border_1()
                    .border_color(if focused { colors.accent } else { transparent_black() })
                    .on_action(cx.listener(|this, _: &Down, _, cx| this.step(1, cx)))
                    .on_action(cx.listener(|this, _: &Up, _, cx| this.step(-1, cx)))
                    .on_action(cx.listener(|this, _: &PageDown, _, cx| {
                        this.step(PAGE as isize, cx);
                    }))
                    .on_action(cx.listener(|this, _: &PageUp, _, cx| {
                        this.step(-(PAGE as isize), cx);
                    }))
                    .on_action(cx.listener(|this, _: &First, _, cx| this.select(0, cx)))
                    .on_action(cx.listener(|this, _: &Last, _, cx| this.select(usize::MAX, cx)))
                    .on_action(cx.listener(Self::move_in))
                    .on_action(cx.listener(Self::move_out))
                    .on_action(cx.listener(|this, _: &Toggle, _, cx| {
                        if let Some(ix) = this.selected {
                            this.toggle(ix, cx);
                        }
                    }))
                    .on_action(cx.listener(|this, _: &ShowDetails, _, cx| this.show_details(cx)))
                    .on_action(cx.listener(Self::copy_name))
                    .child(match nothing {
                        Some((text, buttons)) => empty_state(text, buttons, cx).into_any_element(),
                        None => uniform_list(
                            "schema-rows",
                            self.rows.list.len(),
                            cx.processor(|this, range, window, cx| {
                                this.draw_rows(range, window, cx)
                            }),
                        )
                        .track_scroll(&self.scroll)
                        .size_full()
                        .into_any_element(),
                    }),
            )
    }
}

/// Every table and view, for Go to Table: those of the current schema first.
pub fn relations(catalog: &CatalogSnapshot, current: Option<&str>) -> Vec<(String, ObjectName)> {
    let mut schemas: Vec<_> = catalog.schemas().collect();
    schemas.sort_by_key(|schema| Some(schema.name()) != current);
    let relations = schemas.into_iter().flat_map(|schema| {
        let objects = schema.objects().filter(|object| object.kind().is_relation());
        objects.map(move |object| (schema.name().to_owned(), name_of(object)))
    });
    relations.collect()
}
