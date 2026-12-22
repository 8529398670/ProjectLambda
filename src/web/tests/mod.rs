//! Everything here goes over a real connection, as a browser would.

mod client;
mod contract;
mod pages;
mod shell;
mod sign_in;

use std::sync::Arc;
use std::sync::OnceLock;
use std::thread::sleep;
use std::time::Duration;

use anyhow::bail;
use tempfile::TempDir;
use tokio::runtime::Runtime;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::{Files, Server};
use crate::config::{Settings, load_file};
use crate::encryption::{HostKeys, Key};
use crate::json::Json;
use crate::people::{self, People};
use crate::store::Database;
use crate::wire::{Caller, Callers, Dispatcher, Failure, Kind, Limits, Registry, SignedIn, Verb};

const HOME: &str = "https://lambda.example.com";

/// All tests share its threads.
fn runtime() -> &'static Runtime {
    static RUNTIME: OnceLock<Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| Runtime::new().unwrap())
}

fn settings(folder: &TempDir) -> Settings {
    let file = folder.path().join("config/config.yaml");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, format!("address: {HOME}\n")).unwrap();
    let mut settings = load_file(&file).unwrap().0;
    // In the container's build this is a fixed path.
    settings.data_dir = folder.path().join("data");
    settings
}

fn files() -> Files {
    let page = format!("<!doctype html>{}", "shell ".repeat(200));
    Files::read(&[
        ("shell/index.html", page.as_bytes()),
        ("shell/js/a.js", "let a = 1;".repeat(200).as_bytes()),
        ("lib/host.css", b"a{}"),
        ("config/language.yaml", b"board:\n  add: Add\n"),
    ])
    .unwrap()
}

/// Real people, and with them one page and one lambda.
struct TestCallers(Arc<People>, bool);

impl Callers for TestCallers {
    fn by_key(&self, key: &str) -> Result<Caller, Failure> {
        match key {
            "page-key" => Ok(Caller::Page),
            "lambda-key" => Ok(Caller::Lambda),
            _ => Err(Failure::key_expired()),
        }
    }

    fn by_cookie(&self, cookie: &str) -> anyhow::Result<Option<SignedIn>> {
        self.0.by_cookie(cookie)
    }

    fn good_csrf(&self, signed_in: &SignedIn, token: &str) -> bool {
        self.0.good_csrf(signed_in, token)
    }

    fn is_set_up(&self) -> bool {
        self.1 || self.0.is_set_up()
    }
}

/// A running host.
struct Host {
    port: u16,
    people: Arc<People>,
    stop: Option<oneshot::Sender<()>>,
    ended: Option<JoinHandle<()>>,
    _folder: TempDir,
}

/// How far a host is.
#[derive(Clone, Copy, PartialEq)]
enum Setup {
    /// Nobody has used a link.
    New,
    /// It says it is set up, though there is nobody.
    Pretended,
}

impl Host {
    fn start(setup: Setup) -> Self {
        Self::start_with(setup, |_| {})
    }

    fn start_with(setup: Setup, change: impl FnOnce(&mut Settings)) -> Self {
        let folder = TempDir::new().unwrap();
        let mut settings = settings(&folder);
        change(&mut settings);
        let keys = HostKeys::new(Key::random());
        let database = Database::open_host(&settings.data_dir, &keys).unwrap();
        let people_settings = people::Settings {
            address: settings.address.clone(),
            data_dir: settings.data_dir.clone(),
            link_lasts: settings.link_lasts,
        };
        let people = Arc::new(People::open(people_settings, database, keys).unwrap());

        let mut registry = Registry::default();
        people.register(&mut registry);
        let verb =
            |name| Verb { name, callers: &[Kind::Page], changes: false, before_setup: false };
        registry.add(verb("test.panic"), |_, _| panic!("private details"));
        registry.add(verb("test.fail"), |_, _| bail!("private details"));
        registry.add(verb("test.slow"), |_, _| {
            sleep(Duration::from_millis(300));
            Ok(Json::from("done"))
        });
        registry.add_describe(Limits { doc: 1_000_000, call: settings.call_size, batch: 500 });
        let callers = TestCallers(Arc::clone(&people), setup == Setup::Pretended);
        let dispatcher = Dispatcher::new(registry, Arc::new(callers), &settings.address);

        let server = Arc::new(Server::new(settings, dispatcher, files()));
        let listener = runtime().block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
        let port = listener.local_addr().unwrap().port();
        let (stop, stopped) = oneshot::channel();
        let ended = runtime().spawn(server.serve(listener, async { drop(stopped.await) }));
        Self { port, people, stop: Some(stop), ended: Some(ended), _folder: folder }
    }

    /// Stops it and waits until it has.
    fn stop(&mut self) {
        if let (Some(stop), Some(ended)) = (self.stop.take(), self.ended.take()) {
            let _ = stop.send(());
            runtime().block_on(ended).unwrap();
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // Without waiting, because a test that failed should say why at once.
        drop(self.stop.take());
    }
}
