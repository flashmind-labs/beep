use super::*;
use serde_json::json;

fn set(settings: &mut Settings, key: &str, value: Value) -> Result<Changed, String> {
    settings.set(key, value)
}

#[test]
fn flsh_keys_set_what_flsh_reads() {
    let mut settings = Settings::default();

    assert_eq!(
        set(&mut settings, "flsh.zdr", json!(true)),
        Ok(Changed::Flsh)
    );
    set(&mut settings, "flsh.sort", json!("throughput")).unwrap();
    set(&mut settings, "flsh.quantizations", json!(["fp8", "bf16"])).unwrap();

    assert_eq!(settings.flsh.zdr, Some(true));
    assert_eq!(settings.get()["flsh.sort"], json!("throughput"));
    assert_eq!(settings.get()["flsh.quantizations"], json!(["fp8", "bf16"]));

    set(&mut settings, "flsh.zdr", Value::Null).unwrap();
    assert_eq!(settings.flsh.zdr, None);
}

#[test]
fn a_refused_value_changes_nothing() {
    let mut settings = Settings::default();
    let before = settings.clone();

    assert!(set(&mut settings, "flsh.sort", json!("cheapest")).is_err());
    assert!(
        set(&mut settings, "flsh.quantizations", json!(["fp8", "fp8"]))
            .unwrap_err()
            .contains("twice")
    );
    assert!(set(&mut settings, "flsh.zdr", json!("yes")).is_err());
    assert!(set(&mut settings, "flsh.nothing", json!(true)).is_err());
    assert!(set(&mut settings, "nothing", json!(true)).is_err());
    assert_eq!(settings, before);
}

#[test]
fn flsh_model_rules_are_checked_as_a_list() {
    let mut settings = Settings::default();
    let rule = json!({
        "model": "openrouter:vendor/model",
        "autocompact": { "enabled": true, "tokens": 50000 },
    });

    set(&mut settings, "flsh.models", json!([rule])).unwrap();
    assert_eq!(settings.flsh.models.len(), 1);

    let low = json!({
        "model": "openrouter:vendor/model",
        "autocompact": { "enabled": true, "tokens": 5 },
    });
    assert!(set(&mut settings, "flsh.models", json!([low])).is_err());
    assert_eq!(settings.flsh.models.len(), 1);
}

#[test]
fn harness_keys_follow_the_rules_the_desktop_uses() {
    let mut settings = Settings::default();

    assert_eq!(
        set(&mut settings, "harness.claude.enabled", json!(false)),
        Ok(Changed::Harness("claude".to_owned()))
    );
    assert_eq!(settings.get()["harness.claude.enabled"], json!(false));
    assert_eq!(settings.get()["harness.codex.enabled"], json!(true));

    set(&mut settings, "harness.codex.driver", json!("direct")).unwrap();
    assert!(set(&mut settings, "harness.pi.driver", json!("direct")).is_err());
    assert!(set(&mut settings, "harness.pi.driver", json!("fast")).is_err());
    assert!(
        set(
            &mut settings,
            "harness.codex.compact",
            json!({"enabled": true, "percent": 101})
        )
        .is_err()
    );
    assert!(set(&mut settings, "harness.flsh.compact_models", json!([])).is_err());
    assert!(set(&mut settings, "harness.not an agent.enabled", json!(true)).is_err());
    set(&mut settings, "harness.codex.args", json!([" --fast "])).unwrap();
    assert_eq!(settings.get()["harness.codex.args"], json!(["--fast"]));
}

#[test]
fn env_values_are_written_and_never_read_back() {
    let mut settings = Settings::default();

    set(
        &mut settings,
        "harness.claude.env.API_TOKEN",
        json!("s3cret-value"),
    )
    .unwrap();
    let got = settings.get();
    assert_eq!(got["harness.claude.env"], json!(["API_TOKEN"]));
    assert!(!got.to_string().contains("s3cret-value"));

    set(
        &mut settings,
        "harness.claude.env.API_TOKEN",
        json!("other"),
    )
    .unwrap();
    assert_eq!(settings.harnesses["claude"].env.len(), 1);
    assert!(set(&mut settings, "harness.claude.env.bad name", json!("x")).is_err());

    set(&mut settings, "harness.claude.env.API_TOKEN", Value::Null).unwrap();
    assert_eq!(settings.get()["harness.claude.env"], json!([]));
}

#[test]
fn other_sections_take_their_keys() {
    let mut settings = Settings::default();

    assert_eq!(
        set(&mut settings, "skills.sync", json!(true)),
        Ok(Changed::SkillSync)
    );
    assert_eq!(
        set(&mut settings, "docker.containers", json!(false)),
        Ok(Changed::Docker)
    );
    assert_eq!(
        set(&mut settings, "tools.patch_updates", json!(false)),
        Ok(Changed::ToolUpdates)
    );
    assert_eq!(
        set(&mut settings, "editor.vim", json!(true)),
        Ok(Changed::Editor)
    );
    assert_eq!(
        set(&mut settings, "dictation.enabled", json!(true)),
        Ok(Changed::Dictation)
    );
    assert_eq!(
        set(&mut settings, "dictation.shortcut", json!(false)),
        Ok(Changed::Dictation)
    );
    assert_eq!(
        set(&mut settings, "dictation.language", json!("en")),
        Ok(Changed::Dictation)
    );
    assert!(set(&mut settings, "dictation.language", json!("not a lang")).is_err());
    assert_eq!(
        set(&mut settings, "voice.provider", json!("gemini")),
        Ok(Changed::Voice)
    );
    assert_eq!(
        set(&mut settings, "instructions", json!("Be brief.")),
        Ok(Changed::Instructions)
    );
    assert!(set(&mut settings, "voice.provider", json!("nobody")).is_err());
    assert!(
        set(
            &mut settings,
            "instructions",
            json!("x".repeat(MAX_INSTRUCTIONS + 1))
        )
        .is_err()
    );

    let got = settings.get();
    assert_eq!(got["docker.containers"], json!(false));
    assert_eq!(got["tools.patch_updates"], json!(false));
    assert_eq!(
        Settings::default().get()["tools.patch_updates"],
        json!(true)
    );
    assert_eq!(Settings::default().get()["dictation.shortcut"], json!(true));
    assert_eq!(got["dictation.shortcut"], json!(false));
    assert_eq!(Settings::default().get()["dictation.language"], json!(null));
    assert_eq!(got["dictation.language"], json!("en"));
    assert_eq!(got["voice.provider"], json!("gemini"));
    assert_eq!(got["instructions"], json!("Be brief."));
}

#[test]
fn desktop_keys_are_checked_but_hold_nothing() {
    let mut settings = Settings::default();

    assert_eq!(
        set(&mut settings, "theme", json!("linear")),
        Ok(Changed::Local)
    );
    assert_eq!(
        set(&mut settings, "theme.system", json!(true)),
        Ok(Changed::Local)
    );
    assert_eq!(
        set(&mut settings, "layout.project", json!("list")),
        Ok(Changed::Local)
    );
    assert_eq!(
        set(&mut settings, "layout.pane", json!("bottom")),
        Ok(Changed::Local)
    );
    assert!(
        set(&mut settings, "theme", json!("neon"))
            .unwrap_err()
            .contains("linear")
    );
    assert!(set(&mut settings, "layout.project", json!("grid")).is_err());
    assert!(set(&mut settings, "layout.pane", json!("left")).is_err());
    assert_eq!(settings, Settings::default());
    assert!(
        Settings::is_local("theme")
            && Settings::is_local("layout.pane")
            && !Settings::is_local("flsh.zdr")
    );
    assert!(settings.get().get("theme").is_none());
}

#[test]
fn every_skin_the_desktop_offers_is_known() {
    let source = include_str!("../../../../apps/desktop/src/ui/skin.ts");
    let listed: Vec<&str> = source
        .lines()
        .filter_map(|line| line.trim().strip_prefix("{ id: \""))
        .filter_map(|rest| rest.split('"').next())
        .collect();

    assert_eq!(listed, SKINS);
}

#[test]
fn every_listed_key_is_documented() {
    let documented = Settings::keys();
    let got = Settings::default().get();

    for key in got.as_object().unwrap().keys() {
        let general = key
            .split('.')
            .enumerate()
            .map(|(at, part)| {
                if at == 1 && key.starts_with("harness.") {
                    "<agent>"
                } else {
                    part
                }
            })
            .collect::<Vec<_>>()
            .join(".");
        let general = if general.ends_with(".env") {
            format!("{general}.<NAME>")
        } else {
            general
        };
        assert!(
            documented
                .iter()
                .any(|(listed, _)| listed.contains(&general)),
            "{key} is not in keys()"
        );
    }
}
