//! `gridflow --self-check <FILE> --update`, for packaging/test-update.sh: what the app does when its
//! user accepts an update, without a window, in the real folders of the user.
//!
//! It opens the local books, and makes a business if there is none, so that the test can tell
//! whether the new version has the same one. Then it goes through the steps of the app with the
//! same code: [`Updater`] looks, decides, downloads and verifies, and [`install`] stops the local
//! server, releases the data folder and starts Velopack's updater.

use std::path::Path;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;

use gridflow_api::routes::setup::{Locale, SetupRequest};
use gridflow_client::ApiClient;
use serde::Serialize;

use super::{CLEANUP_TIMEOUT, finish};
use crate::embedded::EmbeddedApi;
use crate::paths::AppPaths;
use crate::prefs::{Mode, Prefs};
use crate::update::{UpdateOffer, UpdateService, Updater, install};

/// The user of the business that it makes. The books are only for the test, and so is the password.
const USER: &str = "gridflow-update-test-user";
const PASSWORD: &str = "gridflow-update-test-password";

#[derive(Debug, Default, Serialize)]
struct Report {
    version: &'static str,
    /// The name of the business in the books, different each time that one is made.
    business: Option<String>,
    /// The version whose installation started: it goes on when this program ends.
    updating_to: Option<String>,
    /// What failed.
    error: Option<String>,
}

pub(super) fn run(file: &Path) -> ExitCode {
    let mut report = Report {
        version: env!("CARGO_PKG_VERSION"),
        ..Report::default()
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build();
    let result = match runtime {
        Ok(runtime) => {
            let result = runtime.block_on(update(&mut report));
            runtime.shutdown_timeout(CLEANUP_TIMEOUT);
            result
        }
        Err(error) => Err(error.to_string()),
    };
    if let Err(error) = result {
        eprintln!("gridflow: the update failed: {error}");
        report.error = Some(error);
    }
    finish(file, &report, report.error.is_none())
}

async fn update(report: &mut Report) -> Result<(), String> {
    let paths = AppPaths::from_os().map_err(text)?;
    paths.ensure().map_err(text)?;
    let lock = paths.lock().map_err(text)?;
    let mut prefs = Prefs::load(&paths);
    let database = match &prefs.mode {
        Some(Mode::Local { database }) => database.clone(),
        Some(Mode::Remote { .. }) => return Err("the books are on a server".to_owned()),
        None => {
            let database = paths.default_database();
            prefs.mode = Some(Mode::Local {
                database: database.clone(),
            });
            prefs.save(&paths).map_err(text)?;
            database
        }
    };
    let api = EmbeddedApi::start(&database, None).await.map_err(text)?;
    report.business = Some(business(&api).await?);

    let service = blocking(Updater::new).await?.map_err(text)?;
    let service: Arc<dyn UpdateService> = Arc::new(service);
    let looking = service.clone();
    let release = blocking(move || looking.check()).await?.map_err(text)?;
    let version = match (service.offer(release.as_ref(), None), &release) {
        (UpdateOffer::Install { version, .. }, Some(_)) => version,
        (UpdateOffer::None, _) => return api.stop().await.map_err(text),
        (offer, _) => return Err(format!("it cannot be installed from here: {offer:?}")),
    };
    let Some(release) = release else {
        return Err("an offer without a release".to_owned());
    };
    let downloading = service.clone();
    let downloaded = blocking(move || {
        let (progress, _) = channel();
        downloading.download(&release, progress, Arc::new(AtomicBool::new(false)))
    })
    .await?
    .map_err(text)?;
    install(Some(api), || drop(lock), service, Arc::new(downloaded))
        .await
        .map_err(text)?;
    report.updating_to = Some(version);
    Ok(())
}

/// The name of the business in the books, which it makes if there is none.
async fn business(api: &EmbeddedApi) -> Result<String, String> {
    let client = ApiClient::new(api.base_url()).map_err(text)?;
    if !client.health().await.map_err(text)?.initialized {
        let request = SetupRequest {
            business_name: format!("Update test {}", uuid::Uuid::now_v7()),
            base_currency: "MXN".to_owned(),
            username: USER.to_owned(),
            display_name: USER.to_owned(),
            password: PASSWORD.to_owned(),
            locale: Locale::Es,
            setup_code: None,
        };
        client.setup(&request).await.map_err(text)?;
    }
    client.login(USER, PASSWORD).await.map_err(text)?;
    let profile = client.business_profile().await.map_err(text)?;
    Ok(profile.business_name)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(work).await.map_err(text)
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}
