//! Settings, the business profile and logo, users, period close, and the owner's tools: every
//! user's sessions and the backup download.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use gridflow_api::reports::i18n::Lang;
use gridflow_api::routes::backup::BackupQuery;
use gridflow_api::routes::business_profile::{BusinessProfileDto, UpdateBusinessProfileRequest};
use gridflow_api::routes::periods::{ClosePeriodRequest, ClosePeriodResponse};
use gridflow_api::routes::sessions::AllSessionsResponse;
use gridflow_api::routes::settings::{SettingsDto, UpdateSettingsRequest};
use gridflow_api::routes::users::{
    CreateUserRequest, CreateUserResponse, SetPasswordRequest, UpdateUserRequest,
    UpdateUserResponse, UsersResponse,
};
use reqwest::Method;
use reqwest::header::{CONTENT_DISPOSITION, CONTENT_TYPE, HeaderMap};
use tokio::io::AsyncWriteExt;
use uuid::Uuid;

use crate::{ApiClient, ClientError, On401, transport_error};

/// How long the whole backup download may take, body included.
const BACKUP_TIMEOUT: Duration = Duration::from_secs(600);

/// The business logo as the server keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogoFile {
    /// `image/png`, `image/jpeg` or `image/svg+xml`.
    pub media_type: String,
    pub bytes: Vec<u8>,
}

/// A backup written to disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupSaved {
    /// The name the server suggests for the file, such as `gridflow-respaldo-2027-01-31.db`.
    pub file_name: String,
    /// How many bytes were written.
    pub bytes: u64,
}

impl ApiClient {
    /// `GET /settings`: the business settings.
    pub async fn settings(&self) -> Result<SettingsDto, ClientError> {
        self.get("settings").await
    }

    /// `PATCH /settings`: changes the business settings.
    pub async fn update_settings(
        &self,
        request: &UpdateSettingsRequest,
    ) -> Result<SettingsDto, ClientError> {
        self.send_json(Method::PATCH, "settings", request).await
    }

    /// `GET /business-profile`: the data printed on reports.
    pub async fn business_profile(&self) -> Result<BusinessProfileDto, ClientError> {
        self.get("business-profile").await
    }

    /// `PUT /business-profile`: replaces the data printed on reports.
    pub async fn update_business_profile(
        &self,
        request: &UpdateBusinessProfileRequest,
    ) -> Result<BusinessProfileDto, ClientError> {
        self.send_json(Method::PUT, "business-profile", request)
            .await
    }

    /// `GET /business-profile/logo`: the logo, or `None` when none is set.
    pub async fn logo(&self) -> Result<Option<LogoFile>, ClientError> {
        let request = self.request(Method::GET, "business-profile/logo")?;
        let response = match self.send(request, On401::Unauthenticated).await {
            Ok(response) => response,
            Err(ClientError::Api { status: 404, .. }) => return Ok(None),
            Err(error) => return Err(error),
        };
        let media_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let bytes = response.bytes().await.map_err(transport_error)?.to_vec();
        Ok(Some(LogoFile { media_type, bytes }))
    }

    /// `PUT /business-profile/logo`: uploads the logo (`image/png`, `image/jpeg` or
    /// `image/svg+xml`, at most 1 MiB), replacing any previous one.
    pub async fn put_logo(&self, media_type: &str, bytes: Vec<u8>) -> Result<(), ClientError> {
        let request = self
            .request(Method::PUT, "business-profile/logo")?
            .header(CONTENT_TYPE, media_type)
            .body(bytes);
        self.empty(request).await
    }

    /// `DELETE /business-profile/logo`: removes the logo.
    pub async fn delete_logo(&self) -> Result<(), ClientError> {
        let request = self.request(Method::DELETE, "business-profile/logo")?;
        self.empty(request).await
    }

    /// `GET /users`: every user.
    pub async fn users(&self) -> Result<UsersResponse, ClientError> {
        self.get("users").await
    }

    /// `POST /users`: adds a user.
    pub async fn create_user(
        &self,
        request: &CreateUserRequest,
    ) -> Result<CreateUserResponse, ClientError> {
        self.send_json(Method::POST, "users", request).await
    }

    /// `PATCH /users/{id}`: changes a user's role or deactivates them.
    pub async fn update_user(
        &self,
        id: Uuid,
        request: &UpdateUserRequest,
    ) -> Result<UpdateUserResponse, ClientError> {
        self.send_json(Method::PATCH, &format!("users/{id}"), request)
            .await
    }

    /// `PUT /users/{id}/password`: sets a user's password, ending all their sessions.
    pub async fn set_password(
        &self,
        id: Uuid,
        request: &SetPasswordRequest,
    ) -> Result<(), ClientError> {
        let request = self
            .request(Method::PUT, &format!("users/{id}/password"))?
            .json(request);
        self.empty(request).await
    }

    /// `POST /periods/close`: closes the months up to a month end.
    pub async fn close_period(
        &self,
        request: &ClosePeriodRequest,
    ) -> Result<ClosePeriodResponse, ClientError> {
        self.send_json(Method::POST, "periods/close", request).await
    }

    /// `GET /sessions`: every user's active sessions. Owners only.
    pub async fn all_sessions(&self) -> Result<AllSessionsResponse, ClientError> {
        self.get("sessions").await
    }

    /// `DELETE /sessions/{id}`: ends any user's session. Owners only.
    pub async fn revoke_any_session(&self, id: Uuid) -> Result<(), ClientError> {
        let request = self.request(Method::DELETE, &format!("sessions/{id}"))?;
        self.empty(request).await
    }

    /// `GET /backup`: saves a copy of the business's SQLite database to `dest`. Owners only.
    ///
    /// The body is written chunk by chunk to `<dest>.part`, never held whole in memory, and the
    /// file is renamed to `dest` only once complete; on any failure the `.part` file is removed
    /// and `dest` is left as it was. An error answer, such as `403 forbidden` or
    /// `409 backup_not_supported` (a PostgreSQL server: back it up with `pg_dump`), writes no
    /// file. This request may take up to 600 s.
    pub async fn backup(
        &self,
        lang: Option<Lang>,
        dest: &Path,
    ) -> Result<BackupSaved, ClientError> {
        let request = self
            .request(Method::GET, "backup")?
            .query(&BackupQuery { lang })
            .timeout(BACKUP_TIMEOUT);
        let mut response = self.send(request, On401::Unauthenticated).await?;
        let file_name = attachment_name(response.headers())
            .or_else(|| {
                dest.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .unwrap_or_default();

        let part = PartFile::new(dest);
        let mut file = tokio::fs::File::create(&part.path)
            .await
            .map_err(file_error)?;
        let mut bytes = 0_u64;
        while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
            file.write_all(&chunk).await.map_err(file_error)?;
            bytes += chunk.len() as u64;
        }
        file.flush().await.map_err(file_error)?;
        file.sync_all().await.map_err(file_error)?;
        drop(file);
        tokio::fs::rename(&part.path, dest)
            .await
            .map_err(file_error)?;
        part.keep();
        Ok(BackupSaved { file_name, bytes })
    }
}

/// `<dest>.part`, removed when dropped unless [`PartFile::keep`] was called.
struct PartFile {
    path: PathBuf,
    armed: bool,
}

impl PartFile {
    fn new(dest: &Path) -> PartFile {
        let mut path = OsString::from(dest.as_os_str());
        path.push(".part");
        PartFile {
            path: PathBuf::from(path),
            armed: true,
        }
    }

    /// The file was renamed into place: nothing to remove.
    fn keep(mut self) {
        self.armed = false;
    }
}

impl Drop for PartFile {
    fn drop(&mut self) {
        if self.armed {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

fn file_error(error: std::io::Error) -> ClientError {
    ClientError::File(error.to_string())
}

/// The `filename` of an `attachment` `Content-Disposition`, if it has a plain one.
fn attachment_name(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(CONTENT_DISPOSITION)?.to_str().ok()?;
    value.split(';').map(str::trim).find_map(|part| {
        let name = part.strip_prefix("filename=")?;
        let name = name.trim_matches('"');
        (!name.is_empty()).then(|| name.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    #[test]
    fn attachment_names() {
        let mut headers = HeaderMap::new();
        assert_eq!(attachment_name(&headers), None);
        headers.insert(
            CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment; filename=\"gridflow-backup-2027-01-31.db\""),
        );
        assert_eq!(
            attachment_name(&headers).as_deref(),
            Some("gridflow-backup-2027-01-31.db")
        );
        headers.insert(CONTENT_DISPOSITION, HeaderValue::from_static("attachment"));
        assert_eq!(attachment_name(&headers), None);
    }

    #[test]
    fn a_part_file_is_removed_unless_kept() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("copy.db");
        let part = PartFile::new(&dest);
        assert_eq!(part.path, dir.path().join("copy.db.part"));
        std::fs::write(&part.path, b"half").unwrap();
        drop(part);
        assert!(!dir.path().join("copy.db.part").exists());

        let part = PartFile::new(&dest);
        std::fs::write(&part.path, b"whole").unwrap();
        part.keep();
        assert!(dir.path().join("copy.db.part").exists());
    }
}
