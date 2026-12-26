//! Goes to what the name at the cursor stands for (DEF-1).

use raptor_app::Definition;

use super::*;

impl Workspace {
    pub(super) fn go_to_definition(
        &mut self,
        _: &GoToDefinition,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.editor(cx) else { return };
        let asked = editor.read(cx);
        let (profile, current_schema) = asked.source();
        let (version, cursor) = (asked.version(), asked.cursor(cx));
        let command = Command::Define {
            profile: profile.clone(),
            current_schema,
            text: asked.text(cx),
            cursor,
        };
        let (this, handle) = (cx.weak_entity(), window.window_handle());
        Backend::send(cx, command, move |event, cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = this.update(cx, |this, cx| match event {
                    EventKind::Defined(found) => {
                        // The user went on in the meantime.
                        let now = editor.read(cx);
                        let current = this.editor(cx).as_ref() == Some(&editor)
                            && (now.version(), now.cursor(cx)) == (version, cursor)
                            && this.sheet.is_none()
                            && this.dialog.is_none()
                            && this.picker.is_none();
                        if current {
                            let found = found.map(|found| *found);
                            this.show_definition(found, profile.clone(), window, cx);
                        }
                    }
                    EventKind::Failed(error) => this.tell(error.to_string(), cx),
                    _ => {}
                });
            });
        });
    }

    fn show_definition(
        &mut self,
        found: Option<Definition>,
        profile: Option<ProfileId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match (found, profile) {
            (Some(Definition::Place(place)), _) => {
                self.focus_editor(window, cx);
                if let Some(editor) = self.editor(cx) {
                    editor.update(cx, |editor, cx| editor.select(place.start..place.start, cx));
                }
            }
            (Some(Definition::Object { schema, object, column }), Some(profile)) => {
                self.focus_editor(window, cx);
                let back = window.focused(cx);
                self.open_details((profile, schema, object, column), back, window, cx);
            }
            _ => self.tell("It is not certain what this name stands for.", cx),
        }
    }
}
