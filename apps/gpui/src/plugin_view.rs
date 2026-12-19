use crate::{
    openui_view::{parse_openui_block, render_openui_doc},
    theme::BeepPalette,
};
use anyhow::{Result, ensure};
use beep_plugins::{
    Action, Handler, Host, Instance, InstanceBatch, InstanceKey, MAX_PLUGIN_BYTES, Manifest, Node,
    Origin, Placement, PluginId, PluginState, PluginStatus, Policy, Preview, SlotContext, Topic,
    UiEvent, ViewContext, check_tree,
};
use gpui_kit::component::{
    input::{Input, InputEvent, InputState},
    scroll::ScrollableElement as _,
};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    PathPromptOptions, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
    div, px,
};
use std::{
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
};
use tempfile::TempDir;
use tokio::sync::mpsc;

struct Changes(mpsc::Sender<()>);
impl Handler for Changes {
    fn shown(&self, _: &[Placement]) {
        let _ = self.0.try_send(());
    }
    fn wanted(&self, _: &[Topic]) {}
    fn status_changed(&self, _: &[PluginStatus]) {
        let _ = self.0.try_send(());
    }
}

struct Staged {
    folder: TempDir,
    preview: Preview,
}
impl Staged {
    fn prepare(host: &Host, source: &Path) -> Result<Self> {
        let source = source.canonicalize()?;
        ensure!(
            !host.dir().starts_with(&source),
            "Choose a plugin folder outside the installation directory."
        );
        let manifest = Manifest::load(&source)?;
        let folder = tempfile::Builder::new()
            .prefix(".stage-")
            .tempdir_in(host.dir())?;
        let plugin = folder.path().join(manifest.id.to_string());
        let mut left = MAX_PLUGIN_BYTES;
        let mut folders = vec![(source.clone(), plugin.clone())];
        while let Some((from, to)) = folders.pop() {
            fs::create_dir(&to)?;
            for entry in fs::read_dir(&from)? {
                let entry = entry?;
                if entry.file_name() == ".git" {
                    continue;
                }
                let target = to.join(entry.file_name());
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    folders.push((entry.path(), target));
                    continue;
                }
                ensure!(
                    kind.is_file(),
                    "Choose a plugin without links or special files."
                );
                let size = entry.metadata()?.len();
                ensure!(size <= left, "Plugin is too large.");
                let copied = fs::copy(entry.path(), target)?;
                ensure!(copied == size, "Plugin changed while copying.");
                left -= copied;
            }
        }
        check_tree(&plugin, MAX_PLUGIN_BYTES)?;
        let preview = host.preview_install(&plugin, &Origin::Local)?;
        Ok(Self { folder, preview })
    }
    fn install(self, host: &Host) -> Result<()> {
        let path = self.folder.path().join(self.preview.id.to_string());
        ensure!(
            host.preview_install(&path, &Origin::Local)? == self.preview,
            "Plugin permissions changed. Review again."
        );
        host.install(&path, Origin::Local)?;
        Ok(())
    }
}

enum Confirm {
    Install(Box<Staged>),
    Allow(Box<Preview>),
    Remove(PluginId),
}
enum Change {
    Confirm(Confirm),
    Enable(PluginId, bool),
    Review(PluginId),
}

pub(crate) struct PluginView {
    host: Option<Arc<Host>>,
    busy: bool,
    notice: String,
    confirm: Option<Confirm>,
    active: Option<(PluginId, InstanceKey)>,
}
impl PluginView {
    pub(crate) fn new(dir: PathBuf, cx: &mut Context<Self>) -> Self {
        let (tx, mut rx) = mpsc::channel(1);
        let load = cx
            .background_executor()
            .spawn(async move { Host::start(dir, Changes(tx), Policy::Managed, &[]) });
        cx.spawn(async move |weak, cx| {
            let result = load.await;
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                match result {
                    Ok(host) => {
                        host.set_visible("plugins", true);
                        this.host = Some(Arc::new(host));
                    }
                    Err(error) => this.notice = error.to_string(),
                }
                cx.notify();
            });
            while rx.recv().await.is_some() {
                if weak.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        Self {
            host: None,
            busy: true,
            notice: String::new(),
            confirm: None,
            active: None,
        }
    }
    fn pick(&mut self, cx: &mut Context<Self>) {
        let Some(host) = self.host.clone() else {
            return;
        };
        let select = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Review plugin".into()),
        });
        let executor = cx.background_executor().clone();
        self.busy = true;
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let result: Result<Option<Staged>> = async {
                let Some(path) = select.await??.and_then(|mut paths| paths.pop()) else {
                    return Ok(None);
                };
                executor
                    .spawn(async move { Staged::prepare(&host, &path) })
                    .await
                    .map(Some)
            }
            .await;
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                this.notice.clear();
                match result {
                    Ok(stage) => this.confirm = stage.map(|s| Confirm::Install(Box::new(s))),
                    Err(e) => this.notice = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn change(&mut self, change: Change, cx: &mut Context<Self>) {
        let Some(host) = self.host.clone() else {
            return;
        };
        self.busy = true;
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            match change {
                Change::Confirm(Confirm::Install(stage)) => stage.install(&host)?,
                Change::Confirm(Confirm::Remove(id)) => host.remove(&id)?,
                Change::Confirm(Confirm::Allow(preview)) => {
                    ensure!(
                        host.preview_allow(&preview.id)? == *preview,
                        "Permissions changed. Review again."
                    );
                    host.approve(&preview.id)?;
                }
                Change::Enable(id, value) => host.set_enabled(&id, value)?,
                Change::Review(id) => {
                    return Ok(Some(Confirm::Allow(Box::new(host.preview_allow(&id)?))));
                }
            }
            Ok::<_, anyhow::Error>(None)
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                this.busy = false;
                this.notice.clear();
                match result {
                    Ok(next) => this.confirm = next,
                    Err(e) => this.notice = e.to_string(),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn open(&mut self, plugin: PluginId, view: String, cx: &mut Context<Self>) {
        let Some(host) = &self.host else { return };
        let result: Result<InstanceKey> = (|| {
            let key = InstanceKey::try_from(format!("{plugin}:{view}"))?;
            let instance = Instance {
                key: key.clone(),
                context: SlotContext::View(ViewContext {
                    plugin: plugin.to_string(),
                    view,
                }),
            };
            host.set_instances(InstanceBatch {
                reset: true,
                shown: vec![instance],
                gone: vec![],
            })?;
            Ok(key)
        })();
        match result {
            Ok(key) => {
                self.active = Some((plugin, key));
                self.notice.clear();
            }
            Err(e) => self.notice = e.to_string(),
        }
        cx.notify();
    }
}

impl Render for PluginView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = BeepPalette::current(cx);
        let mut root = div()
            .id("plugin-list")
            .h(px(420.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .text_size(px(13.))
            .overflow_y_scrollbar();
        if self.busy {
            return root.child("Loading plugins…");
        }
        if !self.notice.is_empty() {
            root = root.child(self.notice.clone());
        }
        let Some(host) = &self.host else { return root };
        if let Some(action) = &self.confirm {
            let (label, preview) = match action {
                Confirm::Remove(id) => {
                    root = root.child(format!("Remove {id} from this desktop?"));
                    ("Remove", None)
                }
                Confirm::Allow(p) => ("Allow and enable", Some(p.as_ref())),
                Confirm::Install(stage) => ("Install and allow", Some(&stage.preview)),
            };
            if let Some(p) = preview {
                root = root
                    .child(format!("{} ({}) · {}", p.name, p.id, p.version))
                    .child(p.description.clone())
                    .child("Only continue if you trust this plugin.");
                for permission in &p.permissions {
                    root = root.child(format!("Permission · {permission}"));
                }
                for domain in &p.net {
                    root = root.child(format!("Network · {domain}"));
                }
            }
            return root
                .child(
                    div()
                        .id("confirm-plugin")
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child(label)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(action) = this.confirm.take() {
                                this.change(Change::Confirm(action), cx);
                            }
                        })),
                )
                .child(
                    div()
                        .id("cancel-plugin")
                        .cursor_pointer()
                        .child("Cancel")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.confirm = None;
                            cx.notify();
                        })),
                );
        }
        if let Some((id, key)) = &self.active {
            root = root.child(
                div()
                    .id("plugin-back")
                    .cursor_pointer()
                    .text_color(palette.accent)
                    .child("Back to plugins")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(host) = &this.host {
                            let _ = host.set_instances(InstanceBatch {
                                reset: true,
                                ..Default::default()
                            });
                        }
                        this.active = None;
                        cx.notify();
                    })),
            );
            let mut shown = false;
            for (index, p) in host.placements().into_iter().enumerate() {
                if &p.plugin == id && &p.instance == key {
                    shown = true;
                    root = root.child(render_node(
                        &p.node,
                        host,
                        id,
                        format!("{id}-{}-{index}", String::from(key.clone())),
                        &palette,
                        window,
                        cx,
                    ));
                }
            }
            if !shown {
                root = root.child("No content in this view.");
            }
            return root;
        }
        root = root.child(
            div()
                .id("review-plugin")
                .cursor_pointer()
                .text_color(palette.accent)
                .child("Install from folder")
                .on_click(cx.listener(|this, _, _, cx| this.pick(cx))),
        );
        for (idx, status) in host.status().into_iter().enumerate() {
            let id = status.id.clone();
            let mut row = div()
                .flex()
                .gap(px(12.))
                .child(div().flex_1().child(format!(
                    "{} · {} · {}",
                    status.info.name, status.info.version, status.state
                )));
            if matches!(status.state, PluginState::NeedsApproval { .. }) {
                row = row.child(
                    div()
                        .id(("allow", idx))
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child("Review")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change(Change::Review(id.clone()), cx)
                        })),
                );
            } else {
                let enabled = status.info.enabled;
                row = row.child(
                    div()
                        .id(("enable", idx))
                        .cursor_pointer()
                        .text_color(palette.accent)
                        .child(if enabled { "Disable" } else { "Enable" })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.change(Change::Enable(id.clone(), !enabled), cx)
                        })),
                );
            }
            if status.info.source != Origin::Builtin {
                let remove = status.id.clone();
                row = row.child(
                    div()
                        .id(("remove", idx))
                        .cursor_pointer()
                        .text_color(palette.err)
                        .child("Remove")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.confirm = Some(Confirm::Remove(remove.clone()));
                            cx.notify();
                        })),
                );
            }
            root = root.child(row);
            if status.info.enabled && !matches!(status.state, PluginState::NeedsApproval { .. }) {
                for view in status.info.views {
                    let plugin = status.id.clone();
                    let view_id = view.id.to_string();
                    root = root.child(
                        div()
                            .id(SharedString::from(format!("view-{plugin}-{view_id}")))
                            .cursor_pointer()
                            .text_color(palette.accent)
                            .child(view.title)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open(plugin.clone(), view_id.clone(), cx)
                            })),
                    );
                }
            }
        }
        root
    }
}

fn render_node(
    node: &Node,
    host: &Arc<Host>,
    id: &PluginId,
    key: String,
    palette: &BeepPalette,
    window: &mut Window,
    cx: &mut Context<PluginView>,
) -> AnyElement {
    let plugin = id.clone();
    let runtime = host.clone();
    let emit = move |callback, action| {
        let _ = runtime.event(UiEvent {
            plugin: plugin.clone(),
            id: callback,
            action,
        });
    };
    match node {
        Node::Text { text, .. } => div().child(text.clone()).into_any_element(),
        Node::Row { children, gap } => {
            let mut row = div().flex().gap(px(f32::from(*gap)));
            for (index, child) in children.iter().enumerate() {
                row = row.child(render_node(
                    child,
                    host,
                    id,
                    format!("{key}-{index}"),
                    palette,
                    window,
                    cx,
                ));
            }
            row.into_any_element()
        }
        Node::Button {
            label, on_press, ..
        } => {
            let callback = *on_press;
            div()
                .id(SharedString::from(key))
                .cursor_pointer()
                .text_color(palette.accent)
                .child(label.clone())
                .on_click(move |_, _, _| emit(callback, Action::Press))
                .into_any_element()
        }
        Node::Toggle {
            label,
            value,
            on_change,
        } => {
            let callback = *on_change;
            let next = !*value;
            div()
                .id(SharedString::from(key))
                .cursor_pointer()
                .child(format!("{} · {}", label, if *value { "On" } else { "Off" }))
                .on_click(move |_, _, _| emit(callback, Action::Toggle { value: next }))
                .into_any_element()
        }
        Node::OpenUi { source, on_action } => {
            let callback = *on_action;
            match parse_openui_block(source) {
                Ok(doc) => render_openui_doc(
                    &doc,
                    palette,
                    Rc::new(move |action, _, _| {
                        if let Some(callback) = callback {
                            emit(callback, Action::Text { value: action.id });
                        }
                    }),
                ),
                Err(e) => div().child(e).into_any_element(),
            }
        }
        Node::Input {
            label,
            value,
            placeholder,
            on_change,
            on_submit,
        } => {
            let change = *on_change;
            let submit = *on_submit;
            let callbacks = window.use_keyed_state(
                SharedString::from(format!("plugin-callbacks-{key}")),
                cx,
                |_, _| (change, submit),
            );
            callbacks.update(cx, |v, _| *v = (change, submit));
            let field = window.use_keyed_state(
                SharedString::from(format!("plugin-input-{key}")),
                cx,
                |window, cx| {
                    cx.subscribe_self(move |input: &mut InputState, event: &InputEvent, cx| {
                        let (change, submit) = *callbacks.read(cx);
                        let callback = match event {
                            InputEvent::Change => change,
                            InputEvent::PressEnter { .. } => submit,
                            _ => None,
                        };
                        if let Some(callback) = callback {
                            emit(
                                callback,
                                Action::Text {
                                    value: input.value().to_string(),
                                },
                            );
                        }
                    })
                    .detach();
                    InputState::new(window, cx)
                        .placeholder(placeholder.clone())
                        .default_value(value.clone())
                },
            );
            div()
                .flex()
                .flex_col()
                .child(label.clone())
                .child(Input::new(&field))
                .into_any_element()
        }
        Node::Image {
            asset,
            width,
            height,
            ..
        } => plugin_image(host, asset, *width, *height),
        Node::Sprite {
            frames,
            rest,
            width,
            height,
            motions,
            reactions,
            play,
            ..
        } => {
            use beep_plugins::Repeat;
            use gpui_kit::{Animation, AnimationExt as _, img};
            let still = || {
                frames.get(usize::from(*rest)).map_or_else(
                    || div().into_any_element(),
                    |asset| plugin_image(host, asset, *width, *height),
                )
            };
            if cx.reduce_motion() || crate::status::still_animations_enabled() {
                return still();
            }
            let (steps, repeat, sequence) = if let Some(play) = play
                && let Some(steps) = reactions.get(&play.name)
            {
                (steps.clone(), Repeat::Once, play.id)
            } else if let Some(motion) = motions.first() {
                (motion.steps.clone(), motion.repeat, 0)
            } else {
                return still();
            };
            let delay = match repeat {
                Repeat::Every { min_ms, max_ms } => u64::from(min_ms.midpoint(max_ms)),
                _ => 0,
            };
            let duration = delay + steps.iter().map(|s| u64::from(s.ms)).sum::<u64>();
            if duration == 0 {
                return still();
            }
            let mut animation =
                Animation::new(std::time::Duration::from_millis(duration)).with_max_fps(30.);
            if repeat != Repeat::Once {
                animation = animation.repeat();
            }
            let images: Vec<_> = frames
                .iter()
                .map(|asset| asset_image(host, asset))
                .collect();
            let rest = *rest;
            div()
                .w(px(f32::from(*width)))
                .h(px(f32::from(*height)))
                .with_animation(
                    SharedString::from(format!("plugin-sprite-{key}-{sequence}")),
                    animation,
                    move |frame, progress| {
                        let elapsed = (progress * duration as f32) as u64;
                        let index = elapsed
                            .checked_sub(delay)
                            .map_or(rest, |time| sprite_frame(&steps, rest, time));
                        if let Some(Some(image)) = images.get(usize::from(index)) {
                            frame.child(img(image.clone()).size_full())
                        } else {
                            frame
                        }
                    },
                )
                .into_any_element()
        }
    }
}

fn plugin_image(
    host: &Host,
    reference: &beep_plugins::AssetRef,
    width: u16,
    height: u16,
) -> AnyElement {
    let Some(image) = asset_image(host, reference) else {
        return div().into_any_element();
    };
    gpui_kit::img(image)
        .w(px(f32::from(width)))
        .h(px(f32::from(height)))
        .into_any_element()
}

fn sprite_frame(steps: &[beep_plugins::Step], rest: u16, mut elapsed: u64) -> u16 {
    for step in steps {
        if elapsed < u64::from(step.ms) {
            return step.frame;
        }
        elapsed -= u64::from(step.ms);
    }
    rest
}

fn asset_image(host: &Host, reference: &beep_plugins::AssetRef) -> Option<Arc<gpui_kit::Image>> {
    use gpui_kit::{Image, ImageFormat};
    let asset = host.asset(&reference.hash)?;
    let format = match reference.mime.essence_str() {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::Webp,
        "image/gif" => ImageFormat::Gif,
        "image/svg+xml" => ImageFormat::Svg,
        _ => return None,
    };
    Some(Arc::new(Image::from_bytes(format, asset.bytes().to_vec())))
}

#[cfg(test)]
#[path = "tests/plugin_view.rs"]
mod tests;
