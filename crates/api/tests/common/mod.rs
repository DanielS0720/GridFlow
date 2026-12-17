use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use gridflow_api::{AppState, serve};
use gridflow_store_sqlite::SqliteStore;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

pub struct TestApp {
    pub base_url: String,
    pub client: reqwest::Client,
    shutdown: Option<oneshot::Sender<()>>,
    server: Option<JoinHandle<()>>,
    dir: Option<TempDir>,
}

impl TestApp {
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
        if let Some(dir) = self.dir.take() {
            remove_dir_when_released(dir.path());
        }
    }
}

fn remove_dir_when_released(path: &Path) {
    for _ in 0..100 {
        if std::fs::remove_dir_all(path).is_ok() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub async fn spawn_app() -> TestApp {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("test.db");
    let url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let (shutdown, shutdown_signal) = oneshot::channel();
    let (ready, bound) = mpsc::channel::<SocketAddr>();
    let server = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let store = SqliteStore::connect(&url).await.unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            ready.send(listener.local_addr().unwrap()).unwrap();
            let state = AppState {
                store: Arc::new(store),
            };
            serve(listener, state, async {
                let _ = shutdown_signal.await;
            })
            .await
            .unwrap();
        });
    });
    let address = bound.recv().unwrap();
    TestApp {
        base_url: format!("http://{address}"),
        client: reqwest::Client::new(),
        shutdown: Some(shutdown),
        server: Some(server),
        dir: Some(dir),
    }
}
