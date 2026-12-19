//! `/api/v1/contacts`: customers and suppliers.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use gridflow_store::{Contact, ContactKind, NewContact};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::{AuthUser, Writer};
use crate::dto::nullable;
use crate::error::{ApiError, ErrorBody};
use crate::extract::{ApiJson, ApiPath};
use crate::validate;

/// A contact as the API shows it.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ContactDto {
    pub id: Uuid,
    #[schema(example = "Ferreteria Lopez")]
    pub name: String,
    /// One of `customer`, `supplier` or `both`.
    #[schema(value_type = String, example = "supplier")]
    pub kind: ContactKind,
    /// The contact's tax id, such as an RFC, or `null`.
    #[schema(example = "XAXX010101000")]
    pub tax_id: Option<String>,
    /// Inactive contacts stay on past records but cannot be chosen for new ones.
    pub active: bool,
}

impl From<Contact> for ContactDto {
    fn from(contact: Contact) -> Self {
        ContactDto {
            id: contact.id,
            name: contact.name,
            kind: contact.kind,
            tax_id: contact.tax_id,
            active: contact.active,
        }
    }
}

/// Every contact.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ContactsResponse {
    pub contacts: Vec<ContactDto>,
}

/// One contact.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct ContactResponse {
    pub contact: ContactDto,
}

/// What it takes to add a contact.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateContactRequest {
    /// The name, 1 to 200 characters after trimming. Names need not be unique.
    #[schema(example = "Ferreteria Lopez")]
    pub name: String,
    /// One of `customer`, `supplier` or `both`. It cannot be changed later.
    #[schema(value_type = String, example = "supplier")]
    pub kind: ContactKind,
    /// The tax id, at most 20 characters after trimming. Blank or `null` means none.
    #[schema(example = "XAXX010101000")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tax_id: Option<String>,
}

/// What to change about a contact. Fields left out stay as they are; the kind cannot change.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateContactRequest {
    /// The new name, 1 to 200 characters after trimming.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The new tax id, at most 20 characters after trimming. `null` or blank removes it; leaving
    /// the field out keeps it.
    #[serde(
        default,
        deserialize_with = "nullable",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<String>)]
    pub tax_id: Option<Option<String>>,
    /// `false` deactivates the contact, `true` reactivates it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

/// Lists every contact, inactive ones included, oldest first.
#[utoipa::path(
    get,
    path = "/contacts",
    tag = "contacts",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every contact", body = ContactsResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_contacts(
    State(state): State<AppState>,
    _user: AuthUser,
) -> Result<Json<ContactsResponse>, ApiError> {
    let contacts = state.store.list_contacts().await?;
    Ok(Json(ContactsResponse {
        contacts: contacts.into_iter().map(ContactDto::from).collect(),
    }))
}

/// Adds an active contact. Owners and bookkeepers only.
#[utoipa::path(
    post,
    path = "/contacts",
    tag = "contacts",
    security(("bearer" = [])),
    request_body = CreateContactRequest,
    responses(
        (status = 201, description = "The contact was created", body = ContactResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A field is invalid, the kind is unknown, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn create_contact(
    State(state): State<AppState>,
    _writer: Writer,
    ApiJson(request): ApiJson<CreateContactRequest>,
) -> Result<(StatusCode, Json<ContactResponse>), ApiError> {
    let name = validate::name(&request.name)?;
    let tax_id = request
        .tax_id
        .as_deref()
        .map(validate::tax_id)
        .transpose()?
        .flatten();
    let contact = state
        .store
        .create_contact(NewContact {
            name,
            kind: request.kind,
            tax_id,
        })
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(ContactResponse {
            contact: contact.into(),
        }),
    ))
}

/// Renames a contact, changes its tax id and/or turns it on or off. Owners and bookkeepers only.
#[utoipa::path(
    patch,
    path = "/contacts/{id}",
    tag = "contacts",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the contact to change")),
    request_body = UpdateContactRequest,
    responses(
        (status = 200, description = "The contact after the change", body = ContactResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 404, description = "There is no such contact (`not_found`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID, a field is invalid or unknown, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn update_contact(
    State(state): State<AppState>,
    _writer: Writer,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(request): ApiJson<UpdateContactRequest>,
) -> Result<Json<ContactResponse>, ApiError> {
    let name = request.name.as_deref().map(validate::name).transpose()?;
    let tax_id = match request.tax_id {
        None => None,
        Some(None) => Some(None),
        Some(Some(raw)) => Some(validate::tax_id(&raw)?),
    };
    let contact = state
        .store
        .update_contact(id, name, tax_id, request.active)
        .await?;
    Ok(Json(ContactResponse {
        contact: contact.into(),
    }))
}
