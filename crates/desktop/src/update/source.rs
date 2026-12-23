//! Where updates come from: the signed list of packages and the packages, over HTTPS only.

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use gridflow_client::is_loopback;
use minisign_verify::PublicKey;
use reqwest::header::LOCATION;
use reqwest::redirect::Policy;
use reqwest::{Client, ClientBuilder, Response};
use sha2::{Digest, Sha256};
use url::Url;
use velopack::bundle::Manifest;
use velopack::sources::UpdateSource;
use velopack::{VelopackAsset, VelopackAssetFeed};

use super::feed::{check_identity, verify_feed};
use super::{PACKAGE_ID, UpdateError};

const RELEASES_URL: &str = "https://github.com/DanielS0720/GridFlow/releases/";
/// Says what the program is and nothing about who runs it.
const USER_AGENT: &str = "GridFlow";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest wait for the next bytes of an answer.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const FEED_TIMEOUT: Duration = Duration::from_secs(30);
const PACKAGE_TIMEOUT: Duration = Duration::from_secs(60 * 60);
const MAX_FEED_BYTES: u64 = 1024 * 1024;
const MAX_SIGNATURE_BYTES: u64 = 4 * 1024;
const MAX_REDIRECTS: usize = 5;

/// The releases of GridFlow, believed only when the update key signed them.
///
/// The addresses have the layout of GitHub Releases under one base: the list of packages and its
/// `.minisig` in `latest/download/`, the packages in `download/v<version>/`.
///
/// Its methods wait for the network: call them from a thread that may block (for example inside
/// `spawn_blocking`), never from async code.
#[derive(Clone)]
pub struct SignedSource {
    base: Url,
    key: PublicKey,
    channel: &'static str,
    cancel: Arc<AtomicBool>,
    /// Why the last download failed: Velopack's own error type cannot carry it.
    failure: Arc<Mutex<Option<UpdateError>>>,
    /// The only root certificate to trust, instead of the system's. This field exists in the unit
    /// tests and in the builds made with `GRIDFLOW_UPDATE_KEY_FILE`, never in a normal build.
    #[cfg(any(test, gridflow_update_test_build))]
    pub(super) only_root: Option<String>,
}

impl SignedSource {
    /// The releases of `channel` on GitHub, or at `address` when there is one.
    pub(super) fn new(
        address: Option<&str>,
        key: PublicKey,
        channel: &'static str,
    ) -> Result<SignedSource, UpdateError> {
        Ok(SignedSource {
            base: base_url(address.unwrap_or(RELEASES_URL))?,
            key,
            channel,
            cancel: Arc::default(),
            failure: Arc::default(),
            #[cfg(gridflow_update_test_build)]
            only_root: super::EXTRA_ROOT.map(str::to_owned),
            #[cfg(all(test, not(gridflow_update_test_build)))]
            only_root: None,
        })
    }

    /// The same source for one download, which stops soon after `cancel` becomes true.
    pub(super) fn for_download(&self, cancel: Arc<AtomicBool>) -> SignedSource {
        SignedSource {
            cancel,
            failure: Arc::default(),
            ..self.clone()
        }
    }

    /// Why the last download failed, once.
    pub(super) fn take_failure(&self) -> Option<UpdateError> {
        self.failure
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    /// The list of packages, if it has a valid signature and is for this program and channel.
    pub(super) fn feed(&self) -> Result<VelopackAssetFeed, UpdateError> {
        let name = format!("latest/download/releases.{}.json", self.channel);
        let json_url = self.url(&name)?;
        let signature_url = self.url(&format!("{name}.minisig"))?;
        let (mut json, mut signature) = (Vec::new(), Vec::new());
        self.wait(FEED_TIMEOUT, async |http| {
            http.get(json_url, MAX_FEED_BYTES, &mut json, |_| {})
                .await?;
            http.get(signature_url, MAX_SIGNATURE_BYTES, &mut signature, |_| {})
                .await
        })?;
        let signature = String::from_utf8(signature).map_err(|_| UpdateError::Signature)?;
        let feed = verify_feed(&json, &signature, &self.key)?;
        check_identity(&feed, self.channel)?;
        Ok(feed)
    }

    /// Downloads `asset` to `file` and checks it against its signed size and SHA-256. A file that
    /// fails, or a part of one, is deleted.
    fn package(
        &self,
        asset: &VelopackAsset,
        file: &Path,
        progress: Option<&Sender<i16>>,
    ) -> Result<(), UpdateError> {
        let url = self.url(&format!("download/v{}/{}", asset.Version, asset.FileName))?;
        let mut out = File::create(file)?;
        let mut shown = -1;
        let received = |bytes: u64| {
            let percent = (bytes as f64 / asset.Size as f64 * 100.0) as i16;
            if percent != shown {
                shown = percent;
                if let Some(progress) = progress {
                    // The receiver may be gone: the download does not depend on it.
                    let _ = progress.send(percent);
                }
            }
        };
        let result = self
            .wait(PACKAGE_TIMEOUT, async |http| {
                http.get(url, asset.Size, &mut out, received).await
            })
            .and_then(|()| check_file(&mut File::open(file)?, asset));
        drop(out);
        if result.is_err() {
            let _ = std::fs::remove_file(file);
        }
        result
    }

    fn url(&self, path: &str) -> Result<Url, UpdateError> {
        self.base.join(path).map_err(|_| UpdateError::Address)
    }

    /// Runs `work` on this thread until it ends, `limit` passes or the download is cancelled.
    pub(super) fn wait<T>(
        &self,
        limit: Duration,
        work: impl AsyncFnOnce(Http) -> Result<T, UpdateError>,
    ) -> Result<T, UpdateError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let http = Http {
            remote: self.client(|builder| builder)?,
            loopback: self.client(ClientBuilder::no_proxy)?,
        };
        let cancelled = async {
            while !self.cancel.load(Ordering::Relaxed) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        let result = runtime.block_on(async {
            tokio::select! {
                biased;
                () = cancelled => Err(UpdateError::Cancelled),
                result = tokio::time::timeout(limit, work(http)) => {
                    result.unwrap_or_else(|_| Err(UpdateError::Network("timeout".into())))
                }
            }
        });
        // The system looks names up on a thread that cannot be stopped: do not wait for it.
        runtime.shutdown_background();
        result
    }

    fn client(
        &self,
        proxy: impl FnOnce(ClientBuilder) -> ClientBuilder,
    ) -> Result<Client, UpdateError> {
        gridflow_client::api::fx::install_crypto_provider();
        let builder = Client::builder()
            .user_agent(USER_AGENT)
            .https_only(true)
            .redirect(Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT);
        #[cfg(any(test, gridflow_update_test_build))]
        let builder = match &self.only_root {
            Some(pem) => builder
                .tls_certs_only([reqwest::Certificate::from_pem(pem.as_bytes()).map_err(network)?]),
            None => builder,
        };
        proxy(builder).build().map_err(network)
    }
}

impl UpdateSource for SignedSource {
    fn get_release_feed(
        &self,
        channel: &str,
        app: &Manifest,
        _staged_user_id: &str,
    ) -> Result<VelopackAssetFeed, velopack::Error> {
        let feed = if channel == self.channel && app.id == PACKAGE_ID {
            self.feed()
        } else {
            Err(UpdateError::Feed("it is not the one of this program"))
        };
        feed.map_err(|error| velopack::Error::Other(error.to_string()))
    }

    fn download_release_entry(
        &self,
        asset: &VelopackAsset,
        local_file: &Path,
        progress_sender: Option<Sender<i16>>,
    ) -> Result<(), velopack::Error> {
        self.package(asset, local_file, progress_sender.as_ref())
            .map_err(|error| {
                let text = error.to_string();
                *self.failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
                velopack::Error::Other(text)
            })
    }
}

/// The two clients of one operation, with the proxy rule of `gridflow_client::ApiClient`.
pub(super) struct Http {
    /// Follows the proxy environment variables; the proxy settings of the system are not read.
    remote: Client,
    /// Never uses a proxy.
    loopback: Client,
}

impl Http {
    /// Writes the answer of `url` to `out`, if it has at most `limit` bytes. `received` is called
    /// with the number of bytes so far.
    async fn get(
        &self,
        url: Url,
        limit: u64,
        out: &mut impl Write,
        mut received: impl FnMut(u64),
    ) -> Result<(), UpdateError> {
        let mut response = self.follow(url).await?;
        let mut total = 0;
        while let Some(chunk) = response.chunk().await.map_err(network)? {
            total += chunk.len() as u64;
            if total > limit {
                return Err(UpdateError::Network("the answer is too long".into()));
            }
            out.write_all(&chunk)?;
            received(total);
        }
        Ok(())
    }

    /// Follows the redirects itself, because each one needs the https and the proxy rules again.
    async fn follow(&self, mut url: Url) -> Result<Response, UpdateError> {
        for _ in 0..=MAX_REDIRECTS {
            if url.scheme() != "https" {
                return Err(UpdateError::NotHttps);
            }
            let client = if is_loopback(&url) {
                &self.loopback
            } else {
                &self.remote
            };
            let response = client.get(url.clone()).send().await.map_err(network)?;
            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            url = response
                .headers()
                .get(LOCATION)
                .filter(|_| status.is_redirection())
                .and_then(|next| url.join(next.to_str().ok()?).ok())
                .ok_or_else(|| UpdateError::Network(format!("status {}", status.as_u16())))?;
        }
        Err(UpdateError::Network("too many redirects".into()))
    }
}

/// The base address of the releases: https, also on this computer, and without a user name, a
/// password, a query or a fragment.
pub(super) fn base_url(text: &str) -> Result<Url, UpdateError> {
    let mut url = Url::parse(text.trim()).map_err(|_| UpdateError::Address)?;
    let plain = url.username().is_empty() && url.password().is_none();
    if url.scheme() != "https" || !plain || url.query().is_some() || url.fragment().is_some() {
        return Err(UpdateError::Address);
    }
    if !url.path().ends_with('/') {
        url.set_path(&format!("{}/", url.path()));
    }
    Ok(url)
}

/// Checks that `file` has the size and the SHA-256 that the signed list gives for `asset`.
pub(super) fn check_file(file: &mut File, asset: &VelopackAsset) -> Result<(), UpdateError> {
    if file.metadata()?.len() != asset.Size {
        return Err(UpdateError::Package);
    }
    let mut hash = HashWriter(Sha256::new());
    // One byte more than expected shows a file that grew meanwhile.
    let read = io::copy(&mut file.take(asset.Size.saturating_add(1)), &mut hash)?;
    let hash: String = hash
        .0
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if read == asset.Size && hash.eq_ignore_ascii_case(&asset.SHA256) {
        Ok(())
    } else {
        Err(UpdateError::Package)
    }
}

struct HashWriter(Sha256);

impl Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// What failed, in fixed words: the errors of reqwest name the address.
fn network(error: reqwest::Error) -> UpdateError {
    let what = if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connection"
    } else {
        "request"
    };
    UpdateError::Network(what.into())
}
