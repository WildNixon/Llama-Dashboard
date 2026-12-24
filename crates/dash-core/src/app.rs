//! The program's one shared object: what it owns, how it starts and how state goes out.
use crate::{
    config::Config,
    db::Db,
    leases::Book,
    live::{Active, Live, WATCH_KEY},
    logs::LogReader,
    projects::Registry,
    supervisor::{Cut, Supervisor},
    util,
};
use dash_engine::{client::Client, ini::Ini};
use dash_platform::Platform;
use dash_types::*;
use std::{
    collections::{HashMap, VecDeque},
    future::Future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, Weak, atomic::AtomicBool},
    time::Duration,
};
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

pub struct Options {
    pub dir: PathBuf,
    /// Seconds to wait before each restart after a crash. Its length is the number of tries.
    pub restart_waits_s: Vec<f64>,
    /// A call that has not moved for so many seconds no longer keeps its lease.
    pub silence_s: f64,
}

impl Options {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            restart_waits_s: vec![2.0, 10.0, 30.0],
            silence_s: 900.0,
        }
    }
}

/// Why an action did not succeed, in words for the user, with the end of the server's log when that helps.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fail {
    pub error: String,
    pub log: Vec<String>,
    /// Stop, or the asker, cut it short.
    pub cancelled: bool,
}

impl<S: Into<String>> From<S> for Fail {
    fn from(s: S) -> Self {
        Self {
            error: s.into(),
            ..Self::default()
        }
    }
}

pub type Act<T = ()> = Result<T, Fail>;

/// Why a request was not carried out.
#[derive(Debug, Clone, PartialEq)]
pub enum No {
    /// The same request will go ahead once it confirms this lease.
    Confirm {
        error: String,
        holder: String,
    },
    NotFound(String),
    Fail(Fail),
}

impl<T: Into<Fail>> From<T> for No {
    fn from(f: T) -> Self {
        Self::Fail(f.into())
    }
}

/// Most bytes of launcher.log, and as much again in launcher.log.old.
const OWN_LOG_MOST: u64 = 5_000_000;
const DB_TROUBLE: &str = "dash.db: ";
/// Lines of our own log that the page shows.
const EVENTS_KEPT: usize = 60;

pub struct App {
    pub cfg: Config,
    pub dir: PathBuf,
    pub logs: PathBuf,
    pub sys: Arc<dyn Platform>,
    pub router: Client,
    pub projects: Registry,
    pub db: Db,
    pub booted: f64,
    pub(crate) options: Options,
    pub(crate) sup: Supervisor,
    pub(crate) live: Mutex<Live>,
    pub(crate) book: Mutex<Book>,
    /// Withdraws the setup of the lease with this id.
    pub(crate) lease_token: Mutex<(String, CancellationToken)>,
    pub(crate) bench_token: Mutex<CancellationToken>,
    pub(crate) log_reader: tokio::sync::Mutex<LogReader>,
    /// Servers whose slots are being read right now, so a slow one is not asked twice.
    pub(crate) being_read: Mutex<std::collections::HashSet<String>>,
    /// Models that will be read again as soon as the reading under way is over.
    pub(crate) read_next: Mutex<std::collections::HashSet<String>>,
    /// Held from before a server is started until its pid is recorded, or it is ended again because nobody wants it.
    pub(crate) spawning: Mutex<()>,
    pub(crate) models_gate: tokio::sync::Mutex<()>,
    pub(crate) process_gate: tokio::sync::Mutex<()>,
    pub(crate) gateway: crate::gateway::Gateway,
    pub(crate) estimates: crate::estimates::Estimates,
    /// What went into our own log last, for the page.
    events: Mutex<VecDeque<(String, String)>>,
    own_log: Mutex<()>,
    troubles: Mutex<Troubles>,
    pub(crate) awake: AtomicBool,
    /// How far the PC's clock is ahead of `util::steady`.
    pub(crate) clock_ahead: Mutex<Option<f64>>,
    pub(crate) passes: Mutex<crate::gateway::Passes>,
    publishing: Mutex<()>,
    tx: watch::Sender<Arc<State>>,
    pub(crate) me: Weak<App>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl App {
    /// Reads the files, finds a running server, catches up on the log and starts the readers.
    /// The config is passed in because the caller needed its port first.
    pub async fn boot(
        options: Options,
        cfg: Config,
        problems: Vec<String>,
        sys: Arc<dyn Platform>,
    ) -> anyhow::Result<Arc<Self>> {
        let dir = options.dir.clone();
        let logs = dir.join("logs");
        std::fs::create_dir_all(&logs)?;
        let db = Db::open(&dir.join("dash.db"))?;
        let app = Arc::new_cyclic(|me: &Weak<App>| {
            let unwinder = me.clone();
            Self {
                router: Client::new(cfg.router_url()),
                projects: Registry::new(&dir),
                sup: Supervisor::start(move || {
                    let app = unwinder.upgrade();
                    async move {
                        if let Some(app) = app {
                            app.unwind().await;
                        }
                    }
                }),
                log_reader: tokio::sync::Mutex::new(LogReader::new(logs.join("llama-server.log"))),
                cfg,
                dir,
                logs,
                sys,
                db,
                booted: util::now(),
                options,
                live: Mutex::default(),
                book: Mutex::default(),
                lease_token: Mutex::default(),
                bench_token: Mutex::default(),
                being_read: Mutex::default(),
                read_next: Mutex::default(),
                spawning: Mutex::default(),
                models_gate: Default::default(),
                process_gate: Default::default(),
                gateway: Default::default(),
                estimates: Default::default(),
                events: Default::default(),
                own_log: Mutex::default(),
                troubles: Mutex::default(),
                awake: AtomicBool::new(false),
                clock_ahead: Mutex::default(),
                passes: Mutex::default(),
                publishing: Mutex::default(),
                tx: watch::channel(Arc::new(State {
                    ok: true,
                    ..State::default()
                }))
                .0,
                me: me.clone(),
            }
        });
        for p in problems {
            app.log(&p);
            app.live().notice(&p.clone(), p);
        }
        if let Err(e) = app.ensure_models_ini() {
            app.log(&format!("could not create models.ini: {e}"));
        }
        app.store(|s| s.note_newest());
        app.import_old_calls().await;
        app.adopt_at_boot().await;
        app.restore_runs().await;
        app.open_log().await;
        app.restore_leases().await;
        app.hardware_pass().await;
        app.watched_pass().await;
        app.refresh().await;
        app.restore_after_bench().await;
        app.start_readers();
        Ok(app)
    }

    /// For the pieces that spawn work which outlives the call.
    pub(crate) fn arc(&self) -> Arc<App> {
        self.me
            .upgrade()
            .expect("the app is alive while its methods run")
    }

    pub(crate) fn live(&self) -> MutexGuard<'_, Live> {
        lock(&self.live)
    }

    pub(crate) fn book(&self) -> MutexGuard<'_, Book> {
        lock(&self.book)
    }

    /// Runs a blocking call on the operating system away from the async threads.
    pub(crate) async fn os<T: Send + 'static>(
        &self,
        f: impl FnOnce(&dyn Platform) -> T + Send + 'static,
    ) -> Option<T> {
        let sys = self.sys.clone();
        tokio::task::spawn_blocking(move || f(&*sys)).await.ok()
    }

    pub fn state(&self) -> Arc<State> {
        self.tx.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<Arc<State>> {
        self.tx.subscribe()
    }

    /// Sends out the state as it is now.
    pub fn publish(&self) {
        // Held across building and sending, so an older state never follows a newer one.
        let _turn = lock(&self.publishing);
        let projects = self.projects.recent();
        let lease = self.book().view();
        let mut state = self.live().state(&self.cfg, &projects, lease, util::now());
        state.events = lock(&self.events).iter().cloned().collect();
        self.tx.send_replace(Arc::new(state));
    }

    pub(crate) fn step(&self, text: impl Into<String>) {
        self.live().step = text.into();
        self.publish();
    }

    /// Reads what an action may have changed, then sends it out. Bounded, so a hung server cannot hold up the answer.
    pub async fn refresh(&self) {
        let app = self.arc();
        // On a task of its own: a pass that has seen a crash must also see to what follows from it.
        let look = tokio::spawn(async move {
            app.process_pass().await;
            app.models_pass().await;
        });
        let _ = tokio::time::timeout(Duration::from_millis(2500), look).await;
        self.publish();
    }

    /// Runs one action in the supervisor's queue and brings the state up to date before answering.
    pub(crate) async fn act<T: Send + 'static>(
        &self,
        own: CancellationToken,
        action: impl Future<Output = Act<T>> + Send + 'static,
    ) -> Act<T> {
        let app = self.arc();
        let done = self.sup.submit(own, async move {
            let r = action.await;
            app.live().step.clear();
            r
        });
        let r = settle(done.await);
        self.refresh().await;
        r
    }

    /// After an action was cut short: nothing may be left half started.
    async fn unwind(&self) {
        let (phase, server) = {
            let mut l = self.live();
            l.step.clear();
            l.applying = None;
            let was = (l.phase, l.server());
            // In the same step: a pid that is recorded in between would be forgotten, and its server live on.
            if l.phase == Phase::Starting {
                l.server_gone(Phase::Stopped, "");
            }
            was
        };
        // A stop that was cut short is carried through too; the process reader sees the end of it.
        if matches!(phase, Phase::Starting | Phase::Stopping)
            && let Some(id) = server
        {
            self.os(move |s| s.kill(id, true)).await;
        }
        if phase == Phase::Starting {
            self.spawn_over().await;
            self.clear_pid();
        }
    }

    /// Waits until no server is just being started. One that is no longer wanted has been ended by then.
    /// Not for long: a system that hangs must not hold up a Stop.
    pub(crate) async fn spawn_over(&self) {
        let app = self.arc();
        let over = self.os(move |_| drop(lock(&app.spawning)));
        let _ = tokio::time::timeout(Duration::from_secs(2), over).await;
    }

    pub(crate) fn ini_path(&self) -> PathBuf {
        self.dir.join("models.ini")
    }

    pub(crate) fn server_log(&self) -> PathBuf {
        self.logs.join("llama-server.log")
    }

    pub(crate) fn log_end(&self) -> Vec<String> {
        util::tail(&self.server_log(), 15, 65536)
    }

    pub(crate) fn ini(&self) -> Result<Ini, String> {
        Ini::read(&self.ini_path()).map_err(|e| format!("models.ini could not be read: {e:#}"))
    }

    pub(crate) fn ensure_models_ini(&self) -> Result<(), String> {
        let path = self.ini_path();
        if path.exists() {
            return Ok(());
        }
        let made = Ini::create(
            Path::new(&self.cfg.models_dir),
            self.cfg.default_ctx,
            self.cfg.default_gpu_layers,
        )
        .and_then(|ini| ini.write(&path));
        made.map_err(|e| format!("{e:#}"))
    }

    /// A line in the dashboard's own log, and on the screen when there is one.
    pub fn log(&self, msg: &str) {
        use std::io::Write;
        let stamp = util::stamp_spaced(util::now());
        let line = format!("{stamp} {msg}\n");
        {
            let clock = stamp.split_once(' ').map_or("", |(_, clock)| clock);
            let mut events = lock(&self.events);
            events.push_back((clock.into(), msg.into()));
            while events.len() > EVENTS_KEPT {
                events.pop_front();
            }
        }
        {
            let _one_at_a_time = lock(&self.own_log);
            let _ = add_line(&self.logs.join("launcher.log"), &line, OWN_LOG_MOST);
        }
        let _ = std::io::stdout().write_all(line.as_bytes());
    }

    /// For what can go wrong many times a second: said once, and again when it comes back after a while.
    fn log_trouble(&self, msg: &str) {
        if lock(&self.troubles).is_new(msg, util::steady()) {
            self.log(msg);
        }
    }

    /// Says so when the database can be written again.
    async fn look_after_troubles(&self) {
        let over = lock(&self.troubles).over(util::steady());
        let of_db = |t: &String| t.starts_with(DB_TROUBLE);
        if !over.iter().any(of_db) || lock(&self.troubles).open.keys().any(of_db) {
            return;
        }
        let stamp = util::stamp(util::now());
        // No failure can also mean that nothing was written.
        match self.db.run(move |s| s.set("written", Some(&stamp))).await {
            Ok(()) => {
                self.live().clear_notice("db");
                self.log("dash.db can be written again.");
            }
            Err(e) => self.store_failed(&format!("{e:#}")),
        }
    }

    /// A write nobody waits for.
    pub(crate) fn store(
        &self,
        f: impl FnOnce(&mut dash_data::store::Store) -> anyhow::Result<()> + Send + 'static,
    ) {
        let me = self.me.clone();
        self.db.send(f, move |e| {
            if let Some(app) = me.upgrade() {
                app.store_failed(&e);
            }
        });
    }

    pub(crate) fn store_failed(&self, e: &str) {
        self.log_trouble(&format!("{DB_TROUBLE}{e}"));
        self.live().notice(
            "db",
            format!("dash.db could not be written ({e}). Check the disk. Some history is lost."),
        );
    }

    pub(crate) fn set_active(&self, active: Option<Active>) {
        let path = self.logs.join("active_profile.json");
        let done = match &active {
            Some(a) => serde_json::to_string(a)
                .map_err(Into::into)
                .and_then(|t| util::write_whole(&path, &t)),
            None => match std::fs::remove_file(&path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        };
        if let Err(e) = done {
            self.log(&format!("active_profile.json: {e}"));
        }
        let mut l = self.live();
        l.active = active;
        l.last_check = None;
    }

    pub(crate) fn pid_path(&self) -> PathBuf {
        self.logs.join("router.pid")
    }

    pub(crate) fn clear_pid(&self) {
        let _ = std::fs::remove_file(self.pid_path());
        self.store(|s| s.set(crate::server::STARTING, None));
    }

    /// Every reader is a task of its own, so one that is slow or fails holds up nobody else.
    fn start_readers(self: &Arc<Self>) {
        self.every(
            Duration::from_secs(1),
            |a| async move { a.models_pass().await },
        );
        self.every(
            Duration::from_secs(1),
            |a| async move { a.process_pass().await },
        );
        self.every(Duration::from_secs(1), |a| async move {
            a.hardware_pass().await
        });
        self.every(
            Duration::from_secs(1),
            |a| async move { a.watched_pass().await },
        );
        self.every(
            Duration::from_millis(250),
            |a| async move { a.log_pass().await },
        );
        self.every(Duration::from_secs(1), |a| async move { a.beat().await });
        self.every(
            Duration::from_secs(2),
            |a| async move { a.diagnose().await },
        );
        self.every(Duration::from_secs(6 * 3600), |a| async move {
            a.clean_up().await
        });
    }

    fn every<Fut>(
        self: &Arc<Self>,
        period: Duration,
        pass: impl Fn(Arc<App>) -> Fut + Send + 'static,
    ) where
        Fut: Future<Output = ()> + Send + 'static,
    {
        let me = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut clock = tokio::time::interval(period);
            clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                clock.tick().await;
                let Some(app) = me.upgrade() else { return };
                // On a task of its own, so a fault in one pass is logged and the next still comes.
                if let Err(e) = tokio::spawn(pass(app.clone())).await {
                    let what = e.try_into_panic().ok().and_then(|p| {
                        let text = p.downcast_ref::<&str>().map(|s| s.to_string());
                        text.or_else(|| p.downcast_ref::<String>().cloned())
                    });
                    let what = what.unwrap_or("no reason given".into());
                    app.log_trouble(&format!("a reader failed and goes on: {what}"));
                }
            }
        });
    }

    /// About once a second: what needs a clock.
    async fn beat(self: Arc<Self>) {
        let now = util::now();
        self.keep_leases(now);
        self.watch_the_run(now).await;
        self.keep_awake_if_needed().await;
        self.look_after_troubles().await;
        self.read_log_end();
        self.publish();
    }

    /// The last lines of the server's log, for the page.
    fn read_log_end(&self) {
        let path = self.server_log();
        let mark = util::mark(&path);
        if self.live().log_mark != mark {
            let log = util::tail(&path, 120, 65536);
            let mut l = self.live();
            (l.log, l.log_mark) = (log, mark);
        }
    }

    /// Key under which a watched port's readings are kept.
    pub(crate) fn watch_key(port: u16) -> String {
        format!("{WATCH_KEY}{port}")
    }
}

/// Adds to a log file. A program that runs for years still needs a limit, so a full one makes room for a new one.
fn add_line(path: &Path, line: &str, most: u64) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    f.write_all(line.as_bytes())?;
    let size = f.metadata()?.len();
    drop(f);
    if size > most {
        std::fs::rename(path, path.with_extension("log.old"))?;
    }
    Ok(())
}

/// What goes wrong at the moment: the line in the log, and when it was last heard of, by `util::steady`.
#[derive(Default)]
struct Troubles {
    open: HashMap<String, f64>,
}

impl Troubles {
    fn is_new(&mut self, line: &str, now: f64) -> bool {
        self.open.insert(line.into(), now).is_none()
    }

    /// Those not heard of for a while. They are new when they come back.
    fn over(&mut self, now: f64) -> Vec<String> {
        const QUIET_S: f64 = 30.0;
        let gone = self.open.extract_if(|_, last| now - *last >= QUIET_S);
        gone.map(|(line, _)| line).collect()
    }
}

pub(crate) fn settle<T>(r: Result<Act<T>, Cut>) -> Act<T> {
    match r {
        Ok(r) => r,
        Err(Cut::Cancelled) => Err(Fail {
            error: "This was stopped before it finished.".into(),
            log: vec![],
            cancelled: true,
        }),
        Err(Cut::Broke) => Err(
            "Internal error: the action failed unexpectedly. See logs/launcher.log and try again."
                .into(),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_has_a_limit_and_trouble_is_said_once() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("launcher.log");
        for i in 0..100 {
            add_line(&path, &format!("line {i}\n"), 200).unwrap();
        }
        let read = |p: &Path| std::fs::read_to_string(p).unwrap();
        let (new, old) = (read(&path), read(&path.with_extension("log.old")));
        assert!(new.len() <= 200 && old.len() <= 210, "{new}{old}");
        assert!((old + &new).ends_with("line 98\nline 99\n"));

        let mut t = Troubles::default();
        assert!(t.is_new("full", 1.0) && !t.is_new("full", 20.0));
        assert!(t.over(49.0).is_empty());
        assert_eq!(t.over(50.0), ["full"]);
        assert!(t.is_new("full", 51.0));
    }
}
