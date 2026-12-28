use std::sync::mpsc;

use serde_json::json;

use super::*;
use crate::ident::Permission;
use crate::install::Builtin;
use crate::instance::{ComposerContext, Instance, InstanceKey, InstanceRef, SlotContext};
use crate::managed::Origin;
use crate::net::Reach;
use crate::state::PluginState;
use crate::status::PluginStatus;
use crate::ui::Node;

const TIMEOUT: Duration = Duration::from_secs(30);

fn key(text: &str) -> InstanceKey {
    InstanceKey::try_from(text.to_owned()).unwrap()
}

fn composer_instance() -> Instance {
    Instance {
        key: key("composer"),
        context: SlotContext::Composer(ComposerContext {
            machine: "build-box".to_owned(),
            session: "s1".to_owned(),
        }),
    }
}

fn batch(shown: Vec<Instance>, gone: Vec<InstanceRef>) -> InstanceBatch {
    InstanceBatch {
        reset: false,
        shown,
        gone,
    }
}

fn write_plugin(dir: &std::path::Path, id: &str, text: &str) {
    let folder = dir.join(id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("beep-plugin.json"),
        format!(
            r#"{{ "id": "{id}", "name": "T", "version": "0.1.0", "permissions": ["ui.add"] }}"#
        ),
    )
    .unwrap();
    write_main(dir, id, text);
}

fn write_main(dir: &std::path::Path, id: &str, text: &str) {
    std::fs::write(
        dir.join(id).join("main.js"),
        format!(r#"beep.place({{ slot: "composer" }}, () => beep.text("{text}"));"#),
    )
    .unwrap();
}

/// A handler that forwards what the host shows to a channel.
struct Reports {
    shown: mpsc::Sender<Vec<Placement>>,
}

impl Handler for Reports {
    fn shown(&self, placements: &[Placement]) {
        let _ = self.shown.send(placements.to_vec());
    }

    fn wanted(&self, _topics: &[Topic]) {}
}

/// Waits for a change that satisfies `accept`.
fn wait_for(
    rx: &mpsc::Receiver<Vec<Placement>>,
    accept: impl Fn(&[Placement]) -> bool,
) -> Vec<Placement> {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let placements = rx.recv_timeout(left).expect("no matching change in time");
        if accept(&placements) {
            return placements;
        }
    }
}

fn texts(placements: &[Placement]) -> Vec<String> {
    placements
        .iter()
        .filter_map(|placement| match &placement.node {
            Node::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

fn start_with(dir: &std::path::Path, policy: Policy) -> (Host, mpsc::Receiver<Vec<Placement>>) {
    start_with_builtins(dir, policy, &[])
}

fn start_with_builtins(
    dir: &std::path::Path,
    policy: Policy,
    builtins: &[Builtin],
) -> (Host, mpsc::Receiver<Vec<Placement>>) {
    let (shown, shown_rx) = mpsc::channel();
    let host = Host::start(
        dir.to_path_buf(),
        Reports { shown },
        policy,
        builtins,
        Reach::Any,
    )
    .unwrap();
    host.set_visible("test", true);
    host.set_instances("test", batch(vec![composer_instance()], vec![]))
        .unwrap();

    (host, shown_rx)
}

fn status_of(host: &Host, id: &str) -> Option<PluginStatus> {
    let id: PluginId = id.parse().unwrap();

    host.status().into_iter().find(|status| status.id == id)
}

fn plugin_id(id: &str) -> PluginId {
    id.parse().unwrap()
}

#[test]
fn a_plugin_that_gains_a_permission_stops_until_allowed() {
    let root = tempfile::tempdir().unwrap();
    write_plugin(root.path(), "cat-one", "meow");
    let (host, rx) = start_with(root.path(), Policy::Managed);
    host.approve(&plugin_id("cat-one")).unwrap();
    wait_for(&rx, |p| !p.is_empty());

    std::fs::write(
        root.path().join("cat-one/beep-plugin.json"),
        r#"{ "id": "cat-one", "name": "T", "version": "0.2.0",
             "permissions": ["ui.add", "sessions.read"] }"#,
    )
    .unwrap();
    host.set_enabled(&plugin_id("cat-one"), true).unwrap();

    assert_eq!(
        status_of(&host, "cat-one").unwrap().state,
        PluginState::NeedsApproval {
            missing: vec![Permission::SessionsRead]
        }
    );
    wait_for(&rx, <[Placement]>::is_empty);

    let shown = host.preview_allow(&plugin_id("cat-one")).unwrap();
    assert_eq!(shown.added, [Permission::SessionsRead]);
    host.approve(&plugin_id("cat-one")).unwrap();
    assert_eq!(
        status_of(&host, "cat-one").unwrap().state,
        PluginState::Running
    );
}

const BUILTIN_V1: &[(&str, &[u8])] = &[
    (
        "beep-plugin.json",
        br#"{ "id": "own-cat", "name": "Own", "version": "1.0.0", "permissions": ["ui.add"] }"#,
    ),
    (
        "main.js",
        br#"beep.place({ slot: "composer" }, () => beep.text("one"));"#,
    ),
    ("art/frame.png", b"png"),
];

fn own_cat(files: &'static [(&'static str, &'static [u8])]) -> [Builtin; 1] {
    [Builtin {
        id: plugin_id("own-cat"),
        files,
    }]
}

#[test]
fn a_plugin_with_a_built_in_id_cannot_be_installed() {
    let root = tempfile::tempdir().unwrap();
    let (host, _rx) = start_with_builtins(root.path(), Policy::Managed, &own_cat(BUILTIN_V1));
    write_plugin(root.path(), ".stage-one", "meow");
    std::fs::write(
        root.path().join(".stage-one/beep-plugin.json"),
        r#"{ "id": "own-cat", "name": "Mine", "version": "0.1.0" }"#,
    )
    .unwrap();

    let refused = host.install(&root.path().join(".stage-one"), Origin::Local);

    assert!(matches!(refused, Err(ManageError::Builtin(_))));
}

fn write_files(dir: &std::path::Path, id: &str, files: &[(&str, &str)]) {
    let folder = dir.join(id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("beep-plugin.json"),
        format!(
            r#"{{ "id": "{id}", "name": "T", "version": "0.1.0", "permissions": ["ui.add"] }}"#
        ),
    )
    .unwrap();
    for (name, text) in files {
        std::fs::write(folder.join(name), text).unwrap();
    }
}

const STORING: &str = r#"
beep.store.set("seen", "yes");
beep.place({ slot: "composer" }, () => beep.text("stored"));
"#;

#[test]
fn removing_a_plugin_deletes_its_data_but_disabling_keeps_it() {
    let root = tempfile::tempdir().unwrap();
    write_files(root.path(), "cat-one", &[("main.js", STORING)]);
    let data = root.path().join(".data/cat-one.json");
    let (host, rx) = start_with(root.path(), Policy::Dev);
    wait_for(&rx, |p| texts(p) == ["stored"]);

    host.set_enabled(&plugin_id("cat-one"), false).unwrap();
    assert_eq!(std::fs::read_to_string(&data).unwrap(), r#"{"seen":"yes"}"#);

    host.remove(&plugin_id("cat-one")).unwrap();
    assert!(!data.exists());
}

const TOOLS: &str = r#"[
  { "name": "add", "description": "Adds two numbers.",
    "input": { "type": "object", "properties": { "a": { "type": "number" }, "b": { "type": "number" } },
               "required": ["a", "b"], "additionalProperties": false } },
  { "name": "later", "description": "Answers from a timer." },
  { "name": "hang", "description": "Never answers." },
  { "name": "boom", "description": "Throws." }
]"#;

const TOOL_MAIN: &str = r#"
beep.tool("add", (input) => ({ sum: input.a + input.b }));
beep.tool("later", () => new Promise((resolve) => beep.after(50, () => resolve("done"))));
beep.tool("hang", () => new Promise(() => {}));
beep.tool("boom", () => { throw new Error("nope"); });
"#;

fn write_tool_plugin(dir: &std::path::Path, id: &str, tools: &str, main: &str, activation: &str) {
    let folder = dir.join(id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("beep-plugin.json"),
        format!(
            r#"{{ "id": "{id}", "name": "T", "version": "0.1.0", "permissions": ["tools"],
                  "activation": {activation}, "tools": {tools} }}"#
        ),
    )
    .unwrap();
    std::fs::write(folder.join("main.js"), main).unwrap();
}

fn tool_name(name: &str) -> ToolName {
    name.parse().unwrap()
}

/// Waits until the plugin is in `state`, which the supervisor reaches on its own thread.
fn wait_state(host: &Host, id: &str, state: PluginState) {
    let deadline = Instant::now() + TIMEOUT;
    while status_of(host, id).is_none_or(|status| status.state != state) {
        assert!(Instant::now() < deadline, "{id} never reached {state:?}");
        thread::sleep(Duration::from_millis(10));
    }
}

fn call(
    host: &Host,
    id: &str,
    tool: &str,
    input: serde_json::Value,
) -> Result<serde_json::Value, ToolError> {
    host.call_tool(&plugin_id(id), &tool_name(tool), &input)
}

#[test]
fn a_plugin_that_is_not_allowed_or_off_answers_with_its_state() {
    let root = tempfile::tempdir().unwrap();
    write_tool_plugin(root.path(), "tool-one", TOOLS, TOOL_MAIN, r#"["startup"]"#);
    let (host, _rx) = start_with(root.path(), Policy::Managed);

    let error = call(&host, "tool-one", "add", json!({ "a": 1, "b": 1 })).unwrap_err();
    assert!(error.to_string().contains("approval"), "{error}");

    host.approve(&plugin_id("tool-one")).unwrap();
    wait_state(&host, "tool-one", PluginState::Running);
    assert!(call(&host, "tool-one", "add", json!({ "a": 1, "b": 1 })).is_ok());

    host.set_enabled(&plugin_id("tool-one"), false).unwrap();
    let error = call(&host, "tool-one", "add", json!({ "a": 1, "b": 1 })).unwrap_err();
    assert!(error.to_string().contains("turned off"), "{error}");
}
