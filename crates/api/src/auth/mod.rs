//! Authentication building blocks.

use chrono::Duration;

pub mod extract;
pub mod limiter;
pub mod password;
pub mod token;

/// How long a session lasts from login. The limit is absolute: using a session does not extend it.
pub const SESSION_TTL: Duration = Duration::days(30);
