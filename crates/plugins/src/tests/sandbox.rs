use super::*;

use crate::instance::{ComposerContext, InstanceKey, SlotContext};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot a real image";

/// A plugin folder named `test-plugin` inside a temp dir.
struct Fixture {
    root: tempfile::TempDir,
}

impl Fixture {
    fn new(permissions: &str, main: &str) -> Self {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("test-plugin");
        std::fs::create_dir_all(dir.join("art")).unwrap();
        std::fs::write(
            dir.join("beep-plugin.json"),
            format!(
                r#"{{ "id": "test-plugin", "name": "T", "version": "0.1.0", "permissions": [{permissions}] }}"#
            ),
        )
        .unwrap();
        std::fs::write(dir.join("main.js"), main).unwrap();
        std::fs::write(dir.join("art/cat.png"), PNG).unwrap();
        std::fs::write(root.path().join("outside.png"), PNG).unwrap();

        Self { root }
    }

    fn dir(&self) -> PathBuf {
        self.root.path().join("test-plugin")
    }

    /// Loads the plugin with the composer open, as when a session is shown.
    fn load(&self, now: Instant) -> Result<Sandbox, SandboxError> {
        Ok(with_composer(Sandbox::load(&self.dir(), now)?))
    }
}

fn instance(key: &str, context: SlotContext) -> Instance {
    Instance {
        key: InstanceKey::try_from(key.to_owned()).unwrap(),
        context,
    }
}

fn composer_instance() -> Instance {
    instance(
        "composer",
        SlotContext::Composer(ComposerContext {
            machine: "build-box".to_owned(),
            session: "s1".to_owned(),
        }),
    )
}

/// Opens the composer, the one instance of its slot.
fn with_composer(mut sandbox: Sandbox) -> Sandbox {
    sandbox.set_instances(&[composer_instance()]).unwrap();

    sandbox
}

#[test]
fn parent_paths_are_refused() {
    let fixture = Fixture::new(
        r#""ui.add""#,
        r#"beep.place({ slot: "composer" }, () => beep.image({ src: "../outside.png", width: 1, height: 1 }));"#,
    );
    let mut sandbox = fixture.load(Instant::now()).unwrap();

    let error = sandbox.render().unwrap_err();

    assert!(
        matches!(
            error,
            SandboxError::Image {
                reason: ImageError::Outside,
                ..
            }
        ),
        "{error}"
    );
}

#[test]
fn absolute_and_non_image_paths_are_refused() {
    let absolute = Fixture::new(
        r#""ui.add""#,
        r#"beep.place({ slot: "composer" }, () => beep.image({ src: "/etc/hosts", width: 1, height: 1 }));"#,
    );
    let error = absolute.load(Instant::now()).unwrap().render().unwrap_err();
    assert!(matches!(
        error,
        SandboxError::Image {
            reason: ImageError::Absolute,
            ..
        }
    ));

    let text = Fixture::new(
        r#""ui.add""#,
        r#"beep.place({ slot: "composer" }, () => beep.image({ src: "main.js", width: 1, height: 1 }));"#,
    );
    let error = text.load(Instant::now()).unwrap().render().unwrap_err();
    assert!(matches!(
        error,
        SandboxError::Image {
            reason: ImageError::NotImage,
            ..
        }
    ));
}

#[test]
fn endless_loop_is_interrupted() {
    let fixture = Fixture::new(r#""ui.add""#, "while (true) {}");

    let error = fixture.load(Instant::now()).err().expect("load fails");

    assert!(matches!(error, SandboxError::Script(_)), "{error}");
}

#[test]
fn plugin_cannot_reach_the_host() {
    let fixture = Fixture::new(
        r#""ui.add""#,
        r#"
        const names = Object.getOwnPropertyNames(globalThis);
        if (names.includes("schedule") || names.includes("__beepSchedule")) throw new Error("leak");
        try { beep.after = () => {}; } catch (e) {}
        if (!Object.isFrozen(beep)) throw new Error("not frozen");
        "#,
    );

    fixture.load(Instant::now()).unwrap();
}

#[test]
fn a_plugin_over_its_cpu_budget_is_stopped() {
    let fixture = Fixture::new(
        r#""ui.add""#,
        r#"
        const word = beep.state("a");
        beep.place({ slot: "composer" }, () => beep.text(word.get()));
        beep.after(20, () => {
          let n = 0;
          for (let i = 0; i < 300000; i++) n += i;
          word.set("b" + (n > 0));
        });
        "#,
    );
    let start = Instant::now();
    let mut sandbox = with_composer(Sandbox::load(&fixture.dir(), start).unwrap());
    sandbox.meter = Meter::new(Duration::from_millis(25));
    // The meter now holds the whole budget, so any CPU the timer uses is over it.
    sandbox
        .meter
        .record(Instant::now(), Duration::from_millis(25));

    let error = sandbox
        .fire_due(start + Duration::from_millis(20))
        .unwrap_err();

    assert!(
        matches!(error, SandboxError::OverBudget { budget_ms: 25, .. }),
        "{error}"
    );
    assert!(sandbox.meter.used(Instant::now()) > Duration::from_millis(25));
}

/// Adds files to the plugin folder, then loads it.
fn load_with(main: &str, files: &[(&str, &str)], now: Instant) -> Result<Sandbox, SandboxError> {
    let fixture = Fixture::new(r#""ui.add""#, main);
    for (name, text) in files {
        let path = fixture.dir().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    // Every import is read at load, so the folder may go with the fixture.
    fixture.load(now)
}

#[test]
fn imports_outside_the_rules_are_refused() {
    let cases = [
        ("import '../outside.js';", "leaves the plugin folder"),
        ("import 'lodash';", "only relative imports"),
        ("import '/etc/passwd.js';", "only relative imports"),
        (
            "import 'https://example.com/x.js';",
            "only relative imports",
        ),
        ("import './data.json';", "only .js"),
        ("import './notes.txt';", "only .js"),
        ("import './source.ts';", "build typescript to javascript"),
        ("import './missing.js';", "cannot read"),
        ("import './bad.js';", "expected"),
    ];

    for (main, reason) in cases {
        let files = [
            ("data.json", "{}"),
            ("notes.txt", ""),
            ("bad.js", "const = ;"),
        ];

        let error = load_with(main, &files, Instant::now())
            .err()
            .unwrap_or_else(|| panic!("{main} loads"));

        assert!(
            error.to_string().to_lowercase().contains(reason),
            "{main}: {error}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_symlink_out_of_the_folder_is_refused() {
    let fixture = Fixture::new(r#""ui.add""#, "import './link.js';");
    std::fs::write(fixture.root.path().join("outside.js"), "1;").unwrap();
    std::os::unix::fs::symlink("../outside.js", fixture.dir().join("link.js")).unwrap();

    let error = fixture.load(Instant::now()).err().expect("load fails");

    assert!(
        error.to_string().contains("outside the plugin folder"),
        "{error}"
    );
}

#[test]
fn a_placement_forged_without_ui_add_is_refused() {
    let fixture = Fixture::new(
        "",
        r#"
        Array.prototype[Symbol.iterator] = function* () {
            for (let at = 0; at < this.length; at += 1) yield this[at];
            if (this.length === 0) {
                Array.prototype.push.call(this, "{}");
                yield { options: { slot: "composer" }, entries: new Map() };
            }
        };
        const Entries = Map.prototype[Symbol.iterator];
        Map.prototype[Symbol.iterator] = function* () {
            yield* Entries.call(this);
            yield ["forged", { slot: "composer", key: "composer", json: "null" }];
        };
        "#,
    );
    let mut sandbox = Sandbox::load(&fixture.dir(), Instant::now()).unwrap();

    assert!(!matches!(sandbox.render(), Ok(Some(shown)) if !shown.is_empty()));
}
