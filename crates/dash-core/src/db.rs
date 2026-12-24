//! The store, on a thread of its own. Work is done in the order it was sent.
use dash_data::store::Store;
use std::{path::Path, sync::mpsc};

type Work = Box<dyn FnOnce(&mut Store) + Send>;

#[derive(Clone)]
pub struct Db {
    tx: mpsc::Sender<Work>,
}

impl Db {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let mut store = Store::open(path)?;
        let (tx, rx) = mpsc::channel::<Work>();
        std::thread::Builder::new()
            .name("store".into())
            .spawn(move || {
                for work in rx {
                    // A fault in one piece of work must not end storage for the night.
                    let _ =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&mut store)));
                }
            })?;
        Ok(Self { tx })
    }

    pub async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Store) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let work: Work = Box::new(move |s| _ = tx.send(f(s)));
        self.tx.send(work).map_err(|_| {
            anyhow::anyhow!("The database thread has ended. Restart the dashboard.")
        })?;
        rx.await.map_err(|_| {
            anyhow::anyhow!("The database could not finish this. See logs/launcher.log.")
        })?
    }

    /// For writes nobody waits for. A failure goes to `failed`.
    pub fn send(
        &self,
        f: impl FnOnce(&mut Store) -> anyhow::Result<()> + Send + 'static,
        failed: impl FnOnce(String) + Send + 'static,
    ) {
        let work: Work = Box::new(move |s| {
            if let Err(e) = f(s) {
                failed(format!("{e:#}"));
            }
        });
        let _ = self.tx.send(work);
    }
}
