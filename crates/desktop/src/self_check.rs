//! `gridflow --self-check <FILE>`: whether this build works on this computer, without a window.
//!
//! It starts the embedded API over a new database in a temporary folder, sets up a business and
//! renders a PDF, then writes `{"version","schema_version","ok"}` to the file and exits with 0
//! or 1. The packaging tests run it. A release build has no console on Windows, so the file and
//! the exit code are the result; stderr only helps a person. It reads nothing of the user:
//! `main` calls it before it looks for the data folder, the preferences or the keyring.
//!
//! `--self-check <FILE> --update` updates the installed program without a window. It is another
//! thing, in the module `update`, and only in the builds made with `GRIDFLOW_UPDATE_KEY_FILE`, so
//! nobody can update an installed release in silence from a command line.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use gridflow_api::reports::i18n::Lang;
use gridflow_api::routes::setup::{Locale, SetupRequest};
use gridflow_client::{ApiClient, ReportFile};
use serde::Serialize;
use tempfile::TempDir;

use crate::controller::dashboard::month_query;
use crate::embedded::EmbeddedApi;
use crate::files::write_file;

#[cfg(gridflow_update_test_build)]
mod update;

const FLAG: &str = "--self-check";
#[cfg(gridflow_update_test_build)]
const UPDATE_FLAG: &str = "--update";

/// How long the whole check may take, so a stuck one still reports.
const CHECK_TIMEOUT: Duration = Duration::from_secs(120);

/// How long to wait for work that is still running, and for the files to be free.
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Serialize)]
struct Report {
    version: &'static str,
    /// The schema of the database it made; `None` when it did not get that far.
    schema_version: Option<i64>,
    ok: bool,
}

/// A self-check that the arguments of the program ask for.
#[derive(Debug, PartialEq, Eq)]
pub struct Request {
    /// The file of the report; `None` when it is missing.
    file: Option<PathBuf>,
    /// What comes after it.
    rest: Vec<OsString>,
}

/// What the arguments of the program say: `None` when they do not ask for a self-check.
pub fn requested(args: impl IntoIterator<Item = OsString>) -> Option<Request> {
    let mut args = args.into_iter().skip(1).skip_while(|arg| arg != FLAG);
    args.next()?;
    Some(Request {
        file: args.next().filter(|file| !file.is_empty()).map(Into::into),
        rest: args.collect(),
    })
}

/// Runs the check and writes its report to the file. Success only when both worked.
pub fn run(request: &Request) -> ExitCode {
    let Some(file) = &request.file else {
        eprintln!("gridflow: {FLAG} needs the file to write its report to");
        return ExitCode::FAILURE;
    };
    // A script that waits for the report must not read the one of an earlier run.
    let _ = std::fs::remove_file(file);
    #[cfg(gridflow_update_test_build)]
    if request.rest == [UPDATE_FLAG] {
        return update::run(file);
    }
    if let Some(unknown) = request.rest.first() {
        eprintln!("gridflow: {FLAG} does not know {}", unknown.display());
        return ExitCode::FAILURE;
    }
    let mut report = Report {
        version: env!("CARGO_PKG_VERSION"),
        schema_version: None,
        ok: false,
    };
    match check(&mut report.schema_version) {
        Ok(()) => report.ok = true,
        Err(error) => eprintln!("gridflow: the self-check failed: {error}"),
    }
    finish(file, &report, report.ok)
}

/// Writes `report` to `file`. Success only when that worked and the check was `ok`.
fn finish(file: &Path, report: &impl Serialize, ok: bool) -> ExitCode {
    let written = serde_json::to_vec(report)
        .map_err(std::io::Error::from)
        .and_then(|json| write_file(file, &json));
    if let Err(error) = &written {
        eprintln!("gridflow: could not write {}: {error}", file.display());
    }
    if ok && written.is_ok() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

fn check(schema_version: &mut Option<i64>) -> Result<(), String> {
    let folder = tempfile::Builder::new()
        .prefix("gridflow-self-check-")
        .tempdir()
        .map_err(|error| format!("no temporary folder: {error}"))?;
    let database = folder.path().join("gridflow.db");
    // On its own thread, so a panic is a failed check and not a missing report.
    let result = std::thread::scope(|scope| {
        scope
            .spawn(|| check_in_runtime(&database, schema_version))
            .join()
            .unwrap_or_else(|_| Err("it panicked".to_owned()))
    });
    remove(folder);
    result
}

fn check_in_runtime(database: &Path, schema_version: &mut Option<i64>) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|error| format!("no runtime: {error}"))?;
    let result = runtime.block_on(async {
        tokio::time::timeout(CHECK_TIMEOUT, check_api(database, schema_version))
            .await
            .unwrap_or_else(|_| Err(format!("still running after {} s", CHECK_TIMEOUT.as_secs())))
    });
    runtime.shutdown_timeout(CLEANUP_TIMEOUT);
    result
}

async fn check_api(database: &Path, schema_version: &mut Option<i64>) -> Result<(), String> {
    let api = EmbeddedApi::start(database, None)
        .await
        .map_err(|error| error.to_string())?;
    let used = use_api(&api, schema_version).await;
    let stopped = api.stop().await.map_err(|error| error.to_string());
    used.and(stopped)
}

async fn use_api(api: &EmbeddedApi, schema_version: &mut Option<i64>) -> Result<(), String> {
    let client = ApiClient::new(api.base_url()).map_err(|error| error.to_string())?;
    let health = client.health().await.map_err(|error| error.to_string())?;
    *schema_version = Some(health.schema_version);
    let password = uuid::Uuid::now_v7().to_string();
    let request = SetupRequest {
        business_name: "Self-check".to_owned(),
        base_currency: "MXN".to_owned(),
        username: "self-check".to_owned(),
        display_name: "Self-check".to_owned(),
        password: password.clone(),
        locale: Locale::Es,
        setup_code: None,
    };
    client
        .setup(&request)
        .await
        .map_err(|error| format!("setup: {error}"))?;
    client
        .login(&request.username, &password)
        .await
        .map_err(|error| format!("sign-in: {error}"))?;
    let query = month_query(chrono::Local::now().date_naive(), Lang::Es);
    let pdf = client
        .download_pdf(ReportFile::IncomeStatement, &query)
        .await
        .map_err(|error| format!("PDF: {error}"))?;
    if pdf.bytes.starts_with(b"%PDF-") {
        Ok(())
    } else {
        Err("the report is not a PDF".to_owned())
    }
}

/// Removes the temporary folder. On Windows a file that was just closed can stay busy for a
/// moment (an antivirus reads it), so it tries again for a while.
fn remove(folder: TempDir) {
    let path = folder.keep();
    let deadline = Instant::now() + CLEANUP_TIMEOUT;
    while let Err(error) = std::fs::remove_dir_all(&path) {
        if Instant::now() >= deadline {
            eprintln!("gridflow: could not remove {}: {error}", path.display());
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(args: &[&str]) -> Option<Request> {
        requested(args.iter().map(OsString::from))
    }

    fn request(file: Option<&str>, rest: &[&str]) -> Option<Request> {
        Some(Request {
            file: file.map(Into::into),
            rest: rest.iter().map(OsString::from).collect(),
        })
    }

    #[test]
    fn the_flag_is_found_and_a_missing_file_is_not_a_normal_start() {
        assert_eq!(asked(&["gridflow"]), None);
        assert_eq!(asked(&["gridflow", "report.json"]), None);
        assert_eq!(asked(&["gridflow", FLAG]), request(None, &[]));
        assert_eq!(asked(&["gridflow", FLAG, ""]), request(None, &[]));
        assert_eq!(
            asked(&["gridflow", FLAG, "report.json"]),
            request(Some("report.json"), &[])
        );
        assert_eq!(
            asked(&["gridflow", FLAG, "report.json", "--update"]),
            request(Some("report.json"), &["--update"])
        );
    }
}
