//! `serve` with a recorded reader and, optionally, a real helper socket over a fake root.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::http::StatusCode;

use super::Recorder;
use super::helper::{Fake, Scratch, own_uid};
use super::router::{Pam, post};
use zino_core::query::Query;
use zino_helper::{self as helper, Listen};
use zino_system::accounts::Account;
use zino_web::session::{IDLE, LIFETIME};
use zino_web::web::{App, router};

type Log = Arc<Mutex<Vec<String>>>;

pub struct Lab {
    pub router: Router,
    pub recorder: Arc<Recorder>,
    pub root: Arc<Fake>,
    /// What the helper logged.
    pub log: Log,
    scratch: Scratch,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Lab {
    /// `helper` adjusts the default listener, or returns `None` for no helper at all.
    pub fn start(
        recorder: Recorder,
        root: Fake,
        helper: impl FnOnce(Listen) -> Option<Listen>,
    ) -> Self {
        Self::start_with(recorder, root, helper, |_| {})
    }

    /// `prepare` finishes the server before anybody can ask it.
    pub fn start_with(
        recorder: Recorder,
        root: Fake,
        helper: impl FnOnce(Listen) -> Option<Listen>,
        prepare: impl FnOnce(&App<Arc<Recorder>, Pam>),
    ) -> Self {
        let recorder = Arc::new(recorder);
        let account = Account {
            uid: 1000,
            name: "alice".into(),
        };
        let app = App::with_timeouts(recorder.clone(), Pam, account, 8080, IDLE, LIFETIME);
        let scratch = Scratch::new();
        let root = Arc::new(root);
        let log = Log::default();
        let stop = match helper(scratch.listen(own_uid())) {
            Some(listen) => {
                if listen.sign_in {
                    app.sign_in_through(listen.socket.clone());
                }
                app.enable_writes(listen.socket.clone());
                app.configure(
                    scratch.0.join("host.toml"),
                    None,
                    Some(scratch.0.join("people")),
                );
                Some(spawn(&root, &log, listen))
            }
            None => {
                app.enable_writes(scratch.0.join("absent.sock"));
                None
            }
        };
        prepare(&app);
        Self {
            router: router(app),
            recorder,
            root,
            log,
            scratch,
            stop,
        }
    }

    /// The file with the defaults of the host.
    pub fn host_file(&self) -> std::path::PathBuf {
        self.scratch.0.join("host.toml")
    }

    /// Where the settings of people without a Linux account are.
    pub fn people(&self) -> std::path::PathBuf {
        self.scratch.0.join("people")
    }

    /// The helper's socket, for requests that bypass `serve`.
    pub fn socket(&self) -> std::path::PathBuf {
        self.scratch.listen(own_uid()).socket
    }

    pub async fn post(&self, uri: &str, cookie: Option<&str>, body: &str) -> (StatusCode, String) {
        post(&self.router, uri, cookie, body, None).await
    }

    /// Stop the helper, as Ctrl-C would.
    pub async fn stop_helper(&mut self) {
        let _ = self.stop.take().unwrap().send(());
        let socket = self.scratch.listen(own_uid()).socket;
        for _ in 0..100 {
            if !socket.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Stop the helper and start it again on the same socket with another listener.
    pub async fn restart(&mut self, listen: impl FnOnce(Listen) -> Listen) {
        self.stop_helper().await;
        self.stop = Some(spawn(
            &self.root,
            &self.log,
            listen(self.scratch.listen(own_uid())),
        ));
    }

    /// Change what both `serve` and the helper's root read from now on.
    pub fn edit(&self, query: Query, edit: impl Fn(&mut serde_json::Value)) {
        self.recorder.edit(query.clone(), &edit);
        self.root.edit(query, &edit);
    }
}

fn spawn(root: &Arc<Fake>, log: &Log, listen: Listen) -> tokio::sync::oneshot::Sender<()> {
    let listener = helper::bind(&listen).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let (serving, log) = (root.clone(), log.clone());
    tokio::spawn(async move {
        helper::serve(
            &*serving,
            &listen,
            listener,
            async {
                let _ = rx.await;
            },
            |line| log.lock().unwrap().push(line.to_string()),
        )
        .await;
    });
    tx
}

impl Drop for Lab {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}
