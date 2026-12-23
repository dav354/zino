//! `serve` with a recorded reader and, optionally, a real helper socket over a fake root.
#![allow(dead_code)]

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::http::StatusCode;

use super::Recorder;
use super::helper::{Fake, Scratch, own_uid};
use super::router::{Pam, post};
use zino_core::query::Query;
use zino_helper::{self as helper, Listen};
use zino_web::pam::Account;
use zino_web::session::{IDLE, LIFETIME};
use zino_web::web::{App, router};

pub struct Lab {
    pub router: Router,
    pub recorder: Arc<Recorder>,
    pub root: Arc<Fake>,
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
        let recorder = Arc::new(recorder);
        let account = Account {
            uid: 1000,
            name: "alice".into(),
        };
        let app = App::with_timeouts(recorder.clone(), Pam, account, 8080, IDLE, LIFETIME);
        let scratch = Scratch::new();
        let root = Arc::new(root);
        let stop = match helper(scratch.listen(own_uid())) {
            Some(listen) => {
                app.enable_writes(listen.socket.clone());
                Some(spawn(&root, listen))
            }
            None => {
                app.enable_writes(scratch.0.join("absent.sock"));
                None
            }
        };
        Self {
            router: router(app),
            recorder,
            root,
            scratch,
            stop,
        }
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
        self.stop = Some(spawn(&self.root, listen(self.scratch.listen(own_uid()))));
    }

    /// Change what both `serve` and the helper's root read from now on.
    pub fn edit(&self, query: Query, edit: impl Fn(&mut serde_json::Value)) {
        self.recorder.edit(query.clone(), &edit);
        self.root.edit(query, &edit);
    }
}

fn spawn(root: &Arc<Fake>, listen: Listen) -> tokio::sync::oneshot::Sender<()> {
    let listener = helper::bind(&listen).unwrap();
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let serving = root.clone();
    tokio::spawn(async move {
        helper::serve(
            &*serving,
            &listen,
            listener,
            async {
                let _ = rx.await;
            },
            |_| {},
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
