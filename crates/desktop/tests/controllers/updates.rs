use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel as progress_channel};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use blake2::Blake2b512;
use minisign_verify::PublicKey;
use rcgen::{CertificateParams, KeyPair, PKCS_ED25519, PublicKeyData, SigningKey};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::PrivateKeyDer;
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

use super::*;

#[path = "../../build/update_key.rs"]
mod update_key;

const CHANNEL: &str = "win-x64";
const FEED: &str = "/latest/download/releases.win-x64.json";
const PACKAGE: &[u8] = b"the bytes of the signed package";

struct Signer {
    pair: KeyPair,
    id: [u8; 8],
}

impl Signer {
    fn new() -> Signer {
        let pair = KeyPair::generate_for(&PKCS_ED25519).unwrap();
        Signer { pair, id: [7; 8] }
    }

    fn key_file(&self) -> String {
        let key = [b"Ed", &self.id[..], self.pair.der_bytes()].concat();
        format!(
            "untrusted comment: minisign public key\n{}\n",
            BASE64.encode(key)
        )
    }

    fn key(&self) -> PublicKey {
        PublicKey::decode(&self.key_file()).unwrap()
    }

    fn sign(&self, bytes: &[u8]) -> String {
        self.sign_as(b"ED", &Blake2b512::digest(bytes))
    }

    fn sign_as(&self, algorithm: &[u8], message: &[u8]) -> String {
        let signature = self.pair.sign(message).unwrap();
        let comment = "timestamp:1\tfile:releases.json";
        let global = [&signature[..], comment.as_bytes()].concat();
        format!(
            "untrusted comment: signature\n{}\ntrusted comment: {comment}\n{}\n",
            BASE64.encode([algorithm, &self.id, &signature].concat()),
            BASE64.encode(self.pair.sign(&global).unwrap())
        )
    }
}

#[derive(Clone)]
enum Answer {
    Body(Vec<u8>),
    Redirect(String),
    Cut(Vec<u8>),
    Stall(Vec<u8>),
}

#[derive(Clone)]
struct Server {
    port: u16,
    root: String,
    answers: Arc<Mutex<HashMap<String, Answer>>>,
    requests: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn start() -> Server {
        let names = vec!["127.0.0.1".to_owned(), "localhost".to_owned()];
        let pair = KeyPair::generate().unwrap();
        let certificate = CertificateParams::new(names)
            .unwrap()
            .self_signed(&pair)
            .unwrap();
        gridflow_client::api::fx::install_crypto_provider();
        let key = PrivateKeyDer::Pkcs8(pair.serialize_der().into());
        let provider = Arc::clone(CryptoProvider::get_default().unwrap());
        let config = ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![certificate.der().clone()], key)
            .unwrap();
        let config = Arc::new(config);
        let pem = format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            BASE64.encode(certificate.der())
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = Server {
            port: listener.local_addr().unwrap().port(),
            root: pem,
            answers: Arc::default(),
            requests: Arc::default(),
        };
        let shared = server.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let connection = ServerConnection::new(config.clone()).unwrap();
                let stream = StreamOwned::new(connection, stream.unwrap());
                let server = shared.clone();
                std::thread::spawn(move || server.answer(stream));
            }
        });
        server
    }

    fn answer(&self, mut stream: impl Read + Write) {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            let mut byte = [0];
            if stream.read(&mut byte).unwrap_or(0) == 0 {
                return;
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8(head).unwrap();
        let path = head.split(' ').nth(1).unwrap().to_owned();
        self.requests.lock().unwrap().push(head);
        let answer = self.answers.lock().unwrap().get(&path).cloned();
        let mut send = |status: &str, length: usize, body: &[u8]| {
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(&[head.as_bytes(), body].concat());
            let _ = stream.flush();
        };
        match answer {
            None => send("404 Not Found", 0, b""),
            Some(Answer::Body(body)) => send("200 OK", body.len(), &body),
            Some(Answer::Redirect(to)) => send(&format!("302 Found\r\nLocation: {to}"), 0, b""),
            Some(Answer::Cut(body)) => send("200 OK", body.len(), &body[..body.len() / 2]),
            Some(Answer::Stall(body)) => {
                send("200 OK", body.len(), &body[..body.len() / 2]);
                let _ = stream.read(&mut [0]);
            }
        }
    }

    fn url(&self, host: &str) -> String {
        format!("https://{host}:{}", self.port)
    }

    fn put(&self, path: &str, answer: Answer) {
        self.answers.lock().unwrap().insert(path.into(), answer);
    }

    fn put_feed(&self, signer: &Signer, assets: &[Value]) {
        let feed = feed_json(assets);
        let signature = signer.sign(&feed).into_bytes();
        self.put(FEED, Answer::Body(feed));
        self.put(&format!("{FEED}.minisig"), Answer::Body(signature));
    }

    fn paths(&self) -> Vec<String> {
        let requests = self.requests.lock().unwrap();
        let path = |head: &String| head.split(' ').nth(1).unwrap().to_owned();
        requests.iter().map(path).collect()
    }
}

fn feed_json(assets: &[Value]) -> Vec<u8> {
    serde_json::to_vec(&json!({ "Assets": assets })).unwrap()
}

fn file_name(version: &str) -> String {
    format!("GridFlowApp-{version}-win-x64-full.nupkg")
}

fn package_path(version: &str) -> String {
    format!("/download/v{version}/{}", file_name(version))
}

fn asset(version: &str) -> Value {
    let hash = Sha256::digest(PACKAGE);
    let hash: String = hash.iter().map(|byte| format!("{byte:02X}")).collect();
    json!({
        "PackageId": "GridFlowApp",
        "Version": version,
        "Type": "Full",
        "FileName": file_name(version),
        "SHA1": "",
        "SHA256": hash,
        "Size": PACKAGE.len(),
        "NotesMarkdown": "Faster reports",
    })
}

fn with(mut asset: Value, field: &str, value: impl Into<Value>) -> Value {
    asset[field] = value.into();
    asset
}

struct Pc {
    dir: TempDir,
    server: Server,
    signer: Signer,
    updater: Updater,
}

impl Pc {
    fn new() -> Pc {
        let dir = TempDir::new().unwrap();
        let programs = dir.path().join("current");
        std::fs::create_dir(&programs).unwrap();
        std::fs::write(dir.path().join("Update.exe"), "not a program").unwrap();
        std::fs::write(
            programs.join("sq.version"),
            "<package><metadata><id>GridFlowApp</id><version>0.3.0</version>\
             <channel>win-x64</channel><mainExe>gridflow.exe</mainExe></metadata></package>",
        )
        .unwrap();
        let install = VelopackLocatorConfig {
            RootAppDir: dir.path().into(),
            UpdateExePath: dir.path().join("Update.exe"),
            PackagesDir: dir.path().join("packages"),
            ManifestPath: programs.join("sq.version"),
            CurrentBinaryDir: programs,
            IsPortable: false,
        };
        let server = Server::start();
        let signer = Signer::new();
        let address = server.url("127.0.0.1");
        let mut source = SignedSource::new(Some(&address), signer.key(), CHANNEL).unwrap();
        source.only_root = Some(server.root.clone());
        let updater = Updater {
            source,
            kind: InstallKind::SelfUpdating,
            install: Some(install),
            current: Version::new(0, 3, 0),
        };
        Pc {
            dir,
            server,
            signer,
            updater,
        }
    }

    fn with_release(version: &str) -> (Pc, Release) {
        let pc = Pc::new();
        pc.server.put_feed(&pc.signer, &[asset(version)]);
        pc.server
            .put(&package_path(version), Answer::Body(PACKAGE.to_vec()));
        let release = pc.updater.check().unwrap().unwrap();
        (pc, release)
    }

    fn download(&self, release: &Release) -> (Result<Downloaded, UpdateError>, Receiver<i16>) {
        let (progress, received) = progress_channel();
        let result = self.updater.download(release, progress, Arc::default());
        (result, received)
    }

    fn package(&self, version: &str) -> PathBuf {
        self.dir.path().join("packages").join(file_name(version))
    }

    fn packages(&self) -> Vec<String> {
        let entries = std::fs::read_dir(self.dir.path().join("packages")).unwrap();
        entries
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name != ".velopack_lock")
            .collect()
    }
}

#[test]
fn valid_feed_is_offered() {
    let pc = Pc::new();
    pc.server
        .put_feed(&pc.signer, &[asset("0.3.0"), asset("0.3.1")]);
    pc.server
        .put(&package_path("0.3.1"), Answer::Body(PACKAGE.to_vec()));
    let release = pc.updater.check_quietly().unwrap();
    assert_eq!(
        pc.updater.offer(Some(&release), None),
        UpdateOffer::Install {
            version: "0.3.1".into(),
            notes: "Faster reports".into()
        }
    );
    let (downloaded, progress) = pc.download(&release);
    downloaded.unwrap();
    assert_eq!(progress.iter().last(), Some(100));
    assert_eq!(std::fs::read(pc.package("0.3.1")).unwrap(), PACKAGE);
    assert_eq!(pc.packages(), [file_name("0.3.1")]);
    assert_eq!(
        pc.server.paths(),
        [FEED, &format!("{FEED}.minisig"), &package_path("0.3.1")]
    );
    for request in pc.server.requests.lock().unwrap().iter() {
        let headers = request.trim_end().lines().skip(1);
        let mut headers: Vec<_> = headers.map(str::to_ascii_lowercase).collect();
        headers.sort();
        let host = format!("host: 127.0.0.1:{}", pc.server.port);
        assert_eq!(headers, ["accept: */*", &host, "user-agent: gridflow"]);
    }
}

#[test]
fn tampered_unsigned_and_wrong_key_feeds_are_refused() {
    let signer = Signer::new();
    let key = signer.key();
    let feed = feed_json(&[asset("0.3.1")]);
    let signature = signer.sign(&feed);
    assert_eq!(
        verify_feed(&feed, &signature, &key).unwrap().Assets.len(),
        1
    );
    let mut tampered = feed.clone();
    tampered.push(b' ');
    let refused = [
        (&tampered, signature.clone()),
        (&feed, String::new()),
        (&feed, "<html></html>".into()),
        (&feed, Signer::new().sign(&feed)),
        (&feed, signature.replace("timestamp:1", "timestamp:2")),
        (&feed, signer.sign_as(b"Ed", &feed)),
    ];
    for (feed, signature) in refused {
        let result = verify_feed(feed, &signature, &key);
        assert!(
            matches!(result, Err(UpdateError::Signature)),
            "{signature}: {result:?}"
        );
    }

    let pc = Pc::new();
    pc.server.put_feed(&pc.signer, &[asset("0.3.1")]);
    pc.server.put(FEED, Answer::Body(tampered));
    assert!(matches!(pc.updater.check(), Err(UpdateError::Signature)));
    let missing = format!("{FEED}.minisig");
    pc.server.answers.lock().unwrap().remove(&missing);
    assert!(matches!(pc.updater.check(), Err(UpdateError::Network(_))));
}

#[test]
fn feed_without_sha256_is_refused() {
    let signer = Signer::new();
    let good = || asset("0.3.1");
    let mut without = good();
    without.as_object_mut().unwrap().remove("SHA256");
    let refused = [
        without,
        with(good(), "SHA256", ""),
        with(good(), "SHA256", "A".repeat(63)),
        with(good(), "SHA256", "g".repeat(64)),
        with(good(), "Size", 0),
        with(good(), "FileName", ""),
        with(good(), "FileName", ".."),
        with(good(), "FileName", "../update.nupkg"),
        with(good(), "FileName", r"..\update.nupkg"),
        with(good(), "FileName", "C:update.nupkg"),
        with(good(), "Version", "latest"),
        with(good(), "Version", "0.3.1+1"),
    ];
    for asset in refused {
        let feed = feed_json(&[good(), asset.clone()]);
        let result = verify_feed(&feed, &signer.sign(&feed), &signer.key());
        assert!(matches!(result, Err(UpdateError::Feed(_))), "{asset}");
    }
    let page = b"<html></html>";
    let result = verify_feed(page, &signer.sign(page), &signer.key());
    assert!(matches!(result, Err(UpdateError::Feed(_))));
}

#[test]
fn signed_feed_of_another_program_or_channel_is_refused() {
    let pc = Pc::new();
    let good = || asset("0.3.1");
    for asset in [
        with(good(), "PackageId", "OtherApp"),
        with(good(), "FileName", "GridFlowApp-0.3.1-osx-x64-full.nupkg"),
        with(good(), "FileName", "GridFlowApp-0.3.1-full.nupkg"),
        with(good(), "FileName", file_name("0.3.2")),
        with(good(), "Type", "Delta"),
        with(good(), "Type", "Installer"),
    ] {
        pc.server.put_feed(&pc.signer, std::slice::from_ref(&asset));
        let result = pc.updater.check();
        assert!(matches!(result, Err(UpdateError::Feed(_))), "{asset}");
    }
}

#[test]
fn package_with_another_hash_is_not_applied() {
    let (pc, release) = Pc::with_release("0.3.1");
    let other = PACKAGE.to_ascii_uppercase();
    let path = package_path("0.3.1");
    for answer in [
        Answer::Body(other.clone()),
        Answer::Body([PACKAGE, b"!"].concat()),
        Answer::Body(PACKAGE[1..].to_vec()),
        Answer::Cut(PACKAGE.to_vec()),
    ] {
        pc.server.put(&path, answer);
        pc.download(&release).0.unwrap_err();
        assert!(pc.packages().is_empty());
    }
    pc.server.put(&path, Answer::Body(other.clone()));
    let result = pc.download(&release).0;
    assert!(matches!(result, Err(UpdateError::Package)), "{result:?}");

    pc.server.put(&path, Answer::Body(PACKAGE.to_vec()));
    std::fs::write(pc.package("0.3.1"), &other).unwrap();
    let downloaded = pc.download(&release).0.unwrap();
    assert_eq!(std::fs::read(pc.package("0.3.1")).unwrap(), PACKAGE);
    let requests = pc.server.paths().len();
    pc.download(&release).0.unwrap();
    assert_eq!(pc.server.paths().len(), requests);
    let reached_the_updater = pc.updater.apply(&downloaded);
    assert!(
        matches!(
            reached_the_updater,
            Err(UpdateError::Updater(_) | UpdateError::File(_))
        ),
        "{reached_the_updater:?}"
    );

    std::fs::write(pc.package("0.3.1"), &other).unwrap();
    let result = pc.updater.apply(&downloaded);
    assert!(matches!(result, Err(UpdateError::Package)), "{result:?}");
    assert!(pc.packages().is_empty());
}

#[cfg(windows)]
#[test]
fn checked_package_cannot_be_changed_while_it_is_open() {
    let (pc, release) = Pc::with_release("0.3.1");
    let downloaded = pc.download(&release).0.unwrap();
    let path = pc.package("0.3.1");
    let open = open_checked(&path, &downloaded.asset).unwrap();
    std::fs::write(&path, "other").unwrap_err();
    std::fs::remove_file(&path).unwrap_err();
    std::fs::rename(&path, pc.dir.path().join("moved")).unwrap_err();
    assert_eq!(std::fs::read(&path).unwrap(), PACKAGE);
    drop(open);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn older_or_equal_version_is_ignored() {
    let pc = Pc::new();
    pc.server.put_feed(
        &pc.signer,
        &[asset("0.2.9"), asset("0.3.0"), asset("0.3.0-rc.1")],
    );
    assert!(pc.updater.check().unwrap().is_none());
    pc.server.put_feed(&pc.signer, &[]);
    assert!(pc.updater.check().unwrap().is_none());
    pc.server.put_feed(
        &pc.signer,
        &[asset("0.3.9"), asset("0.3.10"), asset("0.3.10-rc.1")],
    );
    let release = pc.updater.check().unwrap().unwrap();
    assert_eq!(release.available().version, "0.3.10");

    for (current, new) in [
        ("0.3.0", "0.2.9"),
        ("0.3.0", "0.3.0"),
        ("0.3.0", "latest"),
        ("unknown", "0.3.1"),
    ] {
        let offer = offer_of(current, new, InstallKind::SelfUpdating, None);
        assert_eq!(offer, UpdateOffer::None, "{current} {new}");
    }
}

fn offer_of(current: &str, new: &str, kind: InstallKind, server: Option<&str>) -> UpdateOffer {
    let available = Available {
        version: new.into(),
        notes: String::new(),
    };
    decide(current, Some(&available), kind, server)
}

#[test]
fn a_version_to_try_is_only_for_who_runs_one() {
    let mut pc = Pc::new();
    pc.server
        .put_feed(&pc.signer, &[asset("0.3.1"), asset("0.4.0-rc.2")]);
    let newest = |pc: &Pc| pc.updater.check().unwrap().unwrap().available.version;
    assert_eq!(newest(&pc), "0.3.1");
    pc.updater.current = Version::parse("0.4.0-rc.1").unwrap();
    assert_eq!(newest(&pc), "0.4.0-rc.2");
    pc.server
        .put_feed(&pc.signer, &[asset("0.4.0-rc.2"), asset("0.4.0")]);
    assert_eq!(newest(&pc), "0.4.0");
}

#[test]
fn notes_are_kept_short_and_clean() {
    let pc = Pc::new();
    let long = with(asset("0.3.1"), "NotesMarkdown", "é".repeat(100_000));
    pc.server.put_feed(&pc.signer, &[long]);
    let notes = pc.updater.check().unwrap().unwrap().available.notes;
    assert_eq!(notes.chars().count(), feed::MAX_NOTES);
    assert!(notes.ends_with("é…"));
    let control = with(asset("0.3.1"), "NotesMarkdown", "\n one\r\n\u{1b}[31mtwo\n");
    pc.server.put_feed(&pc.signer, &[control]);
    let notes = pc.updater.check().unwrap().unwrap().available.notes;
    assert_eq!(notes, "one\n[31mtwo");
}

#[test]
fn offline_and_html_answers_are_quiet() {
    let pc = Pc::new();
    assert!(matches!(pc.updater.check(), Err(UpdateError::Network(_))));
    assert!(pc.updater.check_quietly().is_none());

    let page = Answer::Body(b"<!DOCTYPE html><html></html>".to_vec());
    pc.server.put(FEED, page.clone());
    pc.server.put(&format!("{FEED}.minisig"), page);
    assert!(matches!(pc.updater.check(), Err(UpdateError::Signature)));
    assert!(pc.updater.check_quietly().is_none());

    pc.server
        .put(FEED, Answer::Body(vec![b' '; 1024 * 1024 + 1]));
    assert!(matches!(pc.updater.check(), Err(UpdateError::Network(_))));

    let mut offline = pc.updater.clone();
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("https://{}", closed.local_addr().unwrap());
    drop(closed);
    offline.source = SignedSource::new(Some(&address), pc.signer.key(), CHANNEL).unwrap();
    assert!(matches!(offline.check(), Err(UpdateError::Network(_))));
    assert!(offline.check_quietly().is_none());
    assert_eq!(offline.offer(None, None), UpdateOffer::None);
}

#[test]
fn only_https_is_used() {
    for address in [
        "http://github.com/DanielS0720/GridFlow/releases/",
        "http://127.0.0.1:8080/",
        "file:///releases/",
        "https://user:password@example.com/",
        "https://example.com/?a=1",
        "releases",
        "",
    ] {
        let result = source::base_url(address);
        assert!(matches!(result, Err(UpdateError::Address)), "{address}");
    }
    let base = source::base_url("https://example.com/releases").unwrap();
    assert_eq!(base.as_str(), "https://example.com/releases/");

    let pc = Pc::new();
    let plain = TcpListener::bind("127.0.0.1:0").unwrap();
    plain.set_nonblocking(true).unwrap();
    let to_plain = format!("http://{}{FEED}", plain.local_addr().unwrap());
    pc.server.put(FEED, Answer::Redirect(to_plain));
    assert!(matches!(pc.updater.check(), Err(UpdateError::NotHttps)));
    assert!(plain.accept().is_err());

    pc.server.put(FEED, Answer::Redirect(FEED.into()));
    assert!(matches!(pc.updater.check(), Err(UpdateError::Network(_))));
    assert_eq!(pc.server.paths().len(), 1 + 6);

    let feed = feed_json(&[asset("0.3.1")]);
    let signature = pc.signer.sign(&feed).into_bytes();
    let elsewhere = pc.server.url("localhost");
    pc.server
        .put(FEED, Answer::Redirect(format!("{elsewhere}/stored")));
    pc.server.put("/stored", Answer::Body(feed));
    pc.server
        .put(&format!("{FEED}.minisig"), Answer::Body(signature));
    assert!(pc.updater.check().unwrap().is_some());

    let mut stranger = pc.updater.clone();
    stranger.source.only_root = None;
    assert!(matches!(stranger.check(), Err(UpdateError::Network(_))));
}

#[test]
fn loopback_skips_the_proxy() {
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "update::tests::valid_feed_is_offered"])
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("ALL_PROXY", "http://127.0.0.1:9")
        .env_remove("NO_PROXY")
        .env_remove("no_proxy")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
}

#[test]
fn cancelled_download_stops_and_can_start_again() {
    let (pc, release) = Pc::with_release("0.3.1");
    let path = package_path("0.3.1");
    pc.server.put(&path, Answer::Stall(PACKAGE.to_vec()));
    let cancel = Arc::new(AtomicBool::new(false));
    let (progress, received) = progress_channel();
    let result = std::thread::scope(|scope| {
        let download = scope.spawn(|| pc.updater.download(&release, progress, cancel.clone()));
        assert!(received.recv().unwrap() < 100);
        cancel.store(true, Ordering::Relaxed);
        download.join().unwrap()
    });
    assert!(matches!(result, Err(UpdateError::Cancelled)), "{result:?}");
    assert!(pc.packages().is_empty());
    pc.server.put(&path, Answer::Body(PACKAGE.to_vec()));
    pc.download(&release).0.unwrap();
}

#[test]
fn server_mode_never_offers_an_incompatible_version() {
    let offer = |new, server| offer_of("0.3.0", new, InstallKind::SelfUpdating, Some(server));
    for server in ["0.3.0", "0.2.9"] {
        assert_eq!(
            offer("0.4.0", server),
            UpdateOffer::ServerFirst {
                version: "0.4.0".into(),
                server: server.into()
            }
        );
    }
    for (new, server) in [("0.3.1", "0.3.0"), ("0.4.0", "0.4.7")] {
        assert!(matches!(offer(new, server), UpdateOffer::Install { .. }));
    }
    for (new, server) in [
        ("0.3.0", "0.4.0"),
        ("0.4.0", "0.5.0"),
        ("0.4.0", "1.4.0"),
        ("0.4.0", "unknown"),
    ] {
        assert_eq!(offer(new, server), UpdateOffer::None, "{new} {server}");
    }
}

#[test]
fn packaged_install_only_gets_a_notice() {
    let (mut pc, release) = Pc::with_release("0.3.1");
    let install = pc.updater.install.clone();
    let (kind, _) = install_kind(false, install.clone(), Some(pc.dir.path()));
    assert_eq!(kind, InstallKind::SelfUpdating);
    let mut elsewhere = install.clone().unwrap();
    elsewhere.RootAppDir = pc.dir.path().join("missing/app");
    let (kind, config) = install_kind(false, Some(elsewhere), Some(pc.dir.path()));
    assert!(kind == InstallKind::Packaged && config.is_none());
    assert_eq!(install_kind(false, None, None).0, InstallKind::Development);
    (pc.updater.kind, pc.updater.install) = install_kind(true, install, Some(pc.dir.path()));
    assert_eq!(
        pc.updater.offer(Some(&release), None),
        UpdateOffer::Notice {
            version: "0.3.1".into()
        }
    );
    let result = pc.download(&release).0;
    assert!(matches!(result, Err(UpdateError::NotInstalled)));

    let requests = pc.server.paths().len();
    pc.updater.kind = InstallKind::Development;
    assert!(pc.updater.check().unwrap().is_none());
    assert_eq!(pc.server.paths().len(), requests);
    let offer = offer_of("0.3.0", "0.3.1", InstallKind::Development, None);
    assert_eq!(offer, UpdateOffer::None);
}

#[test]
fn only_ed25519_keys_and_signatures_are_accepted() {
    let published = "U0ydTozIP3s57PgrY/1q9ZDA1h28+6Yg2Omth5KCXI18cSA/YcLZe3ks";
    let file = format!("untrusted comment: minisign public key\n{published}\n");
    let error = update_key::public_key(&file).unwrap_err();
    assert!(error.contains("minisign -G -E"), "{error}");
    assert!(matches!(feed::parse_key(published), Err(UpdateError::Off)));
    let good = update_key::public_key(&Signer::new().key_file()).unwrap();
    feed::parse_key(&good).unwrap();

    let key = "U0wBI0VniavN7yAhIiMkJSYnKCkqKywtLi+ZDOYph5KxKIRqjko6aJVM";
    let key = PublicKey::from_base64(key).unwrap();
    let signature = include_str!("../fixtures/slh-dsa.minisig");
    let decoded = minisign_verify::Signature::decode(signature).unwrap();
    key.verify(b"test", &decoded, false).unwrap();
    let result = verify_feed(b"test", signature, &key);
    assert!(matches!(result, Err(UpdateError::Signature)), "{result:?}");
}

#[test]
fn a_list_signed_by_the_release_script_is_accepted() {
    let feed = include_bytes!("../fixtures/signed-feed/releases.linux-x64.json");
    let signature = include_str!("../fixtures/signed-feed/releases.linux-x64.json.minisig");
    let key = include_str!("../fixtures/signed-feed/update-key.pub");
    let key = feed::parse_key(&update_key::public_key(key).unwrap()).unwrap();
    let list = verify_feed(feed, signature, &key).unwrap();
    feed::check_identity(&list, "linux-x64").unwrap();
    assert_eq!(list.Assets.len(), 1);
    let result = verify_feed(&feed[1..], signature, &key);
    assert!(matches!(result, Err(UpdateError::Signature)), "{result:?}");
}

#[test]
fn download_checks_what_ends_up_on_disk() {
    let pc = Pc::new();
    let asset: VelopackAsset = serde_json::from_value(asset("0.3.1")).unwrap();
    let path = pc.dir.path().join("package.nupkg");
    let result = checked_package(&path, &asset, || Ok(std::fs::write(&path, "other")?));
    assert!(matches!(result, Err(UpdateError::Package)), "{result:?}");
    assert!(!path.exists());
    checked_package(&path, &asset, || Ok(std::fs::write(&path, PACKAGE)?)).unwrap();
    checked_package(&path, &asset, || panic!("it is already there")).unwrap();
}

#[test]
fn a_slow_name_lookup_does_not_delay_the_end() {
    let pc = Pc::new();
    for cancelled in [false, true] {
        let source = pc.updater.source.for_download(Arc::new(cancelled.into()));
        let (release, lookup) = progress_channel::<()>();
        let start = Instant::now();
        let result = source.wait(Duration::from_millis(50), async |_| {
            let slow = tokio::task::spawn_blocking(move || {
                let _ = lookup.recv_timeout(Duration::from_secs(5));
            });
            tokio::task::yield_now().await;
            let _ = slow.await;
            Ok(())
        });
        assert!(start.elapsed() < Duration::from_secs(4));
        match result {
            Err(UpdateError::Cancelled) => assert!(cancelled),
            Err(UpdateError::Network(text)) => assert!(!cancelled && text == "timeout"),
            other => panic!("{other:?}"),
        }
        drop(release);
    }
}

#[test]
fn error_texts_have_no_paths() {
    let secret = PathBuf::from("/home/maria/packages");
    let io = || std::io::Error::other("cannot open /home/maria/packages");
    let paths = crate::paths::path_error(&secret, io());
    let errors = [
        updater_error(velopack::Error::FileNotFound(secret.clone())),
        updater_error(velopack::Error::SizeInvalid(secret.clone(), 1, 2)),
        updater_error(velopack::Error::Io(io())),
        updater_error(velopack::Error::NotInstalled("/home/maria".into())),
        updater_error(velopack::Error::Other("/home/maria".into())),
        folder::folder_error(paths),
        folder::folder_error(crate::paths::PathsError::NotWritable(secret)),
        UpdateError::from(io()),
    ];
    for error in errors {
        let text = format!("{error} {error:?}");
        assert!(!text.contains("maria"), "{text}");
    }
}

#[cfg(unix)]
#[test]
fn packages_folder_must_be_private() {
    use std::os::unix::fs::{PermissionsExt, chown, symlink};
    let set_mode = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let dir = TempDir::new().unwrap();
    let base = dir.path().canonicalize().unwrap();
    let folder = base.join("cache/gridflow/updates");
    assert_eq!(private_folder(&folder).unwrap(), folder);
    for made in [&folder, &base.join("cache")] {
        assert_eq!(made.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    }
    let link = base.join("link");
    symlink(&folder, &link).unwrap();
    assert_eq!(private_folder(&link).unwrap(), folder);
    for (changed, mode, back) in [
        (&folder, 0o777, 0o700),
        (&folder, 0o1777, 0o700),
        (&folder, 0o720, 0o700),
        (&base.join("cache"), 0o777, 0o700),
        (&base.join("cache"), 0o707, 0o700),
    ] {
        set_mode(changed, mode);
        for name in [&folder, &link] {
            let result = private_folder(name);
            assert!(matches!(result, Err(UpdateError::Folder)), "{mode:o}");
        }
        set_mode(changed, back);
    }
    set_mode(&base.join("cache"), 0o770);
    let look = folder::look(&base.join("cache")).unwrap();
    let (users, groups) = (Path::new("/etc/passwd"), Path::new("/etc/group"));
    let private_group = folder::private_group_in(look.owner, users, groups);
    let accepted = private_folder(&folder).is_ok();
    assert_eq!(accepted, private_group == Some(look.group));
    set_mode(&base.join("cache"), 0o1777);
    private_folder(&folder).unwrap();
    if chown(&folder, Some(12345), None).is_ok() {
        assert!(matches!(private_folder(&folder), Err(UpdateError::Folder)));
        chown(&folder, Some(0), None).unwrap();
        chown(base.join("cache"), Some(12345), None).unwrap();
        assert!(matches!(private_folder(&folder), Err(UpdateError::Folder)));
    }

    let look = folder::look(&folder).unwrap();
    assert_eq!(look.mode & 0o777, 0o700);
    folder::look(&link).unwrap_err();
    let file = base.join("file");
    std::fs::write(&file, "").unwrap();
    folder::look(&file).unwrap_err();
}

#[cfg(unix)]
#[test]
fn folders_above_may_be_writable_by_a_private_group_only() {
    let (me, root, other) = (1000, 0, 1001);
    let (mine, shared) = (1000, 100);
    let private = |group: Option<u32>, folders: &[(u32, u32, u32)]| {
        let folders: Vec<_> = folders
            .iter()
            .map(|&(owner, group, mode)| folder::Folder { owner, group, mode })
            .collect();
        folder::is_private(me, group, &folders)
    };
    let own = (me, mine, 0o700);
    for known in [None, Some(mine)] {
        assert!(private(known, &[own, (root, 0, 0o1777), (root, 0, 0o755)]));
        for refused in [
            &[(other, mine, 0o700), (root, 0, 0o755)][..],
            &[(root, mine, 0o700), (root, 0, 0o755)],
            &[(me, mine, 0o770), (root, 0, 0o755)],
            &[own, (other, mine, 0o755)],
            &[own, (other, mine, 0o775)],
            &[own, (me, shared, 0o775)],
            &[own, (root, 0, 0o775)],
            &[own, (me, mine, 0o777)],
            &[own, (me, mine, 0o757)],
            &[],
        ] {
            assert!(!private(known, refused), "{known:?} {refused:?}");
        }
    }
    let cache = [own, (me, mine, 0o775), (me, mine, 0o750), (root, 0, 0o755)];
    assert!(private(Some(mine), &cache));
    assert!(!private(None, &cache));
}

#[cfg(unix)]
#[test]
fn private_group_is_proved_from_the_account_files() {
    let passwd = "root:x:0:0:root:/root:/bin/bash\n\
                  maria:x:1000:1000:Maria,,,:/home/maria:/bin/bash\n\
                  jose:x:1001:1001::/home/jose:/bin/bash\n";
    let group = "root:x:0:\nusers:x:100:maria,jose\nmaria:x:1000:\njose:x:1001:\n";
    let proved = |passwd: &str, group: &str| folder::private_group(1000, passwd, group);
    assert_eq!(proved(passwd, group), Some(1000));
    let itself = group.replace("maria:x:1000:", "maria:x:1000:maria");
    assert_eq!(proved(passwd, &itself), Some(1000));

    for (from, to) in [
        ("maria:x:1000:\n", "maria:x:1000:jose\n"),
        ("maria:x:1000:\n", "maria:x:1000:maria,jose\n"),
        ("maria:x:1000:\n", "family:x:1000:\n"),
        ("maria:x:1000:\n", ""),
        ("maria:x:1000:\n", "maria:x:1000\n"),
        ("maria:x:1000:\n", "maria:x:1000:\nstaff:x:1000:jose\n"),
        ("jose:x:1001:\n", "+:::\n"),
    ] {
        let group = group.replace(from, to);
        assert_eq!(proved(passwd, &group), None, "{group}");
    }
    for (from, to) in [
        ("jose:x:1001:1001", "jose:x:1001:1000"),
        ("maria:x:1000:1000", "maria:x:1000:100"),
        ("maria:x:1000:1000", "maria:x:1002:1000"),
        ("jose:x:1001:1001", "jose:x:1000:1001"),
        ("jose:x:1001:1001", "jose:x:1001:many"),
        ("jose:x:1001:1001", "+:x::"),
        ("jose:x:1001:1001::/home/jose:/bin/bash", "jose"),
    ] {
        let passwd = passwd.replace(from, to);
        assert_eq!(proved(&passwd, group), None, "{passwd}");
    }
    assert_eq!(proved("", group), None);
    assert_eq!(proved(passwd, ""), None);

    let dir = TempDir::new().unwrap();
    let (users, groups) = (dir.path().join("passwd"), dir.path().join("group"));
    let read = || folder::private_group_in(1000, &users, &groups);
    assert_eq!(read(), None);
    std::fs::write(&users, passwd).unwrap();
    assert_eq!(read(), None);
    std::fs::write(&groups, group).unwrap();
    assert_eq!(read(), Some(1000));
    std::fs::write(&users, b"\xff").unwrap();
    assert_eq!(read(), None);
}

#[test]
fn install_that_cannot_work_is_a_notice() {
    let (mut pc, release) = Pc::with_release("0.3.1");
    let install = pc.updater.install.clone().unwrap();
    std::fs::write(&install.PackagesDir, "not a folder").unwrap();
    let own = Some(pc.dir.path());
    let (kind, config) = install_kind(false, Some(install.clone()), own);
    assert!(config.is_none());
    pc.updater.kind = kind;
    let offer = pc.updater.offer(Some(&release), None);
    assert!(matches!(offer, UpdateOffer::Notice { .. }), "{offer:?}");

    std::fs::remove_file(&install.PackagesDir).unwrap();
    let kind = |own| install_kind(false, Some(install.clone()), own).0;
    assert_eq!(kind(own), InstallKind::SelfUpdating);
    if cfg!(windows) {
        let other = TempDir::new().unwrap();
        assert_eq!(kind(Some(other.path())), InstallKind::Packaged);
        assert_eq!(kind(None), InstallKind::Packaged);
        assert!(own_folder().unwrap().is_dir());
    }
}

#[cfg(unix)]
#[test]
fn a_program_of_another_account_only_gets_a_notice() {
    use std::os::unix::fs::{PermissionsExt, chown};
    let pc = Pc::new();
    let root = pc.dir.path().join("GridFlow.app");
    std::fs::create_dir(&root).unwrap();
    let mut install = pc.updater.install.clone().unwrap();
    install.RootAppDir = root.clone();
    let kind = || install_kind(false, Some(install.clone()), None).0;
    assert_eq!(kind(), InstallKind::SelfUpdating);
    let set_mode =
        |mode| std::fs::set_permissions(&root, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o555);
    assert_eq!(kind(), InstallKind::Packaged);
    set_mode(0o755);
    if chown(&root, Some(12345), None).is_ok() {
        assert_eq!(kind(), InstallKind::Packaged);
    }
    assert!(folder::can_move(501, 501, 0o755));
    assert!(!folder::can_move(501, 502, 0o777));
    assert!(!folder::can_move(501, 0, 0o775));
}

const HOOK_ARGUMENTS: &str = "GRIDFLOW_TEST_HOOK_ARGUMENTS";
const INSTALLED_REPORT: &str = "GRIDFLOW_TEST_INSTALLED_REPORT";

#[test]
fn only_the_velopack_installation_of_this_program_is_found() {
    if let Some(report) = std::env::var_os(INSTALLED_REPORT) {
        if std::env::var_os(HOOK_ARGUMENTS).is_some() {
            let packages = installed().unwrap().PackagesDir;
            std::fs::create_dir_all(packages.parent().unwrap()).unwrap();
            std::fs::write(&packages, "not a folder").unwrap();
            answer_velopack(vec!["--veloapp-updated".into(), "0.3.1".into()]);
        }
        let found = installed().map(|found| (found.RootAppDir, found.PackagesDir));
        std::fs::write(report, serde_json::to_vec(&found).unwrap()).unwrap();
        return;
    }
    let ours = channel().unwrap();
    for (id, channel, expected) in [
        (PACKAGE_ID, ours, true),
        ("OtherApp", ours, false),
        (PACKAGE_ID, "beta", false),
    ] {
        let dir = TempDir::new().unwrap();
        let base = dir.path();
        let image = base.join("GridFlow.AppImage");
        std::fs::write(&image, "").unwrap();
        let (programs, updater, root) = if cfg!(windows) {
            let updater = base.join("Update.exe");
            (base.join("current"), updater, base.to_path_buf())
        } else if cfg!(target_os = "macos") {
            let programs = base.join("GridFlow.app/Contents/MacOS");
            let updater = programs.join("UpdateMac");
            (programs, updater, base.join("GridFlow.app"))
        } else {
            let programs = base.join("mount/usr/bin");
            let updater = programs.join("UpdateNix");
            (programs, updater, image.clone())
        };
        std::fs::create_dir_all(&programs).unwrap();
        std::fs::write(updater, "").unwrap();
        let manifest = format!(
            "<package><metadata><id>{id}</id><version>0.3.0</version>\
             <channel>{channel}</channel><mainExe>gridflow</mainExe></metadata></package>"
        );
        std::fs::write(programs.join("sq.version"), manifest).unwrap();
        let this = std::env::current_exe().unwrap();
        let program = programs.join(this.file_name().unwrap());
        if std::fs::hard_link(&this, &program).is_err() {
            std::fs::copy(&this, &program).unwrap();
        }
        let report = base.join("report.json");
        let test = "only_the_velopack_installation_of_this_program_is_found";
        let mut command = Command::new(&program);
        command
            .args(["--exact", &format!("update::tests::{test}")])
            .env(INSTALLED_REPORT, &report)
            .env("APPIMAGE", &image)
            .env("HOME", base)
            .env("XDG_CACHE_HOME", base.join("cache"));
        let output = command.output().unwrap();
        assert!(output.status.success(), "{output:?}");
        let found: Option<(PathBuf, PathBuf)> =
            serde_json::from_slice(&std::fs::read(&report).unwrap()).unwrap();
        assert_eq!(found.is_some(), expected, "{id} {channel}");
        let Some((found_root, packages)) = found else {
            continue;
        };
        assert_eq!(
            found_root.canonicalize().unwrap(),
            root.canonicalize().unwrap()
        );
        if cfg!(target_os = "linux") {
            assert_eq!(packages, base.join("cache/gridflow/updates"));
        } else {
            assert!(packages.ends_with("packages"), "{packages:?}");
        }
        std::fs::remove_file(&report).unwrap();
        let output = command.env(HOOK_ARGUMENTS, "1").output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert!(!report.exists(), "the app went on after the hook");
    }
}

#[test]
fn malformed_key_and_certificate_files_stop_the_build() {
    let good = Signer::new().key_file();
    let line = update_key::public_key(&good).unwrap();
    PublicKey::from_base64(&line).unwrap();
    let cut = &good[..good.len() - 9];
    for text in ["", "untrusted comment: only\n", &line, cut, "a\nb\n"] {
        update_key::public_key(text).unwrap_err();
    }
    let certificate = "-----BEGIN CERTIFICATE-----\n";
    update_key::one_certificate(certificate).unwrap();
    update_key::one_certificate("").unwrap_err();
    update_key::one_certificate(&certificate.repeat(2)).unwrap_err();
}

#[test]
fn only_one_tls_stack_is_linked() {
    let lock = include_str!("../../../../Cargo.lock");
    for name in ["aws-lc-rs", "aws-lc-sys", "native-tls", "openssl-sys"] {
        assert!(!lock.contains(&format!("name = \"{name}\"")), "{name}");
    }
}
