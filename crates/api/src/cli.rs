//! The command line of `gridflow-api`: which arguments it understands, `reset-owner`, which
//! sets a new password for an owner who can no longer sign in, `migrate-to-postgres`, which moves a
//! business from a SQLite file to a PostgreSQL server, and `healthcheck`, which tells whether the
//! server on this machine works.

use std::fmt;
use std::io::{self, BufRead, IsTerminal, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gridflow_store::{Role, Store, StoreError, normalize_username};
use thiserror::Error;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;

use crate::API_PREFIX;
use crate::auth::password::{MAX_PASSWORD_CHARS, hash_password_blocking, validate_password};
use crate::config::{
    bind_from_env, database_url_from_env, open_existing_store, redact_url_password,
};
use crate::error::ApiError;
use crate::migrate::{self, MigrateProgress};

/// Where `migrate-to-postgres` reads the PostgreSQL URL when `--postgres` is not given. An
/// environment variable keeps the password out of the process list and the shell history.
pub const TARGET_URL_VAR: &str = "GRIDFLOW_TARGET_DATABASE_URL";

/// What `--help` prints, and what follows a usage error.
pub const USAGE: &str = "\
Usage:
  gridflow-api                          Run the API server
  gridflow-api reset-owner <USERNAME>   Set a new password for an owner who is locked out
  gridflow-api migrate-to-postgres --sqlite <FILE> [--postgres <URL>]
                                        Copy a SQLite business into a new PostgreSQL database
  gridflow-api healthcheck              Tell whether the server on this machine works
  gridflow-api --help                   Show this help

The server is configured through environment variables (see the README). reset-owner only
reads GRIDFLOW_DATABASE_URL (default sqlite://gridflow.db) and opens that database like the
server does, applying pending migrations first, but it never creates a missing SQLite file.

While the database has no business, the server logs a setup code each time it starts, and
whoever creates the business must type it. GRIDFLOW_SETUP_CODE sets your own.

reset-owner never takes the password as an argument, which other users of the machine could
read. On a terminal it asks for the new password twice, without echoing it. When standard
input is not a terminal it reads the password from the first line of standard input:

  printf '%s\\n' \"$NEW_PASSWORD\" | gridflow-api reset-owner daniel

The password follows the same rules as the API (10 to 128 characters). The owner is made
active again if they were inactive, and all of their sessions are closed.

migrate-to-postgres copies every business record of the SQLite file into a PostgreSQL database
that is new or holds an empty GridFlow schema, in one transaction, and then checks that every
row and every report reads back identical. The SQLite file is only read; a backup of it is
written next to it first (<FILE>.backup-before-postgres-<time>.db). The file must be at this
version's schema: open it once with this version of GridFlow first. Without --postgres the URL
is read from GRIDFLOW_TARGET_DATABASE_URL, which keeps its password out of the process list:

  GRIDFLOW_TARGET_DATABASE_URL=postgres://gridflow:secret@db.example/gridflow \\
    gridflow-api migrate-to-postgres --sqlite gridflow.db

Sessions are not copied: every user signs in again with the same password.

healthcheck asks the server on this machine, at the port of GRIDFLOW_BIND, whether it works, and
exits with 0 if it does and 1 if it does not or takes over 2 seconds. For Docker's HEALTHCHECK
and the like.";

/// What the command line asks for.
#[derive(Clone, PartialEq, Eq)]
pub enum Command {
    /// No arguments: run the API server.
    Serve,
    /// Set a new password for the owner with this username.
    ResetOwner { username: String },
    /// Copy the SQLite file `sqlite` into PostgreSQL: the database at `postgres`, or without it
    /// the one at [`TARGET_URL_VAR`].
    MigrateToPostgres {
        sqlite: PathBuf,
        postgres: Option<String>,
    },
    /// Ask the server on this machine whether it works.
    Healthcheck,
    /// Print [`USAGE`] and succeed.
    Help,
}

/// Hides the password of a `--postgres` URL.
impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Command::Serve => f.write_str("Serve"),
            Command::ResetOwner { username } => f
                .debug_struct("ResetOwner")
                .field("username", username)
                .finish(),
            Command::MigrateToPostgres { sqlite, postgres } => f
                .debug_struct("MigrateToPostgres")
                .field("sqlite", sqlite)
                .field("postgres", &postgres.as_deref().map(redact_url_password))
                .finish(),
            Command::Healthcheck => f.write_str("Healthcheck"),
            Command::Help => f.write_str("Help"),
        }
    }
}

/// Why the arguments are not a command. The messages never repeat what was typed: it could be a
/// password that was put in the wrong place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum UsageError {
    #[error("unknown command")]
    UnknownCommand,
    #[error("reset-owner needs the username of an owner")]
    MissingUsername,
    #[error("unknown option: reset-owner takes only a username, and never a password")]
    UnknownOption,
    #[error("reset-owner takes exactly one username")]
    TooManyArguments,
    #[error("migrate-to-postgres needs --sqlite <FILE>")]
    MissingSqlite,
    #[error("migrate-to-postgres needs --postgres <URL> or GRIDFLOW_TARGET_DATABASE_URL")]
    MissingTarget,
    #[error("unknown option: migrate-to-postgres takes only --sqlite <FILE> and --postgres <URL>")]
    UnknownMigrateOption,
    #[error("migrate-to-postgres takes each option once")]
    RepeatedOption,
    #[error("healthcheck takes no arguments")]
    HealthcheckArguments,
}

/// Reads the arguments that follow the program name. `migrate-to-postgres` without `--postgres`
/// needs [`TARGET_URL_VAR`] to be set.
pub fn parse_args<I>(args: I) -> Result<Command, UsageError>
where
    I: IntoIterator<Item = String>,
{
    parse_args_with(args, |name| std::env::var(name).ok())
}

/// [`parse_args`] with the environment read through `env`.
fn parse_args_with<I>(args: I, env: impl Fn(&str) -> Option<String>) -> Result<Command, UsageError>
where
    I: IntoIterator<Item = String>,
{
    let mut args = args.into_iter();
    let Some(command) = args.next() else {
        return Ok(Command::Serve);
    };
    match command.as_str() {
        "--help" | "-h" | "help" => Ok(Command::Help),
        "reset-owner" => {
            let Some(username) = args.next() else {
                return Err(UsageError::MissingUsername);
            };
            if matches!(username.as_str(), "--help" | "-h") {
                return Ok(Command::Help);
            }
            if username.starts_with('-') {
                return Err(UsageError::UnknownOption);
            }
            if args.next().is_some() {
                return Err(UsageError::TooManyArguments);
            }
            Ok(Command::ResetOwner { username })
        }
        "migrate-to-postgres" => parse_migrate(args, env),
        "healthcheck" => match args.next().as_deref() {
            None => Ok(Command::Healthcheck),
            Some("--help" | "-h") => Ok(Command::Help),
            Some(_) => Err(UsageError::HealthcheckArguments),
        },
        _ => Err(UsageError::UnknownCommand),
    }
}

/// The value that follows an option, unless it is missing or is itself an option (as in
/// `--sqlite --postgres URL`, where `--postgres` is not a file name).
fn option_value(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.starts_with("--"))
}

fn parse_migrate(
    mut args: impl Iterator<Item = String>,
    env: impl Fn(&str) -> Option<String>,
) -> Result<Command, UsageError> {
    let mut sqlite = None;
    let mut postgres = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--help" | "-h" => return Ok(Command::Help),
            "--sqlite" => {
                let value = option_value(args.next()).ok_or(UsageError::MissingSqlite)?;
                if sqlite.replace(PathBuf::from(value)).is_some() {
                    return Err(UsageError::RepeatedOption);
                }
            }
            "--postgres" => {
                let value = option_value(args.next()).ok_or(UsageError::MissingTarget)?;
                if postgres.replace(value).is_some() {
                    return Err(UsageError::RepeatedOption);
                }
            }
            _ => return Err(UsageError::UnknownMigrateOption),
        }
    }
    let sqlite = sqlite
        .filter(|path| !path.as_os_str().is_empty())
        .ok_or(UsageError::MissingSqlite)?;
    let postgres = postgres.filter(|url| !url.is_empty());
    if postgres.is_none() && env(TARGET_URL_VAR).is_none_or(|url| url.is_empty()) {
        return Err(UsageError::MissingTarget);
    }
    Ok(Command::MigrateToPostgres { sqlite, postgres })
}

const NEW_PASSWORD_PROMPT: &str = "New password: ";
const REPEAT_PASSWORD_PROMPT: &str = "Repeat the new password: ";
/// More than any password within the limit takes, even at four bytes a character, plus a line
/// ending. A longer line is cut, and what is left is too long or not valid UTF-8 anyway.
const MAX_LINE_BYTES: u64 = (MAX_PASSWORD_CHARS as u64) * 4 + 2;

/// Reads the new password: asked twice without echo when standard input is a terminal, and the
/// first line of standard input otherwise.
pub fn read_new_password() -> Result<String, String> {
    let stdin = io::stdin();
    if stdin.is_terminal() {
        read_confirmed(|prompt| rpassword::prompt_password(prompt))
    } else {
        read_line(&mut stdin.lock())
    }
}

/// Asks for the password, checks it, asks again and compares.
///
/// The first answer is checked before the second question, so a typing session is not wasted on
/// a password the API would refuse.
fn read_confirmed(mut ask: impl FnMut(&str) -> io::Result<String>) -> Result<String, String> {
    let first = ask(NEW_PASSWORD_PROMPT).map_err(read_error)?;
    check_password(&first)?;
    let second = ask(REPEAT_PASSWORD_PROMPT).map_err(read_error)?;
    if first == second {
        Ok(first)
    } else {
        Err("the two passwords do not match".to_owned())
    }
}

/// The first line of `reader` without its line ending, which is all that is trimmed: spaces
/// around the password belong to it.
fn read_line(reader: &mut impl BufRead) -> Result<String, String> {
    let mut line = String::new();
    let read = reader
        .by_ref()
        .take(MAX_LINE_BYTES)
        .read_line(&mut line)
        .map_err(|error| format!("cannot read the password from standard input: {error}"))?;
    if read == 0 {
        return Err("no password was given on standard input".to_owned());
    }
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    Ok(line)
}

fn read_error(error: io::Error) -> String {
    format!("cannot read the password: {error}")
}

fn check_password(password: &str) -> Result<(), String> {
    validate_password(password).map_err(describe)
}

/// The text of an error for a person at a terminal. Unlike the HTTP response, it may carry the
/// detail of a backend failure: it only ever reaches whoever runs the command.
fn describe(error: ApiError) -> String {
    match error {
        ApiError::Backend(detail) => detail,
        other => other.to_string(),
    }
}

fn store_error(error: StoreError) -> String {
    error.to_string()
}

/// Sets a new password for the owner `username`, activates them and closes their sessions.
/// Returns what to tell the person who ran the command.
///
/// The password is only asked for once the user is known to be an owner. It goes through the
/// API's password rules and its hashing function.
pub async fn reset_owner(
    store: &dyn Store,
    username: &str,
    read_password: impl FnOnce() -> Result<String, String>,
) -> Result<String, String> {
    if !store.is_initialized().await.map_err(store_error)? {
        return Err(
            "the business is not set up yet: start the server and complete the first-run setup first"
                .to_owned(),
        );
    }
    let username = normalize_username(username);
    let owner = match store
        .credentials_by_username(&username)
        .await
        .map_err(store_error)?
    {
        Some((user, _)) if user.role == Role::Owner => user,
        _ => {
            return Err(format!(
                "no owner named {username:?} was found: the user must exist and have the owner role"
            ));
        }
    };
    let password = read_password()?;
    check_password(&password)?;
    let password_hash = hash_password_blocking(password).await.map_err(describe)?;
    let updated = store
        .set_password(owner.id, &password_hash, true)
        .await
        .map_err(store_error)?;
    let mut message = format!(
        "password reset for {}; all their sessions were closed",
        updated.username
    );
    if !owner.active {
        message.push_str("\nthe account was inactive and is active again");
    }
    Ok(message)
}

/// `gridflow-api reset-owner <username>`: opens the database of `GRIDFLOW_DATABASE_URL` the way
/// the server does, without ever creating a SQLite file, and resets the owner's password,
/// reading it from the terminal or standard input. Errors about the database name it by its URL
/// with any password hidden.
pub async fn run_reset_owner(username: &str) -> Result<String, String> {
    let url = database_url_from_env();
    let shown = redact_url_password(&url);
    let store = match open_existing_store(&url).await {
        Ok(store) => store,
        Err(StoreError::NotFound) => {
            return Err(format!(
                "database not found at {shown}; check GRIDFLOW_DATABASE_URL"
            ));
        }
        Err(error) => return Err(format!("cannot open the database at {shown}: {error}")),
    };
    if !store.is_initialized().await.map_err(store_error)? {
        return Err(format!(
            "the business at {shown} is not set up yet: check GRIDFLOW_DATABASE_URL, and if it \
             is the right database, start the server and complete the first-run setup first"
        ));
    }
    reset_owner(&*store, username, read_new_password).await
}

/// `gridflow-api migrate-to-postgres`: copies the SQLite file into the PostgreSQL database at
/// `postgres`, or at [`TARGET_URL_VAR`] without it. The progress goes to standard error; the
/// returned summary is what to print. No message contains the URL's password.
pub async fn run_migrate_to_postgres(
    sqlite: &Path,
    postgres: Option<&str>,
) -> Result<String, String> {
    let url = match postgres {
        Some(url) => url.to_owned(),
        None => std::env::var(TARGET_URL_VAR)
            .ok()
            .filter(|url| !url.is_empty())
            .ok_or_else(|| UsageError::MissingTarget.to_string())?,
    };
    let progress = |step: MigrateProgress| eprintln!("{step}");
    migrate::sqlite_to_postgres(sqlite, &url, &progress)
        .await
        .map(|summary| summary.to_string())
        .map_err(|error| error.to_string())
}

/// How long the server has to answer, which leaves the process time to start within 3 s in all.
const HEALTHCHECK_TIMEOUT: Duration = Duration::from_secs(2);
/// More than the status line of any answer takes.
const MAX_STATUS_LINE_BYTES: u64 = 256;

/// `gridflow-api healthcheck`: succeeds when the server that listens at `GRIDFLOW_BIND` answers
/// `GET /api/v1/health` with `200`.
///
/// It writes the request on a TCP connection itself: that needs no certificate store, and no
/// proxy variable can divert it.
pub async fn run_healthcheck() -> Result<String, String> {
    let bind = bind_from_env().map_err(|error| error.to_string())?;
    if bind.port() == 0 {
        return Err(format!("GRIDFLOW_BIND ({bind}) does not say which port"));
    }
    match tokio::time::timeout(HEALTHCHECK_TIMEOUT, health_status(bind)).await {
        Ok(Ok(line)) if line.split(' ').nth(1) == Some("200") => Ok("ok".to_owned()),
        Ok(Ok(line)) => Err(format!(
            "the server at {bind} answered {:?}",
            line.trim_end()
        )),
        Ok(Err(error)) => Err(format!("the server at {bind} does not answer: {error}")),
        Err(_) => Err(format!("the server at {bind} took too long to answer")),
    }
}

/// Where to reach, from this machine, a server that listens at `bind`: the address itself, or the
/// loopback when it is every address. One that listens at `[::]` usually takes IPv4 too, and the
/// machine may have no IPv6 loopback.
fn local_addresses(bind: SocketAddr) -> Vec<SocketAddr> {
    let v4 = SocketAddr::from((Ipv4Addr::LOCALHOST, bind.port()));
    match bind.ip().to_canonical() {
        IpAddr::V4(ip) if ip.is_unspecified() => vec![v4],
        IpAddr::V4(ip) => vec![SocketAddr::from((ip, bind.port()))],
        IpAddr::V6(ip) if !ip.is_unspecified() => vec![bind],
        IpAddr::V6(_) => vec![SocketAddr::from((Ipv6Addr::LOCALHOST, bind.port())), v4],
    }
}

/// The status line of the answer to `GET /api/v1/health`.
async fn health_status(bind: SocketAddr) -> io::Result<String> {
    // All at once: Windows takes 2 s to say that nothing listens at an address.
    let connections = local_addresses(bind)
        .into_iter()
        .map(|address| Box::pin(TcpStream::connect(address)));
    let (mut stream, _) = futures::future::select_ok(connections).await?;
    let request =
        format!("GET {API_PREFIX}/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut line = String::new();
    BufReader::new(AsyncReadExt::take(stream, MAX_STATUS_LINE_BYTES))
        .read_line(&mut line)
        .await?;
    Ok(line)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use chrono::{Duration, Utc};
    use gridflow_core::Currency;
    use gridflow_store::{BusinessSettings, NewUser};
    use gridflow_store_sqlite::SqliteStore;

    use super::*;
    use crate::auth::password::{hash_password, verify_password};

    fn args(values: &[&str]) -> Result<Command, UsageError> {
        parse_args(values.iter().map(|value| (*value).to_owned()))
    }

    #[test]
    fn no_arguments_run_the_server() {
        assert_eq!(args(&[]), Ok(Command::Serve));
    }

    #[test]
    fn reset_owner_takes_one_username() {
        assert_eq!(
            args(&["reset-owner", "daniel"]),
            Ok(Command::ResetOwner {
                username: "daniel".to_owned()
            })
        );
        assert_eq!(
            args(&["reset-owner", " Daniel "]),
            Ok(Command::ResetOwner {
                username: " Daniel ".to_owned()
            })
        );
    }

    fn migrate(values: &[&str], env: Option<&str>) -> Result<Command, UsageError> {
        parse_args_with(values.iter().map(|value| (*value).to_owned()), |name| {
            assert_eq!(name, TARGET_URL_VAR);
            env.map(str::to_owned)
        })
    }

    #[test]
    fn parse_migrate_args() {
        let expected = Command::MigrateToPostgres {
            sqlite: PathBuf::from("gridflow.db"),
            postgres: Some("postgres://u:p@h/d".to_owned()),
        };
        for values in [
            &[
                "migrate-to-postgres",
                "--sqlite",
                "gridflow.db",
                "--postgres",
                "postgres://u:p@h/d",
            ][..],
            &[
                "migrate-to-postgres",
                "--postgres",
                "postgres://u:p@h/d",
                "--sqlite",
                "gridflow.db",
            ],
        ] {
            assert_eq!(migrate(values, None), Ok(expected.clone()), "{values:?}");
        }
        assert_eq!(
            migrate(
                &["migrate-to-postgres", "--sqlite", "gridflow.db"],
                Some("postgres://u:p@h/d")
            ),
            Ok(Command::MigrateToPostgres {
                sqlite: PathBuf::from("gridflow.db"),
                postgres: None,
            })
        );
        let cases: [(&[&str], Option<&str>, UsageError); 11] = [
            (
                &[
                    "migrate-to-postgres",
                    "--sqlite",
                    "--postgres",
                    "postgres://h/d",
                ],
                None,
                UsageError::MissingSqlite,
            ),
            (
                &["migrate-to-postgres", "--postgres", "--sqlite", "a.db"],
                Some("postgres://h/d"),
                UsageError::MissingTarget,
            ),
            (
                &["migrate-to-postgres"],
                Some("postgres://h/d"),
                UsageError::MissingSqlite,
            ),
            (
                &["migrate-to-postgres", "--postgres", "postgres://h/d"],
                None,
                UsageError::MissingSqlite,
            ),
            (
                &["migrate-to-postgres", "--sqlite"],
                None,
                UsageError::MissingSqlite,
            ),
            (
                &["migrate-to-postgres", "--sqlite", "a.db"],
                None,
                UsageError::MissingTarget,
            ),
            (
                &["migrate-to-postgres", "--sqlite", "a.db"],
                Some(""),
                UsageError::MissingTarget,
            ),
            (
                &["migrate-to-postgres", "--sqlite", "a.db", "--postgres"],
                None,
                UsageError::MissingTarget,
            ),
            (
                &["migrate-to-postgres", "--sqlite", "a.db", "--password", "x"],
                Some("postgres://h/d"),
                UsageError::UnknownMigrateOption,
            ),
            (
                &["migrate-to-postgres", "a.db"],
                Some("postgres://h/d"),
                UsageError::UnknownMigrateOption,
            ),
            (
                &[
                    "migrate-to-postgres",
                    "--sqlite",
                    "a.db",
                    "--sqlite",
                    "b.db",
                ],
                Some("postgres://h/d"),
                UsageError::RepeatedOption,
            ),
        ];
        for (values, env, expected) in cases {
            assert_eq!(migrate(values, env), Err(expected), "{values:?}");
        }
        assert_eq!(
            migrate(&["migrate-to-postgres", "--help"], None),
            Ok(Command::Help)
        );
    }

    #[test]
    fn a_migrate_command_never_shows_the_password() {
        let command = Command::MigrateToPostgres {
            sqlite: PathBuf::from("gridflow.db"),
            postgres: Some("postgres://gridflow:secret@db/gridflow".to_owned()),
        };
        let shown = format!("{command:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("gridflow.db"), "{shown}");
        for error in [
            UsageError::MissingSqlite,
            UsageError::MissingTarget,
            UsageError::UnknownMigrateOption,
            UsageError::RepeatedOption,
        ] {
            assert!(!error.to_string().contains("secret"));
        }
    }

    #[test]
    fn help_is_a_command_of_its_own() {
        for values in [
            &["--help"][..],
            &["-h"],
            &["help"],
            &["reset-owner", "--help"],
            &["reset-owner", "-h"],
            &["healthcheck", "--help"],
        ] {
            assert_eq!(args(values), Ok(Command::Help), "{values:?}");
        }
    }

    #[test]
    fn anything_else_is_a_usage_error() {
        let cases: [(&[&str], UsageError); 9] = [
            (&["healthcheck", "x"], UsageError::HealthcheckArguments),
            (&["reset-owner"], UsageError::MissingUsername),
            (&["reset-owner", "a", "b"], UsageError::TooManyArguments),
            (
                &["reset-owner", "daniel", "--password", "x"],
                UsageError::TooManyArguments,
            ),
            (
                &["reset-owner", "--password", "x"],
                UsageError::UnknownOption,
            ),
            (&["reset-owner", "-"], UsageError::UnknownOption),
            (&["--password=x"], UsageError::UnknownCommand),
            (&["serve"], UsageError::UnknownCommand),
            (&[""], UsageError::UnknownCommand),
        ];
        for (values, expected) in cases {
            assert_eq!(args(values), Err(expected), "{values:?}");
        }
    }

    #[test]
    fn the_health_check_goes_to_this_machine() {
        assert_eq!(args(&["healthcheck"]), Ok(Command::Healthcheck));
        for (bind, expected) in [
            ("127.0.0.1:8080", &["127.0.0.1:8080"][..]),
            ("192.0.2.7:80", &["192.0.2.7:80"]),
            ("[2001:db8::7]:80", &["[2001:db8::7]:80"]),
            ("[::ffff:192.0.2.7]:80", &["192.0.2.7:80"]),
            ("0.0.0.0:8080", &["127.0.0.1:8080"]),
            ("[::]:8080", &["[::1]:8080", "127.0.0.1:8080"]),
        ] {
            let addresses = local_addresses(bind.parse().unwrap());
            let shown: Vec<String> = addresses.iter().map(ToString::to_string).collect();
            assert_eq!(shown, expected, "{bind}");
        }
    }

    fn line(input: &[u8]) -> Result<String, String> {
        read_line(&mut Cursor::new(input.to_vec()))
    }

    #[test]
    fn a_line_loses_only_its_line_ending() {
        assert_eq!(line(b"secret password\n"), Ok("secret password".to_owned()));
        assert_eq!(
            line(b"secret password\r\n"),
            Ok("secret password".to_owned())
        );
        assert_eq!(line(b"secret password"), Ok("secret password".to_owned()));
        assert_eq!(line(b"  spaced out \t\n"), Ok("  spaced out \t".to_owned()));
        assert_eq!(line(b"a\r\r\n"), Ok("a\r".to_owned()));
        assert_eq!(line(b"\n"), Ok(String::new()));
        assert_eq!(
            line("ñandú ñandú\n".as_bytes()),
            Ok("ñandú ñandú".to_owned())
        );
    }

    #[test]
    fn only_the_first_line_is_read() {
        assert_eq!(
            line(b"first line\nsecond line\n"),
            Ok("first line".to_owned())
        );
    }

    #[test]
    fn an_empty_input_is_an_error() {
        let error = line(b"").unwrap_err();
        assert!(error.contains("no password"), "{error}");
    }

    #[test]
    fn an_endless_line_is_cut_instead_of_filling_memory() {
        let long = vec![b'x'; 1_000_000];
        let password = line(&long).unwrap();
        assert!(password.chars().count() > MAX_PASSWORD_CHARS);
        assert!(check_password(&password).is_err());
    }

    #[test]
    fn input_that_is_not_utf8_is_an_error() {
        let error = line(b"secret\xff\xfe word\n").unwrap_err();
        assert!(error.contains("standard input"), "{error}");
        assert!(!error.contains("secret"), "{error}");
    }

    fn scripted(answers: &[&str]) -> impl FnMut(&str) -> io::Result<String> {
        let mut answers = answers
            .iter()
            .map(|answer| (*answer).to_owned())
            .collect::<Vec<_>>()
            .into_iter();
        move |_: &str| {
            answers
                .next()
                .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "no more answers"))
        }
    }

    #[test]
    fn matching_answers_are_accepted() {
        let ask = scripted(&["a good long password", "a good long password"]);
        assert_eq!(read_confirmed(ask), Ok("a good long password".to_owned()));
    }

    #[test]
    fn mismatched_answers_are_refused() {
        let ask = scripted(&["a good long password", "a good long passwore"]);
        let error = read_confirmed(ask).unwrap_err();
        assert!(error.contains("do not match"), "{error}");
        assert!(!error.contains("good long"), "{error}");
        let ask = scripted(&["a good long password", "a good long password "]);
        assert!(
            read_confirmed(ask).is_err(),
            "a trailing space is a difference"
        );
    }

    #[test]
    fn a_bad_first_answer_is_refused_before_the_second_question() {
        let mut questions = Vec::new();
        let result = read_confirmed(|prompt| {
            questions.push(prompt.to_owned());
            Ok("short".to_owned())
        });
        let error = result.unwrap_err();
        assert!(error.contains("between 10 and 128"), "{error}");
        assert_eq!(questions, [NEW_PASSWORD_PROMPT]);
    }

    #[test]
    fn a_failed_read_is_reported() {
        let ask = scripted(&[]);
        let error = read_confirmed(ask).unwrap_err();
        assert!(error.contains("cannot read the password"), "{error}");
    }

    async fn business() -> (SqliteStore, gridflow_store::User) {
        let store = SqliteStore::in_memory().await.unwrap();
        let owner = store
            .initialize(
                BusinessSettings::new("Acme".to_owned(), Currency::parse("MXN").unwrap()),
                NewUser {
                    username: "daniel".to_owned(),
                    display_name: "Daniel".to_owned(),
                    password_hash: hash_password("the old password").unwrap(),
                    role: Role::Owner,
                },
                Vec::new(),
            )
            .await
            .unwrap();
        (store, owner)
    }

    fn never_asked() -> Result<String, String> {
        panic!("the password must not be asked for");
    }

    #[tokio::test]
    async fn an_owner_gets_the_new_password_and_loses_every_session() {
        let (store, owner) = business().await;
        let expires = Utc::now() + Duration::hours(1);
        store
            .create_session(owner.id, [1; 32], expires, None)
            .await
            .unwrap();

        let message = reset_owner(&store, "  DANIEL ", || Ok("the new password".to_owned()))
            .await
            .unwrap();
        assert_eq!(
            message,
            "password reset for daniel; all their sessions were closed"
        );
        let (_, hash) = store
            .credentials_by_username("daniel")
            .await
            .unwrap()
            .unwrap();
        assert!(verify_password("the new password", &hash));
        assert!(!verify_password("the old password", &hash));
        assert!(
            store
                .session_by_token_hash([1; 32], Utc::now())
                .await
                .unwrap()
                .is_none()
        );
    }

    #[tokio::test]
    async fn an_inactive_owner_is_activated_and_told_so() {
        let (store, owner) = business().await;
        let second = store
            .create_user(NewUser {
                username: "ana".to_owned(),
                display_name: "Ana".to_owned(),
                password_hash: hash_password("the old password").unwrap(),
                role: Role::Owner,
            })
            .await
            .unwrap();
        store
            .update_user(second.id, None, Some(false))
            .await
            .unwrap();

        let message = reset_owner(&store, "ana", || Ok("the new password".to_owned()))
            .await
            .unwrap();
        assert!(message.starts_with("password reset for ana;"), "{message}");
        assert!(message.contains("active again"), "{message}");
        assert!(store.user_by_id(second.id).await.unwrap().active);
        assert!(store.user_by_id(owner.id).await.unwrap().active);
    }

    #[tokio::test]
    async fn only_an_existing_owner_is_reset_and_nothing_is_asked_otherwise() {
        let (store, _) = business().await;
        store
            .create_user(NewUser {
                username: "maria".to_owned(),
                display_name: "Maria".to_owned(),
                password_hash: hash_password("the old password").unwrap(),
                role: Role::Bookkeeper,
            })
            .await
            .unwrap();
        for username in ["maria", "nobody", ""] {
            let error = reset_owner(&store, username, never_asked)
                .await
                .unwrap_err();
            assert!(
                error.contains("must exist and have the owner role"),
                "{username}: {error}"
            );
        }
        let (_, hash) = store
            .credentials_by_username("maria")
            .await
            .unwrap()
            .unwrap();
        assert!(verify_password("the old password", &hash));
    }

    #[tokio::test]
    async fn a_business_that_is_not_set_up_has_no_owner_to_reset() {
        let store = SqliteStore::in_memory().await.unwrap();
        let error = reset_owner(&store, "daniel", never_asked)
            .await
            .unwrap_err();
        assert!(error.contains("not set up"), "{error}");
    }

    #[tokio::test]
    async fn a_password_the_api_would_refuse_changes_nothing() {
        let (store, owner) = business().await;
        let expires = Utc::now() + Duration::hours(1);
        store
            .create_session(owner.id, [1; 32], expires, None)
            .await
            .unwrap();
        for password in ["", "tooshort1", &"x".repeat(129)] {
            let error = reset_owner(&store, "daniel", || Ok(password.to_owned()))
                .await
                .unwrap_err();
            assert!(error.contains("between 10 and 128"), "{error}");
        }
        let error = reset_owner(&store, "daniel", || Err("no input".to_owned()))
            .await
            .unwrap_err();
        assert_eq!(error, "no input");
        let (_, hash) = store
            .credentials_by_username("daniel")
            .await
            .unwrap()
            .unwrap();
        assert!(verify_password("the old password", &hash));
        assert!(
            store
                .session_by_token_hash([1; 32], Utc::now())
                .await
                .unwrap()
                .is_some()
        );
    }
}
