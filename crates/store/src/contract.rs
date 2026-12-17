//! The storage contract as an executable test suite.
//!
//! Every [`Store`] implementation runs [`run_all`] from its own test. Each check gets a fresh,
//! empty store from the factory and panics, with the check's name in the final message, if the
//! store misbehaves. Assertions stay engine-neutral: timestamps are whole seconds and rows are
//! compared by their stable fields, because engines store `created_at` with different precision.

use std::any::Any;
use std::collections::HashSet;
use std::panic::AssertUnwindSafe;

use chrono::{DateTime, Duration, Months, NaiveDate, Utc};
use futures::FutureExt;
use futures::future::BoxFuture;
use gridflow_core::{AccountRef, Currency, JournalEntry, JournalLine, SystemAccount};
use uuid::Uuid;

use crate::{
    BusinessSettings, DEFAULT_MXN_SERIAL_THRESHOLD, NewUser, REVERSED_ENTRY_NOT_FOUND, Role,
    Session, Store, StoreError, StoreTx, User,
};

/// Runs every contract check, each against a fresh empty store from `make`.
///
/// All checks run even if one fails; the final panic names every failing check.
pub async fn run_all<S: Store + 'static>(make: impl Fn() -> BoxFuture<'static, S>) {
    let mut failures: Vec<String> = Vec::new();
    macro_rules! run_check {
        ($check:ident) => {{
            let store = make().await;
            if let Err(payload) = AssertUnwindSafe($check(&store)).catch_unwind().await {
                failures.push(format!(
                    "{}: {}",
                    stringify!($check),
                    panic_message(payload.as_ref())
                ));
            }
        }};
    }

    run_check!(fresh_store_is_empty);
    run_check!(initialize_once);
    run_check!(usernames_are_normalized);
    run_check!(last_owner_guard);
    run_check!(concurrent_owner_demotions);
    run_check!(role_change_revokes_sessions);
    run_check!(noop_update_changes_nothing);
    run_check!(sessions_expire_and_revoke);
    run_check!(inactive_user_sessions_invalid);
    run_check!(unknown_ids_are_not_found);
    run_check!(journal_round_trip);
    run_check!(journal_atomic);
    run_check!(unbalanced_entry_rejected);
    run_check!(tx_commit_is_visible_and_drop_rolls_back);
    run_check!(tx_settings_reads_and_closes);
    run_check!(tx_writers_serialize);
    run_check!(tx_unknown_reversal_is_invalid);

    assert!(
        failures.is_empty(),
        "storage contract failed in {} check(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_owned()
    }
}

fn business(name: &str, currency: &str) -> BusinessSettings {
    BusinessSettings::new(
        name.to_owned(),
        Currency::parse(currency).expect("built-in currency"),
    )
}

fn new_user(username: &str, role: Role) -> NewUser {
    NewUser {
        username: username.to_owned(),
        display_name: format!("Display {}", username.trim()),
        password_hash: format!("hash-{}", username.trim()),
        role,
    }
}

async fn init_owner<S: Store>(store: &S) -> User {
    store
        .initialize(
            business("Contract Co", "MXN"),
            new_user("owner", Role::Owner),
        )
        .await
        .expect("initialize on a fresh store")
}

async fn add_user<S: Store>(store: &S, username: &str, role: Role) -> User {
    store
        .create_user(new_user(username, role))
        .await
        .unwrap_or_else(|error| panic!("create_user({username:?}) failed: {error}"))
}

fn essentials(user: &User) -> (Uuid, &str, &str, Role, bool) {
    (
        user.id,
        &user.username,
        &user.display_name,
        user.role,
        user.active,
    )
}

fn token(n: u8) -> [u8; 32] {
    [n; 32]
}

fn now() -> DateTime<Utc> {
    DateTime::from_timestamp(Utc::now().timestamp(), 0).expect("the current time is representable")
}

async fn open_session<S: Store>(
    store: &S,
    user: &User,
    n: u8,
    expires_at: DateTime<Utc>,
) -> Session {
    store
        .create_session(user.id, token(n), expires_at, None)
        .await
        .unwrap_or_else(|error| panic!("create_session(token {n}) failed: {error}"))
}

async fn lookup<S: Store>(store: &S, n: u8, at: DateTime<Utc>) -> Option<(Session, User)> {
    store
        .session_by_token_hash(token(n), at)
        .await
        .unwrap_or_else(|error| panic!("session_by_token_hash(token {n}) failed: {error}"))
}

async fn listed_ids<S: Store>(store: &S, user: &User, at: DateTime<Utc>) -> HashSet<Uuid> {
    store
        .list_sessions(user.id, at)
        .await
        .expect("list_sessions")
        .into_iter()
        .map(|session| session.id)
        .collect()
}

fn date(year: i32, month: u32, day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(year, month, day).expect("valid date")
}

fn line(account: &AccountRef, debit: i64, credit: i64, category_id: Option<Uuid>) -> JournalLine {
    JournalLine {
        account: account.clone(),
        debit,
        credit,
        category_id,
    }
}

fn entry(on: NaiveDate, memo: &str, lines: Vec<JournalLine>) -> JournalEntry {
    JournalEntry::new(on, memo.to_owned(), lines).expect("a balanced entry")
}

async fn balance<S: Store>(store: &S, account: &AccountRef, up_to: NaiveDate) -> i64 {
    store
        .account_balance(account, up_to)
        .await
        .unwrap_or_else(|error| panic!("account_balance({account:?}, {up_to}) failed: {error}"))
}

async fn post<S: Store>(store: &S, posted: &JournalEntry) {
    store
        .post_journal_entry(posted)
        .await
        .unwrap_or_else(|error| panic!("post_journal_entry({}) failed: {error}", posted.id));
}

async fn read<S: Store>(store: &S, id: Uuid) -> JournalEntry {
    store
        .journal_entry(id)
        .await
        .unwrap_or_else(|error| panic!("journal_entry({id}) failed: {error}"))
}

async fn fresh_store_is_empty<S: Store>(store: &S) {
    assert_eq!(store.is_initialized().await, Ok(false), "fresh store");
    assert_eq!(
        store.settings().await,
        Err(StoreError::NotFound),
        "settings() before initialize"
    );
    assert_eq!(
        store.list_users().await,
        Ok(Vec::new()),
        "fresh store users"
    );
    assert_eq!(store.schema_version().await, Ok(2), "schema_version");
    assert_eq!(
        store
            .account_balance(
                &AccountRef::System(SystemAccount::Revenue),
                date(2026, 12, 31)
            )
            .await,
        Ok(0),
        "balance of an account with no lines"
    );

    let settings = business("Acme", "MXN");
    assert_eq!(
        settings.serial_threshold,
        Some(DEFAULT_MXN_SERIAL_THRESHOLD)
    );
    assert_eq!(settings.closed_through, None);
    let owner = store
        .initialize(settings.clone(), new_user(" Boss ", Role::Owner))
        .await
        .expect("initialize");
    assert_eq!(owner.username, "boss");
    assert_eq!(owner.role, Role::Owner);
    assert!(owner.active, "the first owner is active");

    assert_eq!(store.is_initialized().await, Ok(true), "after initialize");
    assert_eq!(store.settings().await, Ok(settings), "stored settings");
    assert_eq!(
        store.schema_version().await,
        Ok(2),
        "schema_version after use"
    );

    let by_id = store.user_by_id(owner.id).await.expect("user_by_id");
    assert_eq!(essentials(&by_id), essentials(&owner));
    let users = store.list_users().await.expect("list_users");
    assert_eq!(users.len(), 1);
    assert_eq!(essentials(&users[0]), essentials(&owner));
    let (found, hash) = store
        .credentials_by_username("boss")
        .await
        .expect("credentials_by_username")
        .expect("the owner has credentials");
    assert_eq!(essentials(&found), essentials(&owner));
    assert_eq!(hash, "hash-Boss");
}

async fn initialize_once<S: Store>(store: &S) {
    let (alpha, beta) = tokio::join!(
        store.initialize(business("Alpha", "MXN"), new_user("alpha", Role::Owner)),
        store.initialize(business("Beta", "USD"), new_user("beta", Role::Owner)),
    );
    let (winner, winner_settings, loser) = match (alpha, beta) {
        (Ok(user), Err(error)) => (user, business("Alpha", "MXN"), error),
        (Err(error), Ok(user)) => (user, business("Beta", "USD"), error),
        (alpha, beta) => {
            panic!("exactly one concurrent initialize must succeed, got {alpha:?} and {beta:?}")
        }
    };
    assert_eq!(
        loser,
        StoreError::AlreadyInitialized,
        "the losing concurrent initialize"
    );
    assert_eq!(winner.role, Role::Owner);

    assert_eq!(
        store
            .initialize(business("Gamma", "EUR"), new_user("gamma", Role::Owner))
            .await,
        Err(StoreError::AlreadyInitialized),
        "a later initialize"
    );

    assert_eq!(
        store.settings().await,
        Ok(winner_settings),
        "settings belong to the winner only"
    );
    let users = store.list_users().await.expect("list_users");
    assert_eq!(users.len(), 1, "exactly one owner was created");
    assert_eq!(essentials(&users[0]), essentials(&winner));
}

async fn usernames_are_normalized<S: Store>(store: &S) {
    let boss = store
        .initialize(
            business("Contract Co", "MXN"),
            new_user(" Boss ", Role::Owner),
        )
        .await
        .expect("initialize");
    assert_eq!(boss.username, "boss", "initialize normalizes the owner");

    let daniel = store
        .create_user(NewUser {
            username: " Daniel ".to_owned(),
            display_name: "Daniel D.".to_owned(),
            password_hash: "hash-daniel".to_owned(),
            role: Role::Bookkeeper,
        })
        .await
        .expect("create_user");
    assert_eq!(daniel.username, "daniel");
    assert_eq!(daniel.display_name, "Daniel D.");
    assert_eq!(daniel.role, Role::Bookkeeper);
    assert!(daniel.active, "new users are active");

    for clash in ["DANIEL", "daniel", " daniel\t", "Boss", "BOSS "] {
        assert_eq!(
            store.create_user(new_user(clash, Role::Viewer)).await,
            Err(StoreError::Conflict("username_taken")),
            "create_user({clash:?})"
        );
    }

    let alvaro = add_user(store, " ÁLVARO ", Role::Viewer).await;
    assert_eq!(
        alvaro.username, "álvaro",
        "non-ASCII usernames lower-case too"
    );
    assert_eq!(
        store.create_user(new_user("álvaro", Role::Viewer)).await,
        Err(StoreError::Conflict("username_taken")),
        "non-ASCII clash"
    );

    assert_eq!(store.list_users().await.expect("list_users").len(), 3);

    for spelling in ["daniel ", "DANIEL", "  Daniel", "daniel"] {
        let (found, hash) = store
            .credentials_by_username(spelling)
            .await
            .expect("credentials_by_username")
            .unwrap_or_else(|| panic!("credentials_by_username({spelling:?}) found nothing"));
        assert_eq!(found.id, daniel.id, "{spelling:?}");
        assert_eq!(found.username, "daniel", "{spelling:?}");
        assert_eq!(hash, "hash-daniel", "{spelling:?}");
    }
    assert_eq!(
        store.credentials_by_username("nobody").await,
        Ok(None),
        "unknown username"
    );
    let by_id = store.user_by_id(daniel.id).await.expect("user_by_id");
    assert_eq!(by_id.username, "daniel");
}

async fn last_owner_guard<S: Store>(store: &S) {
    let at = now();
    let owner1 = init_owner(store).await;
    open_session(store, &owner1, 1, at + Duration::hours(1)).await;

    for (role, active, what) in [
        (Some(Role::Viewer), None, "demote"),
        (None, Some(false), "deactivate"),
        (Some(Role::Bookkeeper), Some(false), "demote and deactivate"),
    ] {
        assert_eq!(
            store.update_user(owner1.id, role, active).await,
            Err(StoreError::LastOwner),
            "{what} the only owner"
        );
    }
    assert!(
        lookup(store, 1, at).await.is_some(),
        "a rejected change revokes nothing"
    );
    let unchanged = store.user_by_id(owner1.id).await.expect("user_by_id");
    assert_eq!(
        unchanged.role,
        Role::Owner,
        "a rejected change writes nothing"
    );
    assert!(unchanged.active, "a rejected change writes nothing");

    let same = store
        .update_user(owner1.id, Some(Role::Owner), Some(true))
        .await
        .expect("restating the current role and flag is allowed");
    assert_eq!(essentials(&same), essentials(&owner1));
    assert!(
        lookup(store, 1, at).await.is_some(),
        "restating the current values is not a change and must not revoke sessions"
    );

    let owner2 = add_user(store, "second-owner", Role::Owner).await;
    let demoted = store
        .update_user(owner1.id, Some(Role::Viewer), None)
        .await
        .expect("demoting one of two owners");
    assert_eq!(demoted.role, Role::Viewer);
    assert!(demoted.active);
    let stored = store.user_by_id(owner1.id).await.expect("user_by_id");
    assert_eq!(stored.role, Role::Viewer, "the demotion is persisted");

    assert_eq!(
        store
            .update_user(owner2.id, Some(Role::Bookkeeper), None)
            .await,
        Err(StoreError::LastOwner),
        "demote the remaining owner"
    );
    assert_eq!(
        store.update_user(owner2.id, None, Some(false)).await,
        Err(StoreError::LastOwner),
        "deactivate the remaining owner"
    );

    let owner3 = add_user(store, "third-owner", Role::Owner).await;
    let off = store
        .update_user(owner3.id, None, Some(false))
        .await
        .expect("deactivating one of two active owners");
    assert!(!off.active);
    assert_eq!(
        store.update_user(owner2.id, Some(Role::Viewer), None).await,
        Err(StoreError::LastOwner),
        "an inactive owner does not count"
    );
    store
        .update_user(owner3.id, None, Some(true))
        .await
        .expect("reactivating an owner");
    store
        .update_user(owner2.id, Some(Role::Viewer), None)
        .await
        .expect("demoting an owner while another active owner remains");
}

async fn concurrent_owner_demotions<S: Store>(store: &S) {
    async fn active_owners<S: Store>(store: &S) -> Vec<User> {
        store
            .list_users()
            .await
            .expect("list_users")
            .into_iter()
            .filter(|user| user.role == Role::Owner && user.active)
            .collect()
    }

    let first = init_owner(store).await;
    let second = add_user(store, "second-owner", Role::Owner).await;
    assert_eq!(active_owners(store).await.len(), 2);

    let (a, b) = tokio::join!(
        store.update_user(first.id, Some(Role::Viewer), None),
        store.update_user(second.id, Some(Role::Viewer), None),
    );
    match (a, b) {
        (Ok(_), Err(error)) | (Err(error), Ok(_)) => assert_eq!(
            error,
            StoreError::LastOwner,
            "the rejected concurrent demotion"
        ),
        (a, b) => {
            panic!("exactly one of two concurrent demotions must succeed, got {a:?} and {b:?}")
        }
    }
    let survivors = active_owners(store).await;
    assert_eq!(
        survivors.len(),
        1,
        "concurrent demotions must leave exactly one active owner"
    );

    let demoted = if survivors[0].id == first.id {
        &second
    } else {
        &first
    };
    store
        .update_user(demoted.id, Some(Role::Owner), None)
        .await
        .expect("promoting back to owner");
    assert_eq!(active_owners(store).await.len(), 2);

    let (a, b) = tokio::join!(
        store.update_user(first.id, None, Some(false)),
        store.update_user(second.id, None, Some(false)),
    );
    match (a, b) {
        (Ok(_), Err(error)) | (Err(error), Ok(_)) => assert_eq!(
            error,
            StoreError::LastOwner,
            "the rejected concurrent deactivation"
        ),
        (a, b) => {
            panic!("exactly one of two concurrent deactivations must succeed, got {a:?} and {b:?}")
        }
    }
    assert_eq!(
        active_owners(store).await.len(),
        1,
        "concurrent deactivations must leave exactly one active owner"
    );
}

async fn role_change_revokes_sessions<S: Store>(store: &S) {
    let at = now();
    let expires = at + Duration::hours(1);
    let owner = init_owner(store).await;
    let bookkeeper = add_user(store, "bookkeeper", Role::Bookkeeper).await;
    open_session(store, &bookkeeper, 1, expires).await;
    open_session(store, &bookkeeper, 2, expires).await;
    open_session(store, &owner, 3, expires).await;
    for n in [1, 2, 3] {
        assert!(
            lookup(store, n, at).await.is_some(),
            "token {n} is valid before the role change"
        );
    }

    let updated = store
        .update_user(bookkeeper.id, Some(Role::Viewer), None)
        .await
        .expect("update_user");
    assert_eq!(updated.role, Role::Viewer);

    for n in [1, 2] {
        assert!(
            lookup(store, n, at).await.is_none(),
            "token {n} must be revoked by the role change"
        );
    }
    assert!(
        listed_ids(store, &bookkeeper, at).await.is_empty(),
        "no active sessions remain"
    );
    assert!(
        lookup(store, 3, at).await.is_some(),
        "other users' sessions are untouched"
    );

    open_session(store, &bookkeeper, 4, expires).await;
    let (_, user) = lookup(store, 4, at)
        .await
        .expect("a session created after the change is valid");
    assert_eq!(user.role, Role::Viewer, "the session sees the new role");
}

async fn noop_update_changes_nothing<S: Store>(store: &S) {
    let at = now();
    init_owner(store).await;
    let bookkeeper = add_user(store, "bookkeeper", Role::Bookkeeper).await;
    open_session(store, &bookkeeper, 1, at + Duration::hours(1)).await;

    let same = store
        .update_user(bookkeeper.id, None, None)
        .await
        .expect("update_user with nothing to change");
    assert_eq!(essentials(&same), essentials(&bookkeeper));
    assert!(
        lookup(store, 1, at).await.is_some(),
        "a no-op update must not revoke sessions"
    );

    let restated = store
        .update_user(bookkeeper.id, Some(Role::Bookkeeper), Some(true))
        .await
        .expect("restating the current role and flag");
    assert_eq!(essentials(&restated), essentials(&bookkeeper));
    assert!(
        lookup(store, 1, at).await.is_some(),
        "restating the current values must not revoke sessions"
    );
}

async fn sessions_expire_and_revoke<S: Store>(store: &S) {
    let at = now();
    init_owner(store).await;
    let bookkeeper = add_user(store, "bookkeeper", Role::Bookkeeper).await;
    let other = add_user(store, "other", Role::Viewer).await;

    let live = store
        .create_session(
            bookkeeper.id,
            token(1),
            at + Duration::hours(1),
            Some("contract-agent".to_owned()),
        )
        .await
        .expect("create_session");
    assert_eq!(live.user_id, bookkeeper.id);
    assert_eq!(live.expires_at, at + Duration::hours(1));
    assert_eq!(live.user_agent.as_deref(), Some("contract-agent"));
    let expired = open_session(store, &bookkeeper, 2, at - Duration::hours(1)).await;
    let doomed = open_session(store, &bookkeeper, 3, at + Duration::hours(1)).await;
    open_session(store, &other, 4, at + Duration::hours(1)).await;

    let (session, user) = lookup(store, 1, at).await.expect("a live session");
    assert_eq!(session.id, live.id);
    assert_eq!(session.user_id, bookkeeper.id);
    assert_eq!(session.user_agent.as_deref(), Some("contract-agent"));
    assert_eq!(user.id, bookkeeper.id);
    assert_eq!(user.role, Role::Bookkeeper);

    assert!(lookup(store, 99, at).await.is_none(), "unknown token");
    assert!(lookup(store, 2, at).await.is_none(), "expired session");
    assert!(
        lookup(store, 1, at + Duration::hours(2)).await.is_none(),
        "expiry is judged against the supplied `now`"
    );
    assert!(
        lookup(store, 1, at).await.is_some(),
        "an expired lookup does not destroy the session"
    );

    let later = at + Duration::minutes(10);
    assert!(lookup(store, 1, later).await.is_some());
    let seen = store
        .list_sessions(bookkeeper.id, later)
        .await
        .expect("list_sessions")
        .into_iter()
        .find(|session| session.id == live.id)
        .expect("the live session is listed");
    assert_eq!(seen.last_seen_at, later, "a hit updates last_seen_at");

    assert_eq!(
        listed_ids(store, &bookkeeper, at).await,
        HashSet::from([live.id, doomed.id]),
        "list_sessions excludes the expired session"
    );
    assert!(
        !listed_ids(store, &bookkeeper, at)
            .await
            .contains(&expired.id)
    );
    assert!(
        listed_ids(store, &bookkeeper, at + Duration::hours(2))
            .await
            .is_empty(),
        "nothing is active after every expiry"
    );

    assert_eq!(
        store.revoke_session(other.id, doomed.id).await,
        Err(StoreError::NotFound),
        "revoking another user's session"
    );
    assert!(
        lookup(store, 3, at).await.is_some(),
        "a refused revoke leaves the session valid"
    );
    assert_eq!(
        store
            .revoke_session(bookkeeper.id, Uuid::from_u128(0xDEAD))
            .await,
        Err(StoreError::NotFound),
        "revoking an unknown session"
    );

    store
        .revoke_session(bookkeeper.id, doomed.id)
        .await
        .expect("revoke_session");
    assert!(lookup(store, 3, at).await.is_none(), "revoked session");
    assert_eq!(
        listed_ids(store, &bookkeeper, at).await,
        HashSet::from([live.id]),
        "list_sessions excludes the revoked session"
    );
    assert!(lookup(store, 1, at).await.is_some(), "siblings stay valid");
    assert!(
        lookup(store, 4, at).await.is_some(),
        "other users stay valid"
    );
}

async fn inactive_user_sessions_invalid<S: Store>(store: &S) {
    let at = now();
    let expires = at + Duration::hours(1);
    let owner = init_owner(store).await;
    let bookkeeper = add_user(store, "bookkeeper", Role::Bookkeeper).await;
    open_session(store, &bookkeeper, 1, expires).await;
    open_session(store, &bookkeeper, 2, expires).await;
    open_session(store, &owner, 3, expires).await;
    assert!(lookup(store, 1, at).await.is_some(), "valid while active");

    let off = store
        .update_user(bookkeeper.id, None, Some(false))
        .await
        .expect("deactivate");
    assert!(!off.active);
    assert_eq!(off.role, Role::Bookkeeper);
    for n in [1, 2] {
        assert!(
            lookup(store, n, at).await.is_none(),
            "token {n} of an inactive user"
        );
    }
    assert!(
        lookup(store, 3, at).await.is_some(),
        "other users' sessions are untouched"
    );

    if store
        .create_session(bookkeeper.id, token(5), expires, None)
        .await
        .is_ok()
    {
        assert!(
            lookup(store, 5, at).await.is_none(),
            "a session created for an inactive user must not authenticate"
        );
    }

    let on = store
        .update_user(bookkeeper.id, None, Some(true))
        .await
        .expect("reactivate");
    assert!(on.active);
    assert!(
        lookup(store, 1, at).await.is_none(),
        "deactivation revoked the old sessions for good"
    );
    open_session(store, &bookkeeper, 4, expires).await;
    assert!(
        lookup(store, 4, at).await.is_some(),
        "a reactivated user can open new sessions"
    );
}

async fn unknown_ids_are_not_found<S: Store>(store: &S) {
    init_owner(store).await;
    let ghost = Uuid::from_u128(0x6057);
    assert_eq!(
        store.user_by_id(ghost).await,
        Err(StoreError::NotFound),
        "user_by_id"
    );
    assert_eq!(
        store.update_user(ghost, Some(Role::Viewer), None).await,
        Err(StoreError::NotFound),
        "update_user with changes"
    );
    assert_eq!(
        store.update_user(ghost, None, None).await,
        Err(StoreError::NotFound),
        "update_user without changes"
    );
    assert_eq!(
        store.journal_entry(ghost).await,
        Err(StoreError::NotFound),
        "journal_entry"
    );
    assert_eq!(
        store.credentials_by_username("ghost").await,
        Ok(None),
        "credentials_by_username"
    );
    assert_eq!(
        store.session_by_token_hash(token(7), now()).await,
        Ok(None),
        "session_by_token_hash"
    );
    assert_eq!(
        store.revoke_session(ghost, ghost).await,
        Err(StoreError::NotFound),
        "revoke_session"
    );
}

async fn journal_round_trip<S: Store>(store: &S) {
    const BIG: i64 = 9_007_199_254_740_993;
    let cash = AccountRef::Money(Uuid::from_u128(0xC0FFEE));
    let bank = AccountRef::Money(Uuid::from_u128(0xBA4C));
    let reserve = AccountRef::Money(Uuid::from_u128(0x5EED));
    let never_used = AccountRef::Money(Uuid::from_u128(0x404));
    let revenue = AccountRef::System(SystemAccount::Revenue);
    let vat = AccountRef::System(SystemAccount::VatOutputPending);
    let other_income = AccountRef::System(SystemAccount::OtherIncome);
    let inventory = AccountRef::System(SystemAccount::Inventory);
    let category = Uuid::from_u128(0xCA7);

    let sale = entry(
        date(2026, 12, 10),
        "Venta de mostrador",
        vec![
            line(&revenue, 0, 100_000, Some(category)),
            line(&cash, 116_000, 0, None),
            line(&vat, 0, 16_000, None),
        ],
    );
    let bank_sale = entry(
        date(2026, 12, 20),
        "Venta — café ñ 日本",
        vec![
            line(&bank, 50_000, 0, None),
            line(&revenue, 0, 50_000, None),
        ],
    );
    let huge = entry(
        date(2026, 12, 25),
        "",
        vec![
            line(&reserve, BIG, 0, None),
            line(&other_income, 0, BIG, None),
        ],
    );
    for posted in [&sale, &bank_sale, &huge] {
        post(store, posted).await;
    }

    for expected in [&sale, &bank_sale, &huge] {
        assert_eq!(
            &read(store, expected.id).await,
            expected,
            "entry {:?} must read back identical, lines in order",
            expected.memo
        );
    }

    let before_sale = date(2026, 12, 9);
    assert_eq!(balance(store, &cash, before_sale).await, 0);
    assert_eq!(balance(store, &revenue, before_sale).await, 0);

    let sale_day = date(2026, 12, 10);
    assert_eq!(balance(store, &cash, sale_day).await, 116_000, "debit side");
    assert_eq!(
        balance(store, &revenue, sale_day).await,
        -100_000,
        "credit side"
    );
    assert_eq!(balance(store, &vat, sale_day).await, -16_000);
    assert_eq!(
        balance(store, &bank, sale_day).await,
        0,
        "a later entry is excluded"
    );

    assert_eq!(balance(store, &bank, date(2026, 12, 19)).await, 0);
    assert_eq!(balance(store, &bank, date(2026, 12, 20)).await, 50_000);
    assert_eq!(balance(store, &revenue, date(2026, 12, 20)).await, -150_000);

    let year_end = date(2026, 12, 31);
    assert_eq!(balance(store, &cash, year_end).await, 116_000);
    assert_eq!(balance(store, &revenue, year_end).await, -150_000);
    assert_eq!(
        balance(store, &reserve, year_end).await,
        BIG,
        "amounts beyond 2^53 stay exact"
    );
    assert_eq!(balance(store, &other_income, year_end).await, -BIG);
    assert_eq!(balance(store, &inventory, year_end).await, 0);
    assert_eq!(balance(store, &never_used, year_end).await, 0);

    let reversal = sale.reversal(date(2026, 12, 12));
    post(store, &reversal).await;
    let stored = read(store, reversal.id).await;
    assert_eq!(stored, reversal, "a reversal reads back identical");
    assert_eq!(stored.reverses, Some(sale.id));
    assert_eq!(balance(store, &cash, date(2026, 12, 11)).await, 116_000);
    assert_eq!(balance(store, &cash, date(2026, 12, 12)).await, 0);
    assert_eq!(balance(store, &revenue, date(2026, 12, 12)).await, 0);
    assert_eq!(balance(store, &revenue, year_end).await, -50_000);
    assert_eq!(balance(store, &vat, year_end).await, 0);
}

async fn journal_atomic<S: Store>(store: &S) {
    let cash = AccountRef::Money(Uuid::from_u128(0xC0FFEE));
    let bank = AccountRef::Money(Uuid::from_u128(0xBA4C));
    let revenue = AccountRef::System(SystemAccount::Revenue);
    let year_end = date(2026, 12, 31);

    let original = entry(
        date(2026, 12, 10),
        "original",
        vec![line(&cash, 100, 0, None), line(&revenue, 0, 100, None)],
    );
    post(store, &original).await;

    let duplicate = JournalEntry {
        date: date(2026, 12, 11),
        memo: "same id, different content".to_owned(),
        lines: vec![
            line(&cash, 7, 0, None),
            line(&bank, 3, 0, None),
            line(&revenue, 0, 10, None),
        ],
        ..original.clone()
    };
    assert!(
        store.post_journal_entry(&duplicate).await.is_err(),
        "posting an existing id must fail"
    );
    assert_eq!(balance(store, &cash, year_end).await, 100);
    assert_eq!(balance(store, &bank, year_end).await, 0);
    assert_eq!(balance(store, &revenue, year_end).await, -100);
    assert_eq!(
        read(store, original.id).await,
        original,
        "the stored entry is untouched"
    );
}

async fn unbalanced_entry_rejected<S: Store>(store: &S) {
    let cash = AccountRef::Money(Uuid::from_u128(0xC0FFEE));
    let revenue = AccountRef::System(SystemAccount::Revenue);
    let vat = AccountRef::System(SystemAccount::VatOutputPending);
    let year_end = date(2026, 12, 31);

    let original = entry(
        date(2026, 12, 10),
        "original",
        vec![line(&cash, 100, 0, None), line(&revenue, 0, 100, None)],
    );
    post(store, &original).await;

    let cases = [
        (
            "unbalanced",
            vec![line(&cash, 100, 0, None), line(&revenue, 0, 99, None)],
        ),
        ("single line", vec![line(&cash, 100, 0, None)]),
        ("no lines", Vec::new()),
        (
            "zero line",
            vec![
                line(&cash, 100, 0, None),
                line(&revenue, 0, 100, None),
                line(&vat, 0, 0, None),
            ],
        ),
        (
            "line with both sides",
            vec![line(&cash, 5, 5, None), line(&revenue, 0, 5, None)],
        ),
        (
            "negative line",
            vec![line(&cash, 100, 0, None), line(&revenue, 0, -100, None)],
        ),
        (
            "sums that overflow",
            vec![
                line(&cash, i64::MAX, 0, None),
                line(&cash, 1, 0, None),
                line(&revenue, 0, i64::MAX, None),
            ],
        ),
    ];
    for (name, lines) in cases {
        let rejected = JournalEntry {
            id: Uuid::now_v7(),
            date: date(2026, 12, 11),
            memo: name.to_owned(),
            reverses: None,
            lines,
        };
        let result = store.post_journal_entry(&rejected).await;
        assert!(
            matches!(result, Err(StoreError::Invalid(_))),
            "{name}: expected Invalid, got {result:?}"
        );
        assert_eq!(
            store.journal_entry(rejected.id).await,
            Err(StoreError::NotFound),
            "{name}: a rejected entry leaves nothing behind"
        );
    }

    assert_eq!(balance(store, &cash, year_end).await, 100);
    assert_eq!(balance(store, &revenue, year_end).await, -100);
    assert_eq!(balance(store, &vat, year_end).await, 0);
    assert_eq!(
        read(store, original.id).await,
        original,
        "the stored entry is untouched"
    );
}

async fn begin<S: Store>(store: &S) -> Box<dyn StoreTx> {
    store
        .begin()
        .await
        .unwrap_or_else(|error| panic!("begin failed: {error}"))
}

async fn tx_commit_is_visible_and_drop_rolls_back<S: Store>(store: &S) {
    let cash = AccountRef::Money(Uuid::from_u128(0xC0FFEE));
    let revenue = AccountRef::System(SystemAccount::Revenue);
    let year_end = date(2026, 12, 31);

    let kept = entry(
        date(2026, 12, 10),
        "committed",
        vec![line(&cash, 100, 0, None), line(&revenue, 0, 100, None)],
    );
    let mut tx = begin(store).await;
    tx.post_journal_entry(&kept)
        .await
        .expect("post_journal_entry in a transaction");
    tx.commit().await.expect("commit");
    assert_eq!(
        read(store, kept.id).await,
        kept,
        "a committed entry is visible"
    );

    let dropped = entry(
        date(2026, 12, 11),
        "dropped",
        vec![line(&cash, 40, 0, None), line(&revenue, 0, 40, None)],
    );
    let mut tx = begin(store).await;
    tx.post_journal_entry(&dropped)
        .await
        .expect("post_journal_entry in a transaction");
    drop(tx);
    assert_eq!(
        store.journal_entry(dropped.id).await,
        Err(StoreError::NotFound),
        "dropping a transaction without commit rolls it back"
    );
    assert_eq!(balance(store, &cash, year_end).await, 100);
    assert_eq!(balance(store, &revenue, year_end).await, -100);

    let mut tx = begin(store).await;
    tx.post_journal_entry(&dropped)
        .await
        .expect("the rolled-back id is free again");
    tx.commit().await.expect("commit");
    assert_eq!(read(store, dropped.id).await, dropped);
}

async fn tx_settings_reads_and_closes<S: Store>(store: &S) {
    let mut tx = begin(store).await;
    assert_eq!(
        tx.settings_for_posting().await,
        Err(StoreError::NotFound),
        "settings_for_posting before initialize"
    );
    assert_eq!(
        tx.lock_settings().await,
        Err(StoreError::NotFound),
        "lock_settings before initialize"
    );
    assert_eq!(
        tx.set_closed_through(date(2027, 1, 31)).await,
        Err(StoreError::NotFound),
        "set_closed_through before initialize"
    );
    drop(tx);

    init_owner(store).await;
    let expected = business("Contract Co", "MXN");
    let mut tx = begin(store).await;
    let read_for_posting = tx
        .settings_for_posting()
        .await
        .expect("settings_for_posting");
    assert_eq!(read_for_posting, expected, "settings_for_posting");
    assert_eq!(read_for_posting.closed_through, None);
    tx.commit().await.expect("commit a read-only transaction");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.lock_settings().await,
        Ok(expected.clone()),
        "lock_settings"
    );
    tx.set_closed_through(date(2027, 1, 31))
        .await
        .expect("set_closed_through");
    assert_eq!(
        tx.settings_for_posting().await.map(|s| s.closed_through),
        Ok(Some(date(2027, 1, 31))),
        "a transaction sees its own write"
    );
    tx.commit().await.expect("commit");
    assert_eq!(
        store.settings().await,
        Ok(BusinessSettings {
            closed_through: Some(date(2027, 1, 31)),
            ..expected.clone()
        }),
        "the committed close"
    );

    let mut tx = begin(store).await;
    tx.lock_settings().await.expect("lock_settings");
    tx.set_closed_through(date(2027, 2, 28))
        .await
        .expect("set_closed_through");
    drop(tx);
    assert_eq!(
        store.settings().await.map(|s| s.closed_through),
        Ok(Some(date(2027, 1, 31))),
        "a dropped close changes nothing"
    );
}

/// The month end after the month end `day`.
fn next_month_end(day: NaiveDate) -> NaiveDate {
    let first_of_next = day.succ_opt().expect("a representable date");
    first_of_next
        .checked_add_months(Months::new(1))
        .and_then(|first_after| first_after.pred_opt())
        .expect("a representable date")
}

async fn tx_writers_serialize<S: Store>(store: &S) {
    init_owner(store).await;
    let mut tx = begin(store).await;
    tx.lock_settings().await.expect("lock_settings");
    tx.set_closed_through(date(2027, 1, 31))
        .await
        .expect("set_closed_through");
    tx.commit().await.expect("commit");

    // `join!` starts both writers in the same poll, so they race for the lock. Each one holds
    // what it read for a while before writing it back: without the lock, both would read
    // January and one advance would be lost.
    let advance = || async {
        let mut tx = begin(store).await;
        let read = tx
            .lock_settings()
            .await
            .expect("lock_settings")
            .closed_through
            .expect("a closed period");
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        tx.set_closed_through(next_month_end(read))
            .await
            .expect("set_closed_through");
        tx.commit().await.expect("commit");
        read
    };
    let (first, second) = tokio::join!(advance(), advance());
    let mut seen = [first, second];
    seen.sort();
    assert_eq!(
        seen,
        [date(2027, 1, 31), date(2027, 2, 28)],
        "the second writer must read what the first one wrote"
    );
    assert_eq!(
        store.settings().await.map(|s| s.closed_through),
        Ok(Some(date(2027, 3, 31))),
        "both advances are kept"
    );
}

async fn tx_unknown_reversal_is_invalid<S: Store>(store: &S) {
    let cash = AccountRef::Money(Uuid::from_u128(0xC0FFEE));
    let revenue = AccountRef::System(SystemAccount::Revenue);
    let year_end = date(2026, 12, 31);
    let refused = Err(StoreError::Invalid(REVERSED_ENTRY_NOT_FOUND.to_owned()));

    let orphan = JournalEntry {
        id: Uuid::now_v7(),
        date: date(2026, 12, 12),
        memo: "reverses an entry that does not exist".to_owned(),
        reverses: Some(Uuid::now_v7()),
        lines: vec![line(&cash, 100, 0, None), line(&revenue, 0, 100, None)],
    };
    assert_eq!(
        store.post_journal_entry(&orphan).await,
        refused,
        "Store::post_journal_entry of an orphan reversal"
    );
    let mut tx = begin(store).await;
    assert_eq!(
        tx.post_journal_entry(&orphan).await,
        refused,
        "StoreTx::post_journal_entry of an orphan reversal"
    );
    drop(tx);
    assert_eq!(
        store.journal_entry(orphan.id).await,
        Err(StoreError::NotFound),
        "a refused post leaves no header behind"
    );
    assert_eq!(balance(store, &cash, year_end).await, 0);
    assert_eq!(balance(store, &revenue, year_end).await, 0);

    let original = entry(
        date(2026, 12, 10),
        "original",
        vec![line(&cash, 100, 0, None), line(&revenue, 0, 100, None)],
    );
    let reversal = original.reversal(date(2026, 12, 11));
    let mut tx = begin(store).await;
    tx.post_journal_entry(&original).await.expect("original");
    tx.post_journal_entry(&reversal)
        .await
        .expect("a reversal of an entry posted earlier in the same transaction");
    tx.commit().await.expect("commit");
    assert_eq!(read(store, reversal.id).await, reversal);
    assert_eq!(balance(store, &cash, year_end).await, 0);
}
