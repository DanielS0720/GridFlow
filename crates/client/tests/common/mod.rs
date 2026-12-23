#![allow(
    dead_code,
    reason = "each test binary uses a different part of this module"
)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::mpsc;
use std::thread::JoinHandle;

use gridflow_api::clock::SystemClock;
use gridflow_api::routes::setup::{Locale, SetupRequest};
use gridflow_api::{
    AppState, BackupLimiter, LoginLimiter, RenderLimiter, SetupGate, TrustedProxies, open_store,
    serve,
};
use gridflow_client::ApiClient;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use url::Url;

pub const OWNER_USERNAME: &str = "daniel";
pub const OWNER_PASSWORD: &str = "correct horse battery";

pub struct TestServer {
    pub url: Url,
    shutdown: Option<oneshot::Sender<()>>,
    server: Option<JoinHandle<()>>,
    _dir: TempDir,
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(shutdown) = self.shutdown.take() {
            let _ = shutdown.send(());
        }
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
    }
}

pub async fn spawn_api() -> TestServer {
    spawn_api_with(RenderLimiter::default()).await
}

pub async fn spawn_api_with(render: RenderLimiter) -> TestServer {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("test.db");
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let (shutdown, shutdown_signal) = oneshot::channel();
    let (ready, bound) = mpsc::channel::<SocketAddr>();
    let server = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let store = open_store(&database_url).await.unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            ready.send(listener.local_addr().unwrap()).unwrap();
            let state = AppState {
                store,
                fx: None,
                clock: Arc::new(SystemClock),
                render,
                backup: BackupLimiter::default(),
                login: LoginLimiter::default(),
                trusted_proxies: TrustedProxies::default(),
                setup: SetupGate::Open,
            };
            serve(listener, state, async {
                let _ = shutdown_signal.await;
            })
            .await
            .unwrap();
        });
    });
    let address = bound.recv().unwrap();
    TestServer {
        url: Url::parse(&format!("http://{address}/")).unwrap(),
        shutdown: Some(shutdown),
        server: Some(server),
        _dir: dir,
    }
}

pub fn setup_request() -> SetupRequest {
    SetupRequest {
        business_name: "Acme Supplies".into(),
        base_currency: "MXN".into(),
        username: OWNER_USERNAME.into(),
        display_name: "Daniel Suarez".into(),
        password: OWNER_PASSWORD.into(),
        locale: Locale::Es,
        setup_code: None,
    }
}

pub fn req<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

pub async fn owner(server: &TestServer) -> ApiClient {
    let client = ApiClient::new(server.url.clone()).unwrap();
    client.setup(&setup_request()).await.unwrap();
    client.login(OWNER_USERNAME, OWNER_PASSWORD).await.unwrap();
    client
}
