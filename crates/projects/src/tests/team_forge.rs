use super::*;
use crate::{
    Shell, ShellOutput,
    issues::{ImportedPlace, MachineName},
};
use async_trait::async_trait;
use iroh::{EndpointId, SecretKey};
use std::{str::FromStr, sync::Arc, sync::Mutex, time::Duration};

fn repo() -> RepoName {
    RepoName::from_str("acme/widget").expect("a repo")
}

fn login(name: &str) -> ForgeLogin {
    name.parse().expect("a login")
}

#[test]
fn only_write_access_and_above_may_push() {
    let said = |reply: &str| permission_answer(true, reply, "").expect("read");

    assert_eq!(
        said(r#"{"permission":"admin","role_name":"admin"}"#),
        Some(true)
    );
    assert_eq!(
        said(r#"{"permission":"write","role_name":"maintain"}"#),
        Some(true)
    );
    assert_eq!(
        said(r#"{"permission":"write","role_name":"write"}"#),
        Some(true)
    );
    assert_eq!(
        said(r#"{"permission":"owner","role_name":"owner"}"#),
        Some(true)
    );
    // A collaborator downgraded to read, or triage, may no longer push.
    assert_eq!(
        said(r#"{"permission":"read","role_name":"read"}"#),
        Some(false)
    );
    assert_eq!(
        said(r#"{"permission":"read","role_name":"triage"}"#),
        Some(false)
    );
    assert_eq!(said(r#"{"permission":"none","role_name":""}"#), Some(false));

    assert_eq!(
        permission_answer(false, "", "gh: Not Found (HTTP 404)").expect("404"),
        Some(false)
    );
    // Forgejo tells only admins: the collaborator check says who may not.
    assert_eq!(
        permission_answer(false, "", "teacli: Forbidden (HTTP 403)").expect("403"),
        None
    );
    assert!(permission_answer(false, "", "sh: 1: gh: not found").is_err());
    assert!(permission_answer(false, "", "gh: Bad credentials (HTTP 401)").is_err());
    assert!(permission_answer(true, "not json", "").is_err());
}

#[test]
fn a_proof_is_stamped_and_its_stampers_read() {
    let statuses = r#"[
        {"context":"beep/proof/n1","creator":{"login":"alice"}},
        {"context":"Beep/Proof/N1","creator":{"login":"bob"}},
        {"context":"beep/proof/n2","creator":{"login":"carol"}},
        {"context":"ci","creator":{"login":"dave"}},
        {"context":"beep/proof/n1","creator":null}
    ]"#;
    assert_eq!(
        parse_stampers(statuses, "beep/proof/n1").expect("read"),
        ["alice", "bob"]
    );
    assert_eq!(
        parse_stampers(statuses, "beep/proof/").expect("read"),
        ["alice", "bob", "carol"]
    );
    assert!(
        parse_stampers("null", "beep/proof/n1")
            .expect("none")
            .is_empty()
    );
    assert!(parse_stampers("{}", "beep/proof/n1").is_err());
}

struct Store(Vec<ImportedPlace>);

#[async_trait]
impl ProjectStore for Store {
    fn name(&self) -> &RepoName {
        static NAME: std::sync::OnceLock<RepoName> = std::sync::OnceLock::new();
        NAME.get_or_init(repo)
    }

    async fn imports(&self) -> Result<Vec<ImportedPlace>> {
        Ok(self.0.clone())
    }
}

type Rule = (&'static str, i32, &'static str);

/// Answers by the first rule whose text the command holds, used up when a later rule holds the
/// same text, and records the commands.
struct Rules {
    rules: Mutex<Vec<Rule>>,
    ran: Mutex<Vec<String>>,
}

#[async_trait]
impl Shell for Rules {
    async fn run(&self, script: &str, _: Duration) -> Result<ShellOutput> {
        self.ran
            .lock()
            .expect("not poisoned")
            .push(script.to_owned());
        let mut rules = self.rules.lock().expect("not poisoned");
        let first = rules.iter().position(|(holds, ..)| script.contains(holds));
        let (holds, code, out) = first.map_or(("", 1, "no rule"), |at| rules[at]);
        let again = rules.iter().filter(|(other, ..)| *other == holds).count() > 1;

        if let Some(at) = first
            && again
        {
            rules.remove(at);
        }

        Ok(ShellOutput::exited(code, out))
    }
}

struct Fleet(Arc<Rules>);

#[async_trait]
impl Machines for Fleet {
    fn shell(&self, _: &EndpointId) -> Option<Arc<dyn Shell>> {
        Some(self.0.clone())
    }

    async fn names(&self) -> Vec<MachineName> {
        Vec::new()
    }
}

fn setup(url: &str, rules: Vec<Rule>) -> (Store, Fleet, Arc<Rules>) {
    let shell = Arc::new(Rules {
        rules: Mutex::new(rules),
        ran: Mutex::new(Vec::new()),
    });
    let store = Store(vec![ImportedPlace {
        url: url.into(),
        machine: Some(SecretKey::from_bytes(&[1; 32]).public()),
    }]);

    (store, Fleet(shell.clone()), shell)
}

#[tokio::test]
async fn forgejo_assign_lost_to_another_at_once_is_made_again() {
    // Bob's PATCH, read before Kim's went in, replaced it.
    let (store, fleet, shell) = setup(
        "https://forge.example/acme/widget",
        vec![
            ("PATCH", 0, "{}"),
            ("issues/7", 0, r#"{"assignees":[{"login":"sam"}]}"#),
            (
                "issues/7",
                0,
                r#"{"assignees":[{"login":"sam"},{"login":"bob"}]}"#,
            ),
            (
                "issues/7",
                0,
                r#"{"assignees":[{"login":"sam"},{"login":"bob"},{"login":"kim"}]}"#,
            ),
        ],
    );
    assign(&store, &fleet, 7, &[login("kim")])
        .await
        .expect("assigned");

    let ran = shell.ran.lock().expect("not poisoned");
    assert_eq!(ran.len(), 5);
    assert!(
        ran[3].contains(r#"'assignees=["sam","bob","kim"]'"#),
        "{}",
        ran[3]
    );
}
