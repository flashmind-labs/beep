//! Native workspace windows share one running node and keep their own navigation.
use super::{LiveWindowSlot, TitlebarOptions, WindowBackgroundAppearance, WindowOptions};
use beep_controller::{
    AppEvent, ControllerHandle,
    events::{FnSink, SharedSink},
};
use beep_gpui::{
    platform::{
        SavedWindowBounds, send_notification,
        window_state::{SavedWorkspace, WindowTarget},
    },
    workspace::{BeepWorkspace, DesktopPreferences, WorkspaceWindowEvent},
};
use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, PromptLevel, Window, point, px};
use std::{cell::RefCell, rc::Rc, sync::Arc};
use tokio::sync::mpsc;

#[cfg(target_os = "macos")]
fn window_space(window: &gpui_kit::Window, restore: Option<uuid::Uuid>) -> Option<uuid::Uuid> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;
    unsafe extern "C" {
        fn beep_view_space(view: *mut c_void, bytes: *mut u8) -> bool;
        fn beep_place_view(view: *mut c_void, bytes: *const u8);
    }
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw()
    else {
        return None;
    };
    let mut bytes = [0; 16];
    // SAFETY: GPUI keeps the NSView alive on the UI thread throughout these synchronous calls.
    // Both UUID buffers contain exactly 16 bytes.
    unsafe {
        if let Some(space) = restore {
            beep_place_view(handle.ns_view.as_ptr(), space.as_bytes().as_ptr());
            return None;
        }
        beep_view_space(handle.ns_view.as_ptr(), bytes.as_mut_ptr())
            .then(|| uuid::Uuid::from_bytes(bytes))
    }
}

type Bus = mpsc::UnboundedSender<(usize, AppEvent)>;
pub(super) type Manager = Rc<RefCell<Windows>>;
type OpenWindow = (AnyWindowHandle, Entity<BeepWorkspace>);

pub(super) fn sink(bus: Bus, id: usize) -> SharedSink {
    Arc::new(FnSink(move |event| {
        let _ = bus.send((id, event));
    }))
}

struct Slot {
    id: usize,
    saved: SavedWorkspace,
    controller: ControllerHandle,
    events: mpsc::UnboundedSender<AppEvent>,
    open: Option<OpenWindow>,
}

pub(super) struct Windows {
    root: ControllerHandle,
    live: LiveWindowSlot,
    bus: Bus,
    next: usize,
    restore: bool,
    slots: Vec<Slot>,
}

impl Windows {
    fn save(&self) {
        if !self.restore {
            return;
        }
        let windows = self
            .slots
            .iter()
            .map(|slot| slot.saved.clone())
            .collect::<Vec<_>>();
        if let Err(error) = SavedWorkspace::save_all(self.root.paths().root(), &windows) {
            tracing::warn!("Could not save open windows: {error}");
        }
    }
    fn dispatch(&self, id: usize, event: AppEvent) {
        if let AppEvent::Notify { title, body, agent } = &event {
            let root = self.root.paths().root();
            if (!agent || DesktopPreferences::load(root).notifications)
                && let Err(error) = send_notification(title, body)
            {
                tracing::warn!("Could not show a notification: {error:#}");
            }
            return;
        }

        let source = if id == 0 {
            &self.root
        } else if let Some(slot) = self.slots.iter().find(|slot| slot.id == id) {
            &slot.controller
        } else {
            return;
        };
        if id != 0 && !self.slots.iter().any(|slot| slot.id == 0) {
            self.root.receive_window_event(source, &event);
        }
        for slot in &self.slots {
            if slot.controller.receive_window_event(source, &event) {
                let _ = slot.events.send(event.clone());
            }
        }
    }
    fn remove(&mut self, id: usize) {
        self.slots.retain(|slot| slot.id != id);
        *self.live.borrow_mut() = self.slots.iter().find_map(|slot| slot.open.clone());
        self.save();
    }
}

pub(super) fn start(
    root: ControllerHandle,
    bus: Bus,
    mut rx: mpsc::UnboundedReceiver<(usize, AppEvent)>,
    restore: bool,
    cx: &mut App,
) -> (LiveWindowSlot, Manager) {
    let live = Rc::new(RefCell::new(None));
    let saved = SavedWorkspace::restore(root.paths().root(), restore);
    let manager = Rc::new(RefCell::new(Windows {
        root,
        bus,
        next: 1,
        restore,
        slots: vec![],
        live: live.clone(),
    }));
    for window in saved {
        open(&manager, window, cx);
    }
    // A window can change Spaces without moving or resizing. Capture every
    // open window before GPUI tears down its native handles.
    let quitting = manager.clone();
    cx.on_app_quit(move |cx| {
        if quitting.borrow().restore {
            let handles = quitting
                .borrow()
                .slots
                .iter()
                .filter_map(|slot| slot.open.clone().map(|open| (slot.id, open)))
                .collect::<Vec<_>>();
            for (id, (handle, workspace)) in handles {
                // Capture the final selection even if its change notification is queued.
                let target = workspace.read(cx).window_target();
                #[cfg(target_os = "macos")]
                let space = handle
                    .update(cx, |_, window, _| window_space(window, None))
                    .ok()
                    .flatten();
                let placement = handle
                    .update(cx, |_, window, _| {
                        (
                            SavedWindowBounds::from_gpui(window.window_bounds()),
                            window.native_window_state(),
                        )
                    })
                    .ok();
                if let Some(slot) = quitting
                    .borrow_mut()
                    .slots
                    .iter_mut()
                    .find(|slot| slot.id == id)
                {
                    slot.saved.project = workspace.read(cx).window_project();
                    slot.saved.target = target;
                    #[cfg(target_os = "macos")]
                    {
                        slot.saved.space = space;
                    }
                    if let Some((bounds, archive)) = placement {
                        slot.saved.bounds = Some(bounds);
                        if archive.is_some() {
                            slot.saved.native_state = archive;
                        }
                    }
                }
            }
            quitting.borrow().save();
        }
        std::future::ready(())
    })
    .detach();
    let closed = manager.clone();
    cx.on_window_closed(move |cx, window| {
        let mut state = closed.borrow_mut();
        let id = state
            .slots
            .iter()
            .find(|slot| {
                slot.open
                    .as_ref()
                    .is_some_and(|(handle, _)| handle.window_id() == window)
            })
            .map(|slot| slot.id);
        if let Some(id) = id {
            state.remove(id);
            if state.slots.is_empty() {
                cx.quit();
            }
        }
    })
    .detach();
    let events = manager.clone();
    cx.spawn(async move |cx| {
        while let Some((id, event)) = rx.recv().await {
            cx.update(|_| events.borrow().dispatch(id, event));
        }
    })
    .detach();
    (live, manager)
}

/// Closes the window with focus, after a question when that loses edits to a file.
pub(super) fn close_active(manager: &Manager, cx: &mut App) {
    let Some(active) = cx.active_window() else {
        return;
    };
    let workspace = manager
        .borrow()
        .slots
        .iter()
        .filter_map(|slot| slot.open.as_ref())
        .find(|(handle, _)| *handle == active)
        .map(|(_, workspace)| workspace.clone());

    let _ = active.update(cx, |_, window, cx| {
        if workspace.is_none_or(|workspace| may_close(&workspace, window, cx)) {
            window.remove_window();
        }
    });
}

/// Whether the window can close now. When that loses edits it asks, and closes on the answer.
fn may_close(workspace: &Entity<BeepWorkspace>, window: &mut Window, cx: &mut App) -> bool {
    if !workspace.read(cx).has_unsaved_edits(cx) {
        return true;
    }

    let reply = ask_to_lose_edits("Close window", window, cx);
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        if reply.await {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    })
    .detach();
    false
}

/// Quits, after a question when a window has edits to a file.
pub(super) fn quit(manager: &Manager, cx: &mut App) {
    let unsaved = manager
        .borrow()
        .slots
        .iter()
        .filter_map(|slot| slot.open.clone())
        .find(|(_, workspace)| workspace.read(cx).has_unsaved_edits(cx));
    let Some((handle, _)) = unsaved else {
        cx.quit();
        return;
    };

    let asked = handle.update(cx, |_, window, cx| {
        window.activate_window();
        ask_to_lose_edits("Quit", window, cx)
    });
    cx.spawn(async move |cx| {
        let Ok(reply) = asked else {
            cx.update(|cx| cx.quit());
            return;
        };
        if reply.await {
            cx.update(|cx| cx.quit());
        }
    })
    .detach();
}

/// Whether the user goes on with `action`.
fn ask_to_lose_edits(
    action: &'static str,
    window: &mut Window,
    cx: &mut App,
) -> impl Future<Output = bool> + use<> {
    let reply = window.prompt(
        PromptLevel::Warning,
        "A file has edits you did not save.",
        Some("They are lost when you go on."),
        &["Cancel", action],
        cx,
    );
    async move { matches!(reply.await, Ok(1)) }
}

fn open(manager: &Manager, mut saved: SavedWorkspace, cx: &mut App) {
    let (events, rx) = mpsc::unbounded_channel();
    let (id, controller, options) = {
        let mut state = manager.borrow_mut();
        let id = if saved.main {
            0
        } else {
            let id = state.next;
            state.next += 1;
            id
        };
        let controller = if saved.main {
            state.root.clone()
        } else {
            state.root.new_window(sink(state.bus.clone(), id))
        };
        let bounds = *saved.bounds.get_or_insert_with(|| {
            let mut bounds = SavedWindowBounds::from_gpui(SavedWindowBounds::load_gpui_bounds(
                state.root.paths().root(),
                cx,
            ));
            if !state.slots.is_empty() {
                let offset = 28. * (state.slots.len() % 8) as f32;
                bounds.x += offset;
                bounds.y += offset;
                bounds.maximized = false;
            }
            bounds
        });
        let title = match &saved.target {
            WindowTarget::Project(name) => format!("Beep - {name}"),
            WindowTarget::Session { .. } => "Beep - Conversation".into(),
            WindowTarget::Home => "Beep".into(),
        };
        let options = WindowOptions {
            window_bounds: Some(bounds.to_gpui(cx)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(14.), px(12.))),
            }),
            window_background: WindowBackgroundAppearance::Opaque,
            ..WindowOptions::default()
        };
        state.slots.push(Slot {
            id,
            saved: saved.clone(),
            controller: controller.clone(),
            events,
            open: None,
        });
        (id, controller, options)
    };
    let state = manager.clone();
    let task = gpui_kit::open_window(options, cx, move |window, cx| {
        if let Some(archive) = saved.native_state.as_deref() {
            window.restore_native_window_state(archive);
        }
        #[cfg(target_os = "macos")]
        if saved.space.is_some() {
            window_space(window, saved.space);
        }
        let workspace = cx.new(|cx| {
            let mut ws = BeepWorkspace::new(controller, rx, window, cx);
            ws.set_detached(!saved.main);
            ws.restore_window(saved.target, cx);
            ws
        });
        let closing = workspace.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            closing
                .upgrade()
                .is_none_or(|workspace| may_close(&workspace, window, cx))
        });
        let manager = state.clone();
        cx.subscribe(
            &workspace,
            move |_, event: &WorkspaceWindowEvent, cx| match event {
                WorkspaceWindowEvent::Open(target) => {
                    let existing = {
                        let state = manager.borrow();
                        state
                            .slots
                            .iter()
                            .find(|slot| {
                                slot.id != id
                                    && !slot.saved.main
                                    && &slot.saved.target == target
                                    && *target != WindowTarget::Home
                            })
                            .map(|slot| slot.open.as_ref().map(|(handle, _)| *handle))
                    };
                    match existing {
                        Some(Some(handle)) => {
                            let _ = handle.update(cx, |_, window, _| window.activate_window());
                        }
                        Some(None) => (),
                        None => open(
                            &manager,
                            SavedWorkspace {
                                target: target.clone(),
                                ..Default::default()
                            },
                            cx,
                        ),
                    }
                }
                WorkspaceWindowEvent::Bounds(bounds) => {
                    let mut state = manager.borrow_mut();
                    if let Some(slot) = state.slots.iter_mut().find(|slot| slot.id == id)
                        && slot.saved.bounds != Some(*bounds)
                    {
                        slot.saved.bounds = Some(*bounds);
                        state.save();
                    }
                }
                WorkspaceWindowEvent::Preferences => {
                    let others: Vec<_> = manager
                        .borrow()
                        .slots
                        .iter()
                        .filter(|slot| slot.id != id)
                        .filter_map(|slot| slot.open.clone())
                        .collect();
                    for (_, ws) in others {
                        ws.update(cx, |ws, cx| ws.reload_preferences(cx));
                    }
                }
                WorkspaceWindowEvent::Restore(enabled) => {
                    let mut state = manager.borrow_mut();
                    state.restore = *enabled;
                    for slot in &state.slots {
                        if slot.id != id
                            && let Some((_, ws)) = &slot.open
                        {
                            ws.update(cx, |ws, cx| ws.set_restore_windows(*enabled, cx));
                        }
                    }
                    state.save();
                }
            },
        )
        .detach();
        cx.observe(&workspace, move |workspace, cx| {
            let target = workspace.read(cx).window_target();
            let mut state = state.borrow_mut();
            if let Some(slot) = state.slots.iter_mut().find(|slot| slot.id == id)
                && slot.saved.target != target
            {
                slot.saved.target = target;
                state.save();
            }
        })
        .detach();
        workspace
    });
    let manager = manager.clone();
    cx.spawn(async move |cx| {
        let result = task.await;
        cx.update(|cx| {
            let mut state = manager.borrow_mut();
            match result {
                Ok(handles) => {
                    if let Some(slot) = state.slots.iter_mut().find(|slot| slot.id == id) {
                        slot.open = Some(handles.clone());
                    }
                    if id == 0 || state.live.borrow().is_none() {
                        *state.live.borrow_mut() = Some(handles);
                    }
                    state.save();
                }
                Err(error) => {
                    tracing::error!("Failed to open workspace: {error:#}");
                    state.remove(id);
                    if state.slots.is_empty() {
                        cx.quit()
                    }
                }
            }
        });
    })
    .detach();
}
