//! The command line of `gridflow-api`: which arguments it understands and `reset-owner`, which
//! sets a new password for an owner who can no longer sign in.

use std::io::{self, BufRead, IsTerminal, Read};

use gridflow_store::{Role, Store, StoreError, normalize_username};
use thiserror::Error;

use crate::auth::password::{MAX_PASSWORD_CHARS, hash_password_blocking, validate_password};
use crate::config::{database_url_from_env, open_existing_store, redact_url_password};
use crate::error::ApiError;

/// What `--help` prints, and what follows a usage error.
pub const USAGE: &str = "\
Usage:
  gridflow-api                          Run the API server
  gridflow-api reset-owner <USERNAME>   Set a new password for an owner who is locked out
  gridflow-api --help                   Show this help

The server is configured through environment variables (see the README). reset-owner only
reads GRIDFLOW_DATABASE_URL (default sqlite://gridflow.db) and opens that database like the
server does, applying pending migrations first, but it never creates a missing SQLite file.

reset-owner never takes the password as an argument, which other users of the machine could
read. On a terminal it asks for the new password twice, without echoing it. When standard
input is not a terminal it reads the password from the first line of standard input:

  printf '%s\\n' \"$NEW_PASSWORD\" | gridflow-api reset-owner daniel

The password follows the same rules as the API (10 to 128 characters). The owner is made
active again if they were inactive, and all of their sessions are closed.";

/// What the command line asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// No arguments: run the API server.
    Serve,
    /// Set a new password for the owner with this username.
    ResetOwner { username: String },
    /// Print [`USAGE`] and succeed.
    Help,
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
}

/// Reads the arguments that follow the program name.
pub fn parse_args<I>(args: I) -> Result<Command, UsageError>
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
        _ => Err(UsageError::UnknownCommand),
    }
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

    #[test]
    fn help_is_a_command_of_its_own() {
        for values in [
            &["--help"][..],
            &["-h"],
            &["help"],
            &["reset-owner", "--help"],
            &["reset-owner", "-h"],
        ] {
            assert_eq!(args(values), Ok(Command::Help), "{values:?}");
        }
    }

    #[test]
    fn anything_else_is_a_usage_error() {
        let cases: [(&[&str], UsageError); 8] = [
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
