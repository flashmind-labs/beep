use super::*;
use std::{fs, path::Path, sync::Mutex};

/// A scan that counts its runs and answers from `open`, failing while it is
/// `None`.
struct Fake {
    scans: Mutex<usize>,
    open: Mutex<Option<HashMap<PathBuf, u32>>>,
}

impl Fake {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            scans: Mutex::default(),
            open: Mutex::new(Some(HashMap::new())),
        })
    }

    fn holders(self: &Arc<Self>) -> Arc<Holders> {
        let fake = self.clone();
        Arc::new(Holders::with_scan(Arc::new(move |real| {
            let fake = fake.clone();
            Box::pin(async move {
                *fake.scans.lock().unwrap() += 1;

                let open = fake.open.lock().unwrap().clone()?;
                Some(
                    open.into_iter()
                        .filter(|(path, _)| real.contains(path))
                        .collect(),
                )
            })
        })))
    }

    fn scans(&self) -> usize {
        *self.scans.lock().unwrap()
    }
}

fn files(dir: &tempfile::TempDir, names: &[&str]) -> Vec<PathBuf> {
    names
        .iter()
        .map(|name| {
            let path = dir.path().join(name);
            fs::write(&path, "{}\n").unwrap();
            path
        })
        .collect()
}

async fn ask(holders: &Holders, file: &Path) -> Holding {
    holders.held_open(vec![file.to_owned()]).await[file]
}

#[tokio::test(start_paused = true)]
async fn a_failed_check_is_unknown_not_closed() {
    let dir = tempfile::TempDir::new().unwrap();
    let [a] = files(&dir, &["a"]).try_into().unwrap();
    let fake = Fake::new();
    *fake.open.lock().unwrap() = None;
    let holders = fake.holders();

    assert_eq!(ask(&holders, &a).await, Holding::Unknown);
    // Within the retry gap it is not tried again, and still not known.
    assert_eq!(ask(&holders, &a).await, Holding::Unknown);
    assert_eq!(fake.scans(), 1);

    *fake.open.lock().unwrap() = Some(HashMap::new());
    tokio::time::advance(RETRY_AFTER).await;
    assert_eq!(ask(&holders, &a).await, Holding::Closed);
    assert_eq!(fake.scans(), 2);
}
