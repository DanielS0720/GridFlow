//! Response bodies shared by several routes.

use chrono::{DateTime, Utc};
use gridflow_store::{Role, User};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

/// A user as the API shows it. It never carries a password hash.
#[derive(Debug, Serialize, ToSchema)]
pub struct UserDto {
    pub id: Uuid,
    /// Lower-case login name.
    #[schema(example = "daniel")]
    pub username: String,
    #[schema(example = "Daniel Suarez")]
    pub display_name: String,
    /// One of `owner`, `bookkeeper` or `viewer`.
    #[schema(value_type = String, example = "owner")]
    pub role: Role,
    pub active: bool,
    pub created_at: DateTime<Utc>,
}

impl From<User> for UserDto {
    fn from(user: User) -> Self {
        UserDto {
            id: user.id,
            username: user.username,
            display_name: user.display_name,
            role: user.role,
            active: user.active,
            created_at: user.created_at,
        }
    }
}
