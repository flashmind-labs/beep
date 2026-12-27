use beep_controller::{ControllerHandle, MachineFolder};
use gpui_kit::component::{input::InputState, scroll::ScrollableElement as _};
use gpui_kit::{
    Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use std::collections::HashMap;

pub(crate) struct FolderPicker {
    controller: ControllerHandle,
    machine: String,
    input: Entity<InputState>,
    path: String,
    cache: HashMap<String, MachineFolder>,
    loading: bool,
    error: Option<String>,
}
impl FolderPicker {
    pub(crate) fn new(
        controller: ControllerHandle,
        machine: String,
        input: Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> Self {
        let path = input.read(cx).value().trim().to_owned();
        let mut view = Self {
            controller,
            machine,
            input,
            path: String::new(),
            cache: HashMap::new(),
            loading: false,
            error: None,
        };
        view.open(path, cx);
        view
    }
    fn open(&mut self, path: String, cx: &mut Context<Self>) {
        self.path = path.clone();
        self.loading = true;
        self.error = None;
        cx.notify();
        let rx = self
            .controller
            .browse_project_folders(self.machine.clone(), path.clone());
        cx.spawn(async move |weak, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Folder request interrupted")));
            let _ = weak.update(cx, |this, cx| {
                if this.path != path {
                    return;
                }
                this.loading = false;
                match result {
                    Ok(rows) => {
                        if let Some(first) = rows.first() {
                            this.path = first.path.clone();
                        }
                        this.cache.clear();
                        for row in rows {
                            this.cache.insert(row.path.clone(), row);
                        }
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }
}
impl Render for FolderPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("machine-folders")
            .max_h(px(180.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .overflow_y_scrollbar()
            .child(if self.path.is_empty() {
                "Home".to_owned()
            } else {
                self.path.clone()
            })
            .children(self.error.clone());
        if self.loading {
            list = list.child("Loading folders...")
        }
        let Some(folder) = self.cache.get(&self.path) else {
            return list;
        };
        if folder.exists {
            list = list.child(
                div()
                    .id("use-folder")
                    .cursor_pointer()
                    .child("Use this folder")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.input.update(cx, |input, cx| {
                            input.set_value(this.path.clone(), window, cx)
                        })
                    })),
            );
        }
        let parent = folder.parent.iter().map(|p| ("Parent folder", p.clone()));
        let children = folder.folders.iter().map(|name| {
            (
                name.as_str(),
                format!("{}/{}", folder.path.trim_end_matches('/'), name),
            )
        });
        for (i, (label, path)) in parent.chain(children).enumerate() {
            list = list.child(
                div()
                    .id(("browse-folder", i))
                    .cursor_pointer()
                    .child(label.to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| this.open(path.clone(), cx))),
            );
        }
        if folder.more > 0 {
            list = list.child(format!(
                "{} more folders. Enter a path to browse them.",
                folder.more
            ))
        }
        list
    }
}
