//! Which requests go through the proxy of the environment. reqwest reads the variables when a
//! client is built, so the test runs itself again in a process of its own that has them.

use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener};
use std::process::Command;
use std::sync::{Arc, Mutex};

use gridflow_client::{ApiClient, Url};

const CHILD: &str = "GRIDFLOW_TEST_BEHIND_PROXY";
const NAME: &str = "loopback_skips_the_proxy_and_remote_servers_use_it";
const HEALTH: &str =
    r#"{"status":"ok","initialized":true,"version":"0.3.0","schema_version":13,"capabilities":[]}"#;

/// An HTTP server that answers everything with `status` and `body`, and the first line of each
/// request it got.
fn listen(status: &'static str, body: &'static str) -> (SocketAddr, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let Some(Ok(first)) = lines.next() else {
                continue;
            };
            seen.lock().unwrap().push(first);
            while lines
                .next()
                .is_some_and(|line| line.is_ok_and(|line| !line.is_empty()))
            {}
            let length = body.len();
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n\
                 Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
            );
        }
    });
    (address, requests)
}

#[test]
fn loopback_skips_the_proxy_and_remote_servers_use_it() {
    if std::env::var_os(CHILD).is_some() {
        return behind_the_proxy();
    }
    for variables in [&["HTTP_PROXY", "HTTPS_PROXY"][..], &["ALL_PROXY"]] {
        let (proxy, requests) = listen("502 Bad Gateway", "");
        let mut child = Command::new(std::env::current_exe().unwrap());
        child.args(["--exact", NAME, "--nocapture"]);
        for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"] {
            child.env_remove(name).env_remove(name.to_lowercase());
        }
        child.env_remove("REQUEST_METHOD");
        for name in variables {
            child.env(name, format!("http://{proxy}"));
        }
        child.env("NO_PROXY", "direct.invalid").env(CHILD, "1");
        let output = child.output().unwrap();
        assert!(
            output.status.success(),
            "{variables:?}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            *requests.lock().unwrap(),
            [
                "GET http://gridflow.example/api/v1/health HTTP/1.1",
                "CONNECT gridflow.example:443 HTTP/1.1",
            ],
            "{variables:?}"
        );
    }
}

/// One client, moved between addresses through a clone.
fn behind_the_proxy() {
    let (server, requests) = listen("200 OK", HEALTH);
    let local = |host: &str| Url::parse(&format!("http://{host}:{}/", server.port())).unwrap();
    let client = ApiClient::new(local("127.0.0.1")).unwrap();
    let clone = client.clone();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    runtime.block_on(async {
        client.health().await.unwrap();
        for remote in [
            "http://gridflow.example/",
            "https://gridflow.example/",
            "http://direct.invalid/",
        ] {
            clone.set_base_url(Url::parse(remote).unwrap());
            client.health().await.unwrap_err();
        }
        clone.set_base_url(local("localhost"));
        client.health().await.unwrap();
    });
    assert_eq!(requests.lock().unwrap().len(), 2);
}
