use super::*;
use std::process::Stdio;

async fn seen(scope: Scope) -> String {
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            "printf '%s,%s,%s' \"$BEEP_TEST_CREDENTIAL\" \"$GH_TOKEN\" \"$BEEP_GH_TOKEN_OCTO_TWO\"",
        ])
        .env("BEEP_TEST_CREDENTIAL", "inherited")
        .env_remove("GH_TOKEN")
        .env_remove("BEEP_GH_TOKEN_OCTO_TWO")
        .stdout(Stdio::piped());
    apply(&mut command, scope);
    let out = command.output().await.unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[tokio::test]
async fn each_process_gets_only_its_credentials() {
    let _env = TEST_LOCK.lock().await;
    let work: AccountName = "Work".parse().unwrap();
    set_vars(vec![
        EnvSecret {
            name: "BEEP_TEST_CREDENTIAL".into(),
            value: SecretText::new("from-beep"),
        },
        EnvSecret {
            name: GITHUB_ENV_VAR.into(),
            value: SecretText::new("gh-token"),
        },
        EnvSecret {
            name: "BEEP_GH_TOKEN_OCTO_TWO".into(),
            value: SecretText::new("octo-two-token"),
        },
    ]);
    let shell = seen(Scope::Shell).await;
    let agent = seen(Scope::Agent(None)).await;
    let account = seen(Scope::Account(AgentAccount::Claude, work)).await;
    let keyed = seen(Scope::Keyed).await;
    let probe = seen(Scope::Probe).await;
    set_vars(Vec::new());
    assert_eq!(shell, "from-beep,gh-token,octo-two-token");
    assert_eq!(agent, "inherited,gh-token,octo-two-token");
    assert_eq!(account, "inherited,gh-token,octo-two-token");
    assert_eq!(keyed, "inherited,gh-token,octo-two-token");
    assert_eq!(probe, "inherited,,");
}

async fn agent_token(scope: Scope) -> String {
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            "printf '%s,%s' \"$CLAUDE_CODE_OAUTH_TOKEN\" \"$CODEX_API_KEY\"",
        ])
        .env_remove("CLAUDE_CODE_OAUTH_TOKEN")
        .env_remove("CODEX_API_KEY")
        .stdout(Stdio::piped());
    apply(&mut command, scope);
    let out = command.output().await.unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[tokio::test]
async fn an_agent_gets_only_its_own_token() {
    let _env = TEST_LOCK.lock().await;
    set_vars(vec![
        EnvSecret {
            name: AgentAccount::Claude.env_var().into(),
            value: SecretText::new("claude-token"),
        },
        EnvSecret {
            name: AgentAccount::Codex.env_var().into(),
            value: SecretText::new("codex-key"),
        },
    ]);
    let claude = agent_token(Scope::Agent(Some(AgentAccount::Claude))).await;
    let codex = agent_token(Scope::Agent(Some(AgentAccount::Codex))).await;
    let other = agent_token(Scope::Agent(None)).await;
    let shell = agent_token(Scope::Shell).await;
    set_vars(Vec::new());
    assert_eq!(claude, "claude-token,");
    assert_eq!(codex, ",codex-key");
    assert_eq!(other, ",");
    assert_eq!(shell, "claude-token,codex-key");
}

#[tokio::test]
async fn a_named_account_replaces_the_default_token() {
    let _env = TEST_LOCK.lock().await;
    let work: AccountName = "Work".parse().unwrap();
    set_vars(vec![EnvSecret {
        name: AgentAccount::Claude.env_var().into(),
        value: SecretText::new("personal-token"),
    }]);
    set_accounts(vec![AgentLogin {
        agent: AgentAccount::Claude,
        name: work.clone(),
        env: EnvSecret {
            name: AgentAccount::Claude.env_var().into(),
            value: SecretText::new("work-token"),
        },
    }]);
    let default = agent_token(Scope::for_agent("claude", None)).await;
    let named = agent_token(Scope::for_agent("claude", Some(&work))).await;
    let held = has_account(AgentAccount::Claude, &work);
    let codex_held = has_account(AgentAccount::Codex, &work);
    set_vars(Vec::new());
    set_accounts(Vec::new());
    assert_eq!(default, "personal-token,");
    assert_eq!(named, "work-token,");
    assert!(held);
    assert!(!codex_held);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn native_subscription_profiles_isolate_credentials() {
    use crate::agents::profiles;
    let folder = tempfile::tempdir().unwrap();
    use std::{fs, os::unix::fs::PermissionsExt};
    let cli = folder.path().join("agy");
    fs::write(&cli, r#"#!/bin/sh
set -eu
if [ "$1" = login ]; then
    echo 'Signed in as work@example.test'
    exit 0
fi
test "$1" = acp && test -d "$(dirname "$5")" && test "$(cd "$(dirname "$5")" && pwd -P)" = "$(pwd -P)" || exit 1
echo "$PWD" > "$(dirname "$0")/scratch"
read -r init
echo '{"jsonrpc":"2.0","id":1,"result":{"agentCapabilities":{"_meta":{"antigravity":{"tier":true}}}}}'
read -r request
case "$request" in *session/new*) ;; *) exit 1 ;; esac
echo '{"jsonrpc":"2.0","id":2,"result":{"_meta":{"antigravity":{"tier":{"name":"Google AI Ultra"}}}}}'
"#).unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let identity = profiles::identity(&cli, "agy", None).await.unwrap();
    assert_eq!(serde_json::json!(identity)["plan"], "Google AI Ultra");
    let scratch = fs::read_to_string(folder.path().join("scratch")).unwrap();
    assert!(!std::path::Path::new(scratch.trim()).exists());

    let mut agy = tokio::process::Command::new("agy");
    assert!(profiles::native_env(&mut agy, "agy", folder.path()).is_err());
    for (agent, variable, secret) in [
        ("claude", "CLAUDE_CONFIG_DIR", "CLAUDE_CODE_OAUTH_TOKEN"),
        ("codex", "CODEX_HOME", "CODEX_ACCESS_TOKEN"),
    ] {
        let mut command = tokio::process::Command::new("/bin/sh");
        command.env(secret, "default-token");
        profiles::native_env(&mut command, agent, folder.path()).unwrap();
        let result = command
            .arg("-c")
            .arg(format!(
                "test -z \"${secret}\" && printf %s \"${variable}\""
            ))
            .output()
            .await
            .unwrap();
        assert!(result.status.success());
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            folder.path().to_string_lossy()
        );
    }
    // Chats of a separate account land where the node reads them.
    for chats in ["projects", "sessions"] {
        assert!(folder.path().join(chats).is_symlink());
    }
}

#[cfg(target_os = "macos")]
#[test]
fn quitting_leaves_no_antigravity_sign_in_behind() {
    use crate::agents::profiles::{self, Lease};
    let root = tempfile::tempdir().unwrap();
    profiles::init(root.path(), "test.beep.quit").unwrap();
    // A sign-in lease reads nothing from the Keychain.
    let lease = Lease::open(&root.path().join("profile"), true, true).unwrap();
    let token = lease
        .home
        .join(".gemini/antigravity-cli/antigravity-oauth-token");
    std::fs::write(&token, b"test-only").unwrap();
    profiles::release_all();
    assert!(!token.exists());
    assert!(!lease.home.exists());
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "Run directly under the Mac login. The nextest scratch HOME has no login Keychain."]
fn antigravity_profiles_round_trip_through_keychain_and_release_ram() {
    use crate::agents::profiles::Lease;
    use std::fs;
    let root = tempfile::tempdir().unwrap();
    crate::agents::profiles::init(root.path(), "test.beep.keychain").unwrap();
    let profile = root.path().join(uuid::Uuid::new_v4().to_string());
    let file = ".gemini/antigravity-cli/antigravity-oauth-token-unified";
    let login = Lease::open(&profile, true, true).unwrap();
    let first = login.home.clone();
    assert_ne!(first, profile);
    fs::write(first.join(file), b"test-only").unwrap();
    login.commit(false).unwrap();
    drop(login);
    assert!(!first.exists());
    assert!(!profile.join(file).exists());
    let session = Lease::open(&profile, false, false).unwrap();
    let usage = Lease::open(&profile, false, false).unwrap();
    assert_eq!(session.home, usage.home);
    assert_eq!(fs::read(usage.home.join(file)).unwrap(), b"test-only");
    assert!(Lease::open(&profile, false, true).is_err());
    fs::write(session.home.join(file), b"updated").unwrap();
    drop(usage);
    drop(session);
    let logout = Lease::open(&profile, false, true).unwrap();
    assert_eq!(fs::read(logout.home.join(file)).unwrap(), b"updated");
    logout.commit(true).unwrap();
    drop(logout);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn codex_subscription_is_shown_only_for_the_matching_native_account() {
    use crate::agents::profiles;
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use serde_json::json;
    use std::{fs, os::unix::fs::PermissionsExt, str::FromStr};

    let scratch = tempfile::tempdir().unwrap();
    let name =
        beep_proto::AccountName::from_str(&format!("period-{}", std::process::id())).unwrap();
    assert!(profiles::home("codex", &name).is_err());
    profiles::init(scratch.path(), "test.beep.codex").unwrap();
    let dir = profiles::home("codex", &name).unwrap();
    fs::create_dir_all(dir.parent().unwrap()).unwrap();
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join(".enabled"), "").unwrap();
    let cli = scratch.path().join("codex");
    fs::write(
        &cli,
        r#"#!/bin/sh
read -r init
echo '{"id":1,"result":{}}'
read -r initialized
read -r account
echo '{"id":2,"result":{"account":{"email":"work@example.test","planType":"pro"}}}'
"#,
    )
    .unwrap();
    fs::set_permissions(&cli, fs::Permissions::from_mode(0o700)).unwrap();
    let until = "2099-02-18T12:00:00Z";
    for (owner, expected) in [
        ("work@example.test", Some(until)),
        ("other@example.test", None),
    ] {
        let claims = json!({"email":owner, "https://api.openai.com/auth":{
            "chatgpt_account_id":"work", "chatgpt_plan_type":"pro", "chatgpt_subscription_active_until":until
        }});
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        let auth =
            json!({"tokens":{"account_id":"work","id_token":format!("test.{payload}.test")}});
        fs::write(dir.join("auth.json"), auth.to_string()).unwrap();
        let identity = profiles::identity(&cli, "codex", Some(&name))
            .await
            .unwrap();
        assert_eq!(json!(identity)["active_until"].as_str(), expected);
    }
    fs::remove_dir_all(dir).unwrap();
}
