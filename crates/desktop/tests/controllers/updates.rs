use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, channel as progress_channel};

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use blake2::Blake2b512;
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
        matches!(reached_the_updater, Err(UpdateError::Updater(_))),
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
fn notes_are_short_plain_text() {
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
    for server in ["0.3.0", "0.2.9", "1.4.0", "unknown"] {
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
    assert_eq!(offer("0.3.0", "0.4.0"), UpdateOffer::None);
}

#[test]
fn packaged_install_only_gets_a_notice() {
    let (mut pc, release) = Pc::with_release("0.3.1");
    let install = pc.updater.install.clone();
    let (kind, _) = install_kind(false, install.clone());
    assert_eq!(kind, InstallKind::SelfUpdating);
    let mut elsewhere = install.clone().unwrap();
    elsewhere.RootAppDir = pc.dir.path().join("missing/app");
    let (kind, config) = install_kind(false, Some(elsewhere));
    assert!(kind == InstallKind::Packaged && config.is_none());
    assert_eq!(install_kind(false, None).0, InstallKind::Development);
    (pc.updater.kind, pc.updater.install) = install_kind(true, install);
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
