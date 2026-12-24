//! One task runs every action that changes the server, one at a time, in the order they were asked for.
//! Stop cancels the running action and everything queued before it, then takes its own turn.
use futures_util::FutureExt;
use std::{future::Future, panic::AssertUnwindSafe, pin::Pin, sync::Mutex};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

type BoxFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Why an action gave no result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cut {
    /// Stop was pressed, or whoever asked withdrew it.
    Cancelled,
    /// A fault in our own code. The next action still runs.
    Broke,
}

struct Job {
    run: BoxFuture,
    /// Told how the job ended when it did not finish by itself.
    cut: oneshot::Sender<Cut>,
    all: CancellationToken,
    own: CancellationToken,
}

pub struct Supervisor {
    /// The token shared by every action submitted since the last Stop. The lock also keeps queue order equal to
    /// token order, so nothing can slip in between a Stop and its cancelling.
    current: Mutex<CancellationToken>,
    tx: mpsc::UnboundedSender<Job>,
    busy: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Supervisor {
    /// `unwind` runs after an action was cut short, before the next one, to leave the server in a known state.
    pub fn start<F, Fut>(unwind: F) -> Self
    where
        F: Fn() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send,
    {
        let (tx, mut rx) = mpsc::unbounded_channel::<Job>();
        let busy = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let left = busy.clone();
        tokio::spawn(async move {
            while let Some(Job { run, cut, all, own }) = rx.recv().await {
                let mut run = AssertUnwindSafe(run).catch_unwind();
                let end = tokio::select! {
                    biased;
                    () = all.cancelled() => Some(Cut::Cancelled),
                    () = own.cancelled() => Some(Cut::Cancelled),
                    r = &mut run => r.err().map(|_| Cut::Broke),
                };
                drop(run);
                if let Some(why) = end {
                    let _ = AssertUnwindSafe(unwind()).catch_unwind().await;
                    let _ = cut.send(why);
                }
                left.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
            }
        });
        Self {
            current: Mutex::default(),
            tx,
            busy,
        }
    }

    /// Whether an action is running or waiting.
    pub fn busy(&self) -> bool {
        self.busy.load(std::sync::atomic::Ordering::SeqCst) > 0
    }

    /// Cancelled by the next Stop. For work outside the queue, such as waiting before a restart.
    pub fn until_stop(&self) -> CancellationToken {
        self.current
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .child_token()
    }

    /// Queues an action. It runs to its end even when nobody waits for the answer any more.
    pub fn submit<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
        &self,
        own: CancellationToken,
        action: F,
    ) -> impl Future<Output = Result<T, Cut>> + Send + use<T, F> {
        let current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        self.push(current.clone(), own, action)
    }

    /// Cancels everything asked for so far, then runs `action`, which nothing can cancel.
    pub fn stop_then<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
        &self,
        action: F,
    ) -> impl Future<Output = Result<T, Cut>> + Send + use<T, F> {
        let mut current = self.current.lock().unwrap_or_else(|e| e.into_inner());
        let old = std::mem::take(&mut *current);
        let answer = self.push(CancellationToken::new(), CancellationToken::new(), action);
        old.cancel();
        answer
    }

    fn push<T: Send + 'static, F: Future<Output = T> + Send + 'static>(
        &self,
        all: CancellationToken,
        own: CancellationToken,
        action: F,
    ) -> impl Future<Output = Result<T, Cut>> + Send + use<T, F> {
        let (tx, rx) = oneshot::channel();
        let (cut, was_cut) = oneshot::channel();
        let run = Box::pin(async move {
            let _ = tx.send(action.await);
        });
        self.busy.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _ = self.tx.send(Job { run, cut, all, own });
        async move {
            match rx.await {
                Ok(v) => Ok(v),
                Err(_) => Err(was_cut.await.unwrap_or(Cut::Broke)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering::SeqCst},
        },
        time::{Duration, Instant},
    };

    fn counted() -> (Supervisor, Arc<AtomicUsize>) {
        let n = Arc::new(AtomicUsize::new(0));
        let m = n.clone();
        let s = Supervisor::start(move || {
            let m = m.clone();
            async move { _ = m.fetch_add(1, SeqCst) }
        });
        (s, n)
    }

    #[tokio::test]
    async fn stop_cancels_the_running_and_the_waiting() {
        let (s, unwound) = counted();
        let first = tokio::spawn(s.submit(CancellationToken::new(), std::future::pending::<()>()));
        let second = tokio::spawn(s.submit(CancellationToken::new(), async { 2 }));
        tokio::time::sleep(Duration::from_millis(20)).await;
        let t = Instant::now();
        let u = unwound.clone();
        let stop = s.stop_then(async move { u.load(SeqCst) });
        let after = s.submit(CancellationToken::new(), async { 3 });
        assert_eq!(stop.await, Ok(2), "both were unwound before the stop ran");
        assert!(t.elapsed() < Duration::from_millis(200));
        assert_eq!(first.await.unwrap(), Err(Cut::Cancelled));
        assert_eq!(second.await.unwrap(), Err(Cut::Cancelled));
        assert_eq!(after.await, Ok(3), "asked for after the stop, so it runs");
    }

    #[tokio::test]
    async fn one_action_can_be_withdrawn_alone() {
        let (s, _) = counted();
        let own = CancellationToken::new();
        let first = s.submit(own.clone(), std::future::pending::<()>());
        let second = s.submit(CancellationToken::new(), async { 2 });
        own.cancel();
        assert_eq!(first.await, Err(Cut::Cancelled));
        assert_eq!(second.await, Ok(2));
    }

    #[tokio::test]
    async fn a_fault_does_not_stop_the_queue() {
        let (s, _) = counted();
        let r = s
            .submit(CancellationToken::new(), async {
                panic!("expected by the test") as ()
            })
            .await;
        assert_eq!(r, Err(Cut::Broke));
        assert_eq!(s.submit(CancellationToken::new(), async { 1 }).await, Ok(1));
    }

    #[tokio::test]
    async fn actions_run_one_at_a_time_even_when_the_asker_leaves() {
        let (s, _) = counted();
        let (running, most) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        for _ in 0..20 {
            let (r, m) = (running.clone(), most.clone());
            drop(s.submit(CancellationToken::new(), async move {
                m.fetch_max(r.fetch_add(1, SeqCst) + 1, SeqCst);
                tokio::time::sleep(Duration::from_millis(1)).await;
                r.fetch_sub(1, SeqCst);
            }));
        }
        assert!(s.busy());
        s.submit(CancellationToken::new(), async {}).await.unwrap();
        assert_eq!(most.load(SeqCst), 1);
    }
}
