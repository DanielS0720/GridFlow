//! The storage contract as an executable test suite.
//!
//! Every [`Store`] implementation runs [`run_all`] from its own test. Each check gets a fresh,
//! empty store from the factory and panics, with the check's name in the final message, if the
//! store misbehaves. Assertions stay engine-neutral: timestamps are whole seconds and rows are
//! compared by their stable fields, because engines store `created_at` with different precision.

use std::any::Any;
use std::collections::{BTreeMap, HashSet};
use std::panic::AssertUnwindSafe;

use chrono::{DateTime, Duration, Months, NaiveDate, Utc};
use futures::FutureExt;
use futures::future::BoxFuture;
use gridflow_core::{
    AccountRef, AccountTotal, AssetCategory, CategoryLevel, Currency, DateRange, ExchangeRate,
    IsrBasis, IsrConfig, JournalEntry, JournalLine, Quantity, SystemAccount, TaxRegime,
    TaxTreatment,
};
use uuid::Uuid;

use crate::{
    AdjustmentKind, AssetStatus, BusinessProfile, BusinessSettings, Category, Consumption, Contact,
    ContactKind, CostAdjustment, CostChange, CostTarget, DEFAULT_MXN_SERIAL_THRESHOLD, Direction,
    FixedAsset, FixedAssetAt, IdempotencyRecord, InventoryLayer, LaterConsumption, ListedOperation,
    Logo, MoneyAccount, MoneyAccountKind, MoneyMovement, MoneyMovementRow, NewCategory, NewContact,
    NewMoneyAccount, NewProduct, NewRecipe, NewUser, OpenItem, OpenItemAt, OpenItemKind, Operation,
    OperationDetail, OperationFilter, OperationKind, OperationLine, OperationStatus, Produced,
    Product, ProductKind, ProductionRole, REVERSED_ENTRY_NOT_FOUND, Recipe, RecipeLine, ReportLine,
    ReportReader, Role, SerialItem, SerialMovement, SerialStatus, Session, SettlementRow, StockRow,
    Store, StoreError, StoreTx, User,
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
    run_check!(schema_version_is_13);
    run_check!(initialize_once);
    run_check!(usernames_are_normalized);
    run_check!(last_owner_guard);
    run_check!(concurrent_owner_demotions);
    run_check!(role_change_revokes_sessions);
    run_check!(noop_update_changes_nothing);
    run_check!(sessions_expire_and_revoke);
    run_check!(list_all_sessions_spans_users);
    run_check!(revoke_any_session_rules);
    run_check!(inactive_user_sessions_invalid);
    run_check!(set_password_revokes_sessions);
    run_check!(set_password_activation);
    run_check!(unknown_ids_are_not_found);
    run_check!(journal_round_trip);
    run_check!(journal_atomic);
    run_check!(unbalanced_entry_rejected);
    run_check!(tx_commit_is_visible_and_drop_rolls_back);
    run_check!(tx_settings_reads_and_closes);
    run_check!(tx_writers_serialize);
    run_check!(tx_unknown_reversal_is_invalid);
    run_check!(tx_reads_journal_entries);
    run_check!(initialize_seeds_categories);
    run_check!(initialize_with_duplicate_seeds_writes_nothing);
    run_check!(master_data_round_trip);
    run_check!(product_sku_and_name_are_case_insensitive);
    run_check!(tx_master_data_reads);
    run_check!(tx_product_locks_serialize);
    run_check!(settings_can_be_updated);
    run_check!(settings_report_fields_round_trip);
    run_check!(settings_vat_rates_round_trip);
    run_check!(profile_and_logo_round_trip);
    run_check!(operations_round_trip);
    run_check!(open_item_settlement_round_trip);
    run_check!(open_items_carry_their_document_date);
    run_check!(money_balances_sum_movements);
    run_check!(money_account_balance_sees_own_writes);
    run_check!(uncommitted_operation_leaves_nothing);
    run_check!(list_operations_filters);
    run_check!(list_operations_is_capped);
    run_check!(list_operations_pages_without_gaps_or_repeats);
    run_check!(active_operation_queries);
    run_check!(dependents_follow_related_and_settlements);
    run_check!(lines_sourced_from_follow_kind_and_status);
    run_check!(operation_dates_read_by_id);
    run_check!(latest_rate_follows_date_status_and_currency);
    run_check!(tx_operation_locks_serialize);
    run_check!(layers_fifo_order);
    run_check!(consumption_updates_layer);
    run_check!(layer_writes_are_checked);
    run_check!(layer_costs_can_be_lowered);
    run_check!(layers_read_by_id);
    run_check!(cost_adjustments_round_trip);
    run_check!(negative_cost_adjustment_round_trips);
    run_check!(zero_cost_adjustment_is_invalid);
    run_check!(claimed_key_is_found_after_commit);
    run_check!(rolled_back_key_is_free);
    run_check!(serial_items_unique_per_product);
    run_check!(serial_items_lookup_and_status);
    run_check!(returned_and_written_off_serials_are_free);
    run_check!(serial_movements_round_trip);
    run_check!(serial_stock_dates_follow_the_latest_active_arrival);
    run_check!(serial_stock_dates_count_later_cancellations);
    run_check!(later_consumptions_follow_dates_and_cancellations);
    run_check!(layer_last_moved_follows_uses_and_cancellations);
    run_check!(cost_changes_follow_open_goods_and_later_cancellations);
    run_check!(tx_serial_item_locks_serialize);
    run_check!(stock_sums_layers_and_serials);
    run_check!(stock_layer_cost_overflow_fails_loudly);
    run_check!(stock_layer_quantity_overflow_fails_loudly);
    run_check!(stock_serial_cost_overflow_fails_loudly);
    run_check!(concurrent_layer_consumption);
    run_check!(fixed_asset_round_trip);
    run_check!(fixed_asset_writes_are_checked);
    run_check!(tx_fixed_asset_locks_serialize);
    run_check!(adjustment_kind_written);
    run_check!(production_lines_keep_their_role);
    run_check!(listed_orders_say_what_they_made);
    run_check!(put_then_read_recipe);
    run_check!(put_replaces_the_lines);
    run_check!(recipe_of_unknown_product_is_invalid);
    run_check!(delete_recipe_then_not_found);
    run_check!(list_recipes_by_product_name);
    run_check!(tx_reads_the_recipe);
    run_check!(concurrent_recipe_writes_never_mix);
    run_check!(reports_account_totals_by_category_and_range);
    run_check!(reports_lines_count_cancellations_on_their_date);
    run_check!(reports_cancel_same_day_nets_zero);
    run_check!(reports_cash_income_excludes_vat_and_refunds);
    run_check!(reports_stock_at_matches_inventory_ledger);
    run_check!(reports_open_items_at_match_receivables_and_payables);
    run_check!(reports_money_balances_at);
    run_check!(reports_movements_truncate);
    run_check!(reports_fixed_assets_at);
    run_check!(backup_to_copies_or_is_unsupported);

    assert!(
        failures.is_empty(),
        "storage contract failed in {} check(s):\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// Runs the checks that need a reader and a writer on separate connections at the same time,
/// each against a fresh empty store from `make`.
///
/// Only stores with more than one connection can pass them: run this for a file-backed SQLite
/// store and for PostgreSQL, not for `SqliteStore::in_memory`, whose single connection the open
/// snapshot would hold while the writer waits for it.
pub async fn run_concurrent<S: Store + 'static>(make: impl Fn() -> BoxFuture<'static, S>) {
    let store = make().await;
    let outcome = AssertUnwindSafe(tokio::time::timeout(
        std::time::Duration::from_secs(30),
        reports_snapshot_ignores_later_writes(&store),
    ))
    .catch_unwind()
    .await;
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(_)) => panic!("reports_snapshot_ignores_later_writes: timed out"),
        Err(payload) => panic!(
            "reports_snapshot_ignores_later_writes: {}",
            panic_message(payload.as_ref())
        ),
    }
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
            Vec::new(),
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
        .initialize(
            settings.clone(),
            new_user(" Boss ", Role::Owner),
            Vec::new(),
        )
        .await
        .expect("initialize");
    assert_eq!(owner.username, "boss");
    assert_eq!(owner.role, Role::Owner);
    assert!(owner.active, "the first owner is active");

    assert_eq!(store.is_initialized().await, Ok(true), "after initialize");
    assert_eq!(store.settings().await, Ok(settings), "stored settings");
    assert_eq!(
        store.schema_version().await,
        Ok(13),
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

async fn schema_version_is_13<S: Store>(store: &S) {
    assert_eq!(store.schema_version().await, Ok(13));
}

async fn initialize_once<S: Store>(store: &S) {
    let (alpha, beta) = tokio::join!(
        store.initialize(
            business("Alpha", "MXN"),
            new_user("alpha", Role::Owner),
            Vec::new()
        ),
        store.initialize(
            business("Beta", "USD"),
            new_user("beta", Role::Owner),
            Vec::new()
        ),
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
            .initialize(
                business("Gamma", "EUR"),
                new_user("gamma", Role::Owner),
                Vec::new()
            )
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
            Vec::new(),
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

async fn list_all_sessions_spans_users<S: Store>(store: &S) {
    let at = now();
    let expires = at + Duration::hours(1);
    let owner = init_owner(store).await;
    let bookkeeper = add_user(store, "bookkeeper", Role::Bookkeeper).await;

    let owner_live = open_session(store, &owner, 1, expires).await;
    let owner_revoked = open_session(store, &owner, 2, expires).await;
    let bookkeeper_live = open_session(store, &bookkeeper, 3, expires).await;
    let bookkeeper_expired = open_session(store, &bookkeeper, 4, at - Duration::hours(1)).await;
    let bookkeeper_seen = open_session(store, &bookkeeper, 5, expires).await;
    store
        .revoke_session(owner.id, owner_revoked.id)
        .await
        .expect("revoke_session");
    let later = at + Duration::minutes(10);
    assert!(lookup(store, 5, later).await.is_some());

    let listed = store
        .list_all_sessions(at)
        .await
        .expect("list_all_sessions");
    let ids: Vec<Uuid> = listed.iter().map(|(session, _)| session.id).collect();
    assert_eq!(
        ids.len(),
        3,
        "only the live sessions are listed, not the revoked or expired ones"
    );
    assert_eq!(
        ids[0], bookkeeper_seen.id,
        "the most recently seen session comes first"
    );
    assert_eq!(
        ids[1..].iter().copied().collect::<HashSet<_>>(),
        HashSet::from([owner_live.id, bookkeeper_live.id])
    );
    assert!(!ids.contains(&owner_revoked.id));
    assert!(!ids.contains(&bookkeeper_expired.id));
    for (session, user) in &listed {
        assert_eq!(session.user_id, user.id, "each session comes with its user");
        let expected = if user.id == owner.id {
            &owner
        } else {
            &bookkeeper
        };
        assert_eq!(essentials(user), essentials(expected));
    }
    assert_eq!(listed[0].0.last_seen_at, later);
    assert!(
        store
            .list_all_sessions(at + Duration::hours(2))
            .await
            .expect("list_all_sessions")
            .is_empty(),
        "nothing is active after every expiry"
    );
}

async fn revoke_any_session_rules<S: Store>(store: &S) {
    let at = now();
    let expires = at + Duration::hours(1);
    let owner = init_owner(store).await;
    let bookkeeper = add_user(store, "bookkeeper", Role::Bookkeeper).await;
    open_session(store, &owner, 1, expires).await;
    let doomed = open_session(store, &bookkeeper, 2, expires).await;
    open_session(store, &bookkeeper, 3, expires).await;

    store
        .revoke_any_session(doomed.id)
        .await
        .expect("revoke another user's session");
    assert!(lookup(store, 2, at).await.is_none(), "revoked session");
    assert!(lookup(store, 3, at).await.is_some(), "siblings stay valid");
    assert!(
        lookup(store, 1, at).await.is_some(),
        "the owner stays valid"
    );
    assert!(
        !store
            .list_all_sessions(at)
            .await
            .expect("list_all_sessions")
            .iter()
            .any(|(session, _)| session.id == doomed.id)
    );

    store
        .revoke_any_session(doomed.id)
        .await
        .expect("revoking twice is harmless");
    assert_eq!(
        store.revoke_any_session(Uuid::from_u128(0xDEAD)).await,
        Err(StoreError::NotFound),
        "revoking an unknown session"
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

async fn password_hash_of<S: Store>(store: &S, username: &str) -> String {
    store
        .credentials_by_username(username)
        .await
        .expect("credentials_by_username")
        .unwrap_or_else(|| panic!("no credentials for {username:?}"))
        .1
}

async fn set_password_revokes_sessions<S: Store>(store: &S) {
    let at = now();
    let expires = at + Duration::hours(1);
    let owner = init_owner(store).await;
    let bookkeeper = add_user(store, "bookkeeper", Role::Bookkeeper).await;
    open_session(store, &bookkeeper, 1, expires).await;
    open_session(store, &bookkeeper, 2, expires).await;
    open_session(store, &owner, 3, expires).await;
    assert_eq!(
        password_hash_of(store, "bookkeeper").await,
        "hash-bookkeeper"
    );

    let updated = store
        .set_password(bookkeeper.id, "new-hash", false)
        .await
        .expect("set_password");
    assert_eq!(
        essentials(&updated),
        essentials(&bookkeeper),
        "only the hash changes"
    );
    assert_eq!(
        store.user_by_id(bookkeeper.id).await.map(|u| u.role),
        Ok(Role::Bookkeeper)
    );
    assert_eq!(password_hash_of(store, "bookkeeper").await, "new-hash");
    for n in [1, 2] {
        assert!(
            lookup(store, n, at).await.is_none(),
            "token {n} must be revoked by the password change"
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
    assert_eq!(
        password_hash_of(store, "owner").await,
        "hash-owner",
        "other users' hashes are untouched"
    );

    open_session(store, &bookkeeper, 4, expires).await;
    assert!(
        lookup(store, 4, at).await.is_some(),
        "a session created after the change is valid"
    );
    store
        .set_password(bookkeeper.id, "newer-hash", false)
        .await
        .expect("set_password again");
    assert_eq!(password_hash_of(store, "bookkeeper").await, "newer-hash");
    assert!(
        lookup(store, 4, at).await.is_none(),
        "every change revokes the sessions opened since the last one"
    );

    let own = store
        .set_password(owner.id, "owner-new-hash", false)
        .await
        .expect("an owner can change their own hash");
    assert_eq!(essentials(&own), essentials(&owner));
    assert!(
        lookup(store, 3, at).await.is_none(),
        "the owner's own sessions end too"
    );
}

async fn set_password_activation<S: Store>(store: &S) {
    let at = now();
    let expires = at + Duration::hours(1);
    let owner = init_owner(store).await;
    let bookkeeper = add_user(store, "bookkeeper", Role::Bookkeeper).await;
    store
        .update_user(bookkeeper.id, None, Some(false))
        .await
        .expect("deactivate");
    if store
        .create_session(bookkeeper.id, token(1), expires, None)
        .await
        .is_ok()
    {
        assert!(lookup(store, 1, at).await.is_none(), "inactive user");
    }

    let still_off = store
        .set_password(bookkeeper.id, "second-hash", false)
        .await
        .expect("set_password without activating");
    assert!(
        !still_off.active,
        "activate = false keeps the user inactive"
    );
    assert_eq!(still_off.role, Role::Bookkeeper);
    assert_eq!(password_hash_of(store, "bookkeeper").await, "second-hash");
    assert!(
        !store.user_by_id(bookkeeper.id).await.unwrap().active,
        "the stored flag stays false"
    );

    let on = store
        .set_password(bookkeeper.id, "third-hash", true)
        .await
        .expect("set_password with activate");
    assert!(on.active, "activate = true reactivates the user");
    assert_eq!(on.role, Role::Bookkeeper, "the role is untouched");
    assert_eq!(password_hash_of(store, "bookkeeper").await, "third-hash");
    assert!(store.user_by_id(bookkeeper.id).await.unwrap().active);
    assert!(
        lookup(store, 1, at).await.is_none(),
        "a session opened while the user was inactive must not come alive"
    );
    open_session(store, &bookkeeper, 2, expires).await;
    assert!(
        lookup(store, 2, at).await.is_some(),
        "the reactivated user can open sessions"
    );

    let owner_again = store
        .set_password(owner.id, "owner-new-hash", true)
        .await
        .expect("activate an active owner");
    assert!(owner_again.active);
    assert_eq!(owner_again.role, Role::Owner);
    assert_eq!(
        store.update_user(owner.id, None, Some(false)).await,
        Err(StoreError::LastOwner),
        "the owner guard still applies"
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
    for activate in [false, true] {
        assert_eq!(
            store.set_password(ghost, "new-hash", activate).await,
            Err(StoreError::NotFound),
            "set_password with activate = {activate}"
        );
    }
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

async fn tx_reads_journal_entries<S: Store>(store: &S) {
    let cash = AccountRef::Money(Uuid::from_u128(0xC0FFEE));
    let revenue = AccountRef::System(SystemAccount::Revenue);
    let category = Some(Uuid::from_u128(0xCA7));
    let committed = entry(
        date(2026, 12, 10),
        "committed",
        vec![
            line(&cash, 300, 0, None),
            line(&revenue, 0, 100, category),
            line(&revenue, 0, 200, None),
        ],
    );
    post(store, &committed).await;

    let mut tx = begin(store).await;
    assert_eq!(tx.journal_entry(committed.id).await, Ok(committed.clone()));
    assert_eq!(
        tx.journal_entry(Uuid::from_u128(0x6057)).await,
        Err(StoreError::NotFound)
    );
    let reversal = committed.reversal(date(2026, 12, 11));
    tx.post_journal_entry(&reversal).await.expect("reversal");
    assert_eq!(
        tx.journal_entry(reversal.id).await,
        Ok(reversal.clone()),
        "an entry posted earlier in the same transaction"
    );
    drop(tx);
    assert_eq!(
        store.journal_entry(reversal.id).await,
        Err(StoreError::NotFound)
    );
}

fn new_category(name: &str, level: CategoryLevel) -> NewCategory {
    NewCategory {
        name: name.to_owned(),
        level,
    }
}

fn new_product(sku: Option<&str>, name: &str, kind: ProductKind) -> NewProduct {
    NewProduct {
        sku: sku.map(str::to_owned),
        name: name.to_owned(),
        kind,
        serial_tracked: false,
        unit: "pza".to_owned(),
        revenue_category_id: None,
    }
}

async fn initialize_seeds_categories<S: Store>(store: &S) {
    let seeds = vec![
        new_category("Sales", CategoryLevel::Revenue),
        new_category("Rent", CategoryLevel::OperatingExpenses),
        new_category("Sales", CategoryLevel::OtherIncome),
    ];
    store
        .initialize(
            business("Contract Co", "MXN"),
            new_user("owner", Role::Owner),
            seeds.clone(),
        )
        .await
        .expect("initialize with categories");
    let stored = store.list_categories().await.expect("list_categories");
    let essentials: Vec<(&str, CategoryLevel, bool)> = stored
        .iter()
        .map(|category| (category.name.as_str(), category.level, category.active))
        .collect();
    assert_eq!(
        essentials,
        [
            ("Sales", CategoryLevel::Revenue, true),
            ("Rent", CategoryLevel::OperatingExpenses, true),
            ("Sales", CategoryLevel::OtherIncome, true),
        ],
        "the seeded categories, active, in the order given"
    );
}

async fn initialize_with_duplicate_seeds_writes_nothing<S: Store>(store: &S) {
    let duplicated = vec![
        new_category("Sales", CategoryLevel::Revenue),
        new_category("Sales", CategoryLevel::Revenue),
    ];
    assert_eq!(
        store
            .initialize(
                business("Contract Co", "MXN"),
                new_user("owner", Role::Owner),
                duplicated,
            )
            .await,
        Err(StoreError::Conflict("name_taken")),
        "a repeated (level, name) in the seeds"
    );
    assert_eq!(store.is_initialized().await, Ok(false), "still empty");
    assert_eq!(store.settings().await, Err(StoreError::NotFound));
    assert_eq!(store.list_categories().await, Ok(Vec::new()));
    init_owner(store).await;
}

async fn master_data_round_trip<S: Store>(store: &S) {
    init_owner(store).await;
    lists_start_empty(store).await;
    categories_round_trip(store).await;
    contacts_round_trip(store).await;
    money_accounts_round_trip(store).await;
    products_round_trip(store).await;
}

async fn lists_start_empty<S: Store>(store: &S) {
    assert_eq!(store.list_categories().await, Ok(Vec::new()));
    assert_eq!(store.list_contacts().await, Ok(Vec::new()));
    assert_eq!(store.list_money_accounts().await, Ok(Vec::new()));
    assert_eq!(store.list_products().await, Ok(Vec::new()));
}

async fn categories_round_trip<S: Store>(store: &S) {
    let ghost = Uuid::from_u128(0x6057);
    let sales = store
        .create_category(new_category("Sales", CategoryLevel::Revenue))
        .await
        .expect("create_category");
    assert_eq!(
        sales,
        Category {
            id: sales.id,
            name: "Sales".to_owned(),
            level: CategoryLevel::Revenue,
            active: true,
        }
    );
    let other_level = store
        .create_category(new_category("Sales", CategoryLevel::OtherIncome))
        .await
        .expect("the same name in another level");
    let rent = store
        .create_category(new_category("Rent", CategoryLevel::OperatingExpenses))
        .await
        .expect("create_category");
    assert_eq!(
        store
            .create_category(new_category("Sales", CategoryLevel::Revenue))
            .await,
        Err(StoreError::Conflict("name_taken")),
        "a duplicate (level, name)"
    );
    assert_eq!(
        store.list_categories().await,
        Ok(vec![sales.clone(), other_level.clone(), rent.clone()]),
        "list_categories, oldest first"
    );

    let renamed = store
        .update_category(rent.id, Some("Office rent".to_owned()), None)
        .await
        .expect("rename");
    assert_eq!(renamed.name, "Office rent");
    assert!(renamed.active);
    assert_eq!(renamed.level, CategoryLevel::OperatingExpenses);
    let deactivated = store
        .update_category(rent.id, None, Some(false))
        .await
        .expect("deactivate");
    assert_eq!(deactivated.name, "Office rent", "the name is kept");
    assert!(!deactivated.active);
    assert_eq!(
        store.update_category(rent.id, None, None).await,
        Ok(deactivated.clone()),
        "no change returns the row as is"
    );
    let reactivated = store
        .update_category(rent.id, None, Some(true))
        .await
        .expect("reactivate");
    assert!(reactivated.active);
    assert_eq!(
        store
            .update_category(other_level.id, Some("Sales".to_owned()), None)
            .await,
        Ok(other_level.clone()),
        "restating the current name is not a conflict"
    );
    assert_eq!(
        store
            .update_category(other_level.id, Some("Office rent".to_owned()), None)
            .await
            .map(|category| category.name),
        Ok("Office rent".to_owned()),
        "a name used in another level is free"
    );
    store
        .create_category(new_category("Wages", CategoryLevel::OperatingExpenses))
        .await
        .expect("create_category");
    assert_eq!(
        store
            .update_category(rent.id, Some("Wages".to_owned()), None)
            .await,
        Err(StoreError::Conflict("name_taken")),
        "renaming into a taken name"
    );
    assert_eq!(
        store
            .update_category(ghost, Some("x".to_owned()), None)
            .await,
        Err(StoreError::NotFound),
        "update_category of an unknown id"
    );
    assert_eq!(
        store.update_category(ghost, None, None).await,
        Err(StoreError::NotFound),
        "update_category without changes of an unknown id"
    );
}

async fn contacts_round_trip<S: Store>(store: &S) {
    let ghost = Uuid::from_u128(0x6057);
    let ana = store
        .create_contact(NewContact {
            name: "Ana".to_owned(),
            kind: ContactKind::Customer,
            tax_id: None,
        })
        .await
        .expect("create_contact");
    assert_eq!(
        ana,
        Contact {
            id: ana.id,
            name: "Ana".to_owned(),
            kind: ContactKind::Customer,
            tax_id: None,
            active: true,
        }
    );
    let twin = store
        .create_contact(NewContact {
            name: "Ana".to_owned(),
            kind: ContactKind::Both,
            tax_id: Some("XAXX010101000".to_owned()),
        })
        .await
        .expect("contact names are not unique");
    assert_eq!(twin.tax_id.as_deref(), Some("XAXX010101000"));
    assert_eq!(
        store.list_contacts().await,
        Ok(vec![ana.clone(), twin.clone()]),
        "list_contacts, oldest first"
    );

    let updated = store
        .update_contact(
            ana.id,
            Some("Ana Perez".to_owned()),
            Some(Some("PEPA800101AAA".to_owned())),
            None,
        )
        .await
        .expect("update_contact");
    assert_eq!(updated.name, "Ana Perez");
    assert_eq!(updated.tax_id.as_deref(), Some("PEPA800101AAA"));
    assert_eq!(updated.kind, ContactKind::Customer, "the kind is kept");
    let name_only = store
        .update_contact(ana.id, Some("Ana P.".to_owned()), None, None)
        .await
        .expect("rename");
    assert_eq!(
        name_only.tax_id.as_deref(),
        Some("PEPA800101AAA"),
        "an absent tax id is kept"
    );
    let cleared = store
        .update_contact(ana.id, None, Some(None), Some(false))
        .await
        .expect("clear the tax id and deactivate");
    assert_eq!(cleared.tax_id, None, "a null tax id is cleared");
    assert!(!cleared.active);
    assert_eq!(cleared.name, "Ana P.");
    assert_eq!(
        store.update_contact(ana.id, None, None, None).await,
        Ok(cleared.clone()),
        "no change returns the row as is"
    );
    assert_eq!(
        store.update_contact(ghost, None, None, Some(false)).await,
        Err(StoreError::NotFound),
        "update_contact of an unknown id"
    );
    assert_eq!(
        store.list_contacts().await,
        Ok(vec![cleared, twin]),
        "the update is stored"
    );
}

async fn money_accounts_round_trip<S: Store>(store: &S) {
    let ghost = Uuid::from_u128(0x6057);
    let new_account = |name: &str, kind, currency: &str| NewMoneyAccount {
        name: name.to_owned(),
        kind,
        currency: Currency::parse(currency).expect("built-in currency"),
    };
    let cash = store
        .create_money_account(new_account("Cash drawer", MoneyAccountKind::Cash, "MXN"))
        .await
        .expect("create_money_account");
    assert_eq!(
        cash,
        MoneyAccount {
            id: cash.id,
            name: "Cash drawer".to_owned(),
            kind: MoneyAccountKind::Cash,
            currency: Currency::parse("MXN").unwrap(),
            active: true,
        }
    );
    let dollars = store
        .create_money_account(new_account("Dollars", MoneyAccountKind::Bank, "USD"))
        .await
        .expect("create_money_account");
    assert_eq!(
        store
            .create_money_account(new_account("Cash drawer", MoneyAccountKind::Bank, "USD"))
            .await,
        Err(StoreError::Conflict("name_taken")),
        "a duplicate name, whatever the kind and currency"
    );
    assert_eq!(
        store.list_money_accounts().await,
        Ok(vec![cash.clone(), dollars.clone()]),
        "list_money_accounts, oldest first"
    );
    let renamed = store
        .update_money_account(cash.id, Some("Till".to_owned()), None)
        .await
        .expect("rename");
    assert_eq!(renamed.name, "Till");
    assert_eq!(renamed.currency, cash.currency, "the currency is kept");
    assert_eq!(renamed.kind, MoneyAccountKind::Cash, "the kind is kept");
    let deactivated = store
        .update_money_account(cash.id, None, Some(false))
        .await
        .expect("deactivate");
    assert!(!deactivated.active);
    assert_eq!(deactivated.name, "Till");
    assert_eq!(
        store.update_money_account(cash.id, None, None).await,
        Ok(deactivated),
        "no change returns the row as is"
    );
    assert_eq!(
        store
            .update_money_account(cash.id, Some("Dollars".to_owned()), None)
            .await,
        Err(StoreError::Conflict("name_taken")),
        "renaming into a taken name"
    );
    assert_eq!(
        store
            .update_money_account(ghost, Some("x".to_owned()), None)
            .await,
        Err(StoreError::NotFound),
        "update_money_account of an unknown id"
    );
}

async fn product_sku_and_name_are_case_insensitive<S: Store>(store: &S) {
    let create = |sku: Option<&str>, name: &str| {
        store.create_product(new_product(sku, name, ProductKind::Resale))
    };
    let cable = create(Some("ABC-1"), "Cable USB")
        .await
        .expect("the first product");
    assert_eq!(
        cable.sku.as_deref(),
        Some("ABC-1"),
        "the SKU keeps its case"
    );
    assert_eq!(cable.name, "Cable USB", "the name keeps its case");
    assert_eq!(
        create(Some("abc-1"), "Other").await,
        Err(StoreError::Conflict("sku_taken")),
        "the SKU in other case"
    );
    assert_eq!(
        create(Some("  Abc-1\t"), "Other").await,
        Err(StoreError::Conflict("sku_taken")),
        "the SKU with spaces around it"
    );
    assert_eq!(
        create(Some("ABC-2"), "cable usb ").await,
        Err(StoreError::Conflict("name_taken")),
        "the name in other case and with a trailing space"
    );
    assert_eq!(
        create(Some("ABC-2"), "  CABLE USB").await,
        Err(StoreError::Conflict("name_taken")),
        "the name with a leading space"
    );
    let tree = create(None, "Árbol").await.expect("a name with an accent");
    assert_eq!(
        create(None, "árbol").await,
        Err(StoreError::Conflict("name_taken")),
        "an accented capital folds to its lowercase"
    );
    create(Some("CAFE"), "Cafe")
        .await
        .expect("a name without the accent");
    create(Some("CAFÉ"), "Café")
        .await
        .expect("accents keep names and codes apart");
    let unnamed = create(None, "Plain")
        .await
        .expect("a product without a SKU");
    create(None, "Plain 2")
        .await
        .expect("products without a SKU never collide");
    assert_eq!(unnamed.sku, None);

    let other = create(Some("XYZ"), "Second")
        .await
        .expect("a second product");
    assert_eq!(
        store
            .update_product(other.id, Some("CABLE usb".to_owned()), None, None, None)
            .await,
        Err(StoreError::Conflict("name_taken")),
        "renaming onto a name in other case"
    );
    assert_eq!(
        store
            .update_product(other.id, None, Some(Some("abc-1".to_owned())), None, None)
            .await,
        Err(StoreError::Conflict("sku_taken")),
        "a new SKU in other case"
    );
    assert_eq!(
        store
            .update_product(other.id, None, None, None, Some(false))
            .await
            .map(|product| (product.name, product.sku)),
        Ok(("Second".to_owned(), Some("XYZ".to_owned()))),
        "a refused update changes nothing"
    );
    let recased = store
        .update_product(
            cable.id,
            Some("cable usb".to_owned()),
            Some(Some("abc-1".to_owned())),
            None,
            None,
        )
        .await
        .expect("a product may change the case of its own name and SKU");
    assert_eq!(recased.name, "cable usb");
    assert_eq!(recased.sku.as_deref(), Some("abc-1"));

    store
        .update_product(
            cable.id,
            Some("Wire".to_owned()),
            Some(None),
            None,
            Some(false),
        )
        .await
        .expect("rename and clear the SKU");
    create(Some("Abc-1"), "CABLE USB")
        .await
        .expect("the old name and SKU are free once the product changes them");
    assert_eq!(
        create(Some("x"), "WIRE").await,
        Err(StoreError::Conflict("name_taken")),
        "an inactive product still holds its name"
    );
    assert_eq!(
        store
            .update_product(tree.id, Some("ÁRBOL".to_owned()), None, None, None)
            .await
            .map(|product| product.name),
        Ok("ÁRBOL".to_owned()),
        "a product may recase its own accented name"
    );
}

async fn products_round_trip<S: Store>(store: &S) {
    let ghost = Uuid::from_u128(0x6057);
    let revenue = store
        .create_category(new_category("Product sales", CategoryLevel::Revenue))
        .await
        .expect("create_category");
    let laptop = store
        .create_product(NewProduct {
            sku: Some("LAP-1".to_owned()),
            name: "Laptop".to_owned(),
            kind: ProductKind::Resale,
            serial_tracked: true,
            unit: "pza".to_owned(),
            revenue_category_id: Some(revenue.id),
        })
        .await
        .expect("create_product");
    assert_eq!(
        laptop,
        Product {
            id: laptop.id,
            sku: Some("LAP-1".to_owned()),
            name: "Laptop".to_owned(),
            kind: ProductKind::Resale,
            serial_tracked: true,
            unit: "pza".to_owned(),
            revenue_category_id: Some(revenue.id),
            active: true,
        }
    );
    let cable = store
        .create_product(new_product(None, "Cable", ProductKind::RawMaterial))
        .await
        .expect("a product without a SKU");
    let wire = store
        .create_product(new_product(None, "Wire", ProductKind::FinishedGood))
        .await
        .expect("several products may have no SKU");
    assert_eq!(cable.sku, None);
    assert_eq!(
        store
            .create_product(new_product(Some("LAP-1"), "Other", ProductKind::Resale))
            .await,
        Err(StoreError::Conflict("sku_taken")),
        "a duplicate SKU"
    );
    let service = store
        .create_product(new_product(Some("SVC"), "Repair", ProductKind::Service))
        .await
        .expect("a service");
    assert!(!service.serial_tracked);
    assert!(
        matches!(
            store
                .create_product(NewProduct {
                    serial_tracked: true,
                    ..new_product(Some("SVC-2"), "Setup", ProductKind::Service)
                })
                .await,
            Err(StoreError::Invalid(_))
        ),
        "a serial-tracked service"
    );
    assert!(
        matches!(
            store
                .create_product(NewProduct {
                    revenue_category_id: Some(ghost),
                    ..new_product(Some("X"), "Ghost category", ProductKind::Resale)
                })
                .await,
            Err(StoreError::Invalid(_))
        ),
        "an unknown revenue category"
    );
    assert_eq!(
        store.list_products().await,
        Ok(vec![
            laptop.clone(),
            cable.clone(),
            wire.clone(),
            service.clone()
        ]),
        "list_products, oldest first; refused products are not stored"
    );

    let renamed = store
        .update_product(
            laptop.id,
            Some("Laptop 14".to_owned()),
            Some(Some("LAP-14".to_owned())),
            None,
            None,
        )
        .await
        .expect("update_product");
    assert_eq!(renamed.name, "Laptop 14");
    assert_eq!(renamed.sku.as_deref(), Some("LAP-14"));
    assert_eq!(
        renamed.revenue_category_id,
        Some(revenue.id),
        "an absent revenue category is kept"
    );
    assert!(renamed.serial_tracked, "serial tracking is kept");
    assert_eq!(renamed.unit, "pza", "the unit is kept");
    assert_eq!(renamed.kind, ProductKind::Resale, "the kind is kept");
    let cleared = store
        .update_product(laptop.id, None, Some(None), Some(None), Some(false))
        .await
        .expect("clear the SKU and the revenue category, and deactivate");
    assert_eq!(cleared.sku, None);
    assert_eq!(cleared.revenue_category_id, None);
    assert!(!cleared.active);
    assert_eq!(cleared.name, "Laptop 14");
    let recategorized = store
        .update_product(laptop.id, None, None, Some(Some(revenue.id)), Some(true))
        .await
        .expect("set the revenue category and reactivate");
    assert_eq!(recategorized.revenue_category_id, Some(revenue.id));
    assert!(recategorized.active);
    assert_eq!(
        store
            .update_product(laptop.id, None, None, None, None)
            .await,
        Ok(recategorized),
        "no change returns the row as is"
    );
    assert_eq!(
        store
            .update_product(cable.id, None, Some(Some("SVC".to_owned())), None, None)
            .await,
        Err(StoreError::Conflict("sku_taken")),
        "a new SKU that is taken"
    );
    assert_eq!(
        store
            .update_product(cable.id, None, Some(Some("LAP-1".to_owned())), None, None)
            .await
            .map(|product| product.sku),
        Ok(Some("LAP-1".to_owned())),
        "a SKU released by another product is free again"
    );
    assert!(
        matches!(
            store
                .update_product(cable.id, None, None, Some(Some(ghost)), None)
                .await,
            Err(StoreError::Invalid(_))
        ),
        "an unknown revenue category"
    );
    assert_eq!(
        store
            .update_product(ghost, Some("x".to_owned()), None, None, None)
            .await,
        Err(StoreError::NotFound),
        "update_product of an unknown id"
    );
}

async fn tx_master_data_reads<S: Store>(store: &S) {
    init_owner(store).await;
    let category = store
        .create_category(new_category("Sales", CategoryLevel::Revenue))
        .await
        .expect("create_category");
    let contact = store
        .create_contact(NewContact {
            name: "Ana".to_owned(),
            kind: ContactKind::Supplier,
            tax_id: Some("XAXX010101000".to_owned()),
        })
        .await
        .expect("create_contact");
    let account = store
        .create_money_account(NewMoneyAccount {
            name: "Cash".to_owned(),
            kind: MoneyAccountKind::Cash,
            currency: Currency::parse("USD").expect("built-in currency"),
        })
        .await
        .expect("create_money_account");
    let mut products = Vec::new();
    for name in ["A", "B", "C"] {
        products.push(
            store
                .create_product(new_product(Some(name), name, ProductKind::Resale))
                .await
                .expect("create_product"),
        );
    }
    let mut by_id = products.clone();
    by_id.sort_by_key(|product| product.id);
    let ghost = Uuid::from_u128(0x6057);

    let mut tx = begin(store).await;
    assert_eq!(tx.category(category.id).await, Ok(category.clone()));
    assert_eq!(tx.contact(contact.id).await, Ok(contact.clone()));
    assert_eq!(tx.money_account(account.id).await, Ok(account.clone()));
    assert_eq!(tx.category(ghost).await, Err(StoreError::NotFound));
    assert_eq!(tx.contact(ghost).await, Err(StoreError::NotFound));
    assert_eq!(tx.money_account(ghost).await, Err(StoreError::NotFound));
    assert_eq!(
        tx.category(contact.id).await,
        Err(StoreError::NotFound),
        "an id of another kind of row"
    );

    let wanted = [by_id[2].id, by_id[0].id, by_id[2].id, by_id[1].id];
    assert_eq!(
        tx.lock_products(&wanted).await,
        Ok(by_id.clone()),
        "lock_products returns each product once, in ascending id order"
    );
    assert_eq!(
        tx.lock_products(&[by_id[1].id]).await,
        Ok(vec![by_id[1].clone()]),
        "a subset"
    );
    assert_eq!(
        tx.lock_products(&[]).await,
        Ok(Vec::new()),
        "no ids, no products"
    );
    assert_eq!(
        tx.lock_products(&[by_id[0].id, ghost]).await,
        Err(StoreError::NotFound),
        "one unknown id fails the whole call"
    );
    tx.commit().await.expect("commit a read-only transaction");

    let deactivated = store
        .update_product(products[0].id, None, None, None, Some(false))
        .await
        .expect("deactivate");
    let mut tx = begin(store).await;
    let locked = tx
        .lock_products(&[deactivated.id])
        .await
        .expect("lock_products reads inactive products too");
    assert_eq!(locked, vec![deactivated]);
}

async fn tx_product_locks_serialize<S: Store>(store: &S) {
    init_owner(store).await;
    let product = store
        .create_product(new_product(Some("LOCK"), "original", ProductKind::Resale))
        .await
        .expect("create_product");
    let (locked_tx, locked_rx) = futures::channel::oneshot::channel::<()>();

    // The holder locks the product, signals, and holds the lock while it reads the product
    // again. The renamer starts only after the signal, so it must wait for the holder to commit:
    // without the row lock it would rename the product in the middle of the holder's transaction.
    let holder = async {
        let mut tx = begin(store).await;
        let first = tx
            .lock_products(&[product.id])
            .await
            .expect("lock_products");
        assert_eq!(first[0].name, "original");
        locked_tx.send(()).expect("the renamer is waiting");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let second = tx
            .lock_products(&[product.id])
            .await
            .expect("lock_products again");
        assert_eq!(
            second[0].name, "original",
            "a locked product cannot change under the transaction that locked it"
        );
        tx.commit().await.expect("commit");
    };
    let renamer = async {
        locked_rx
            .await
            .expect("the holder signals once it holds the lock");
        store
            .update_product(product.id, Some("renamed".to_owned()), None, None, None)
            .await
            .expect("update_product")
    };
    let ((), renamed) = tokio::join!(holder, renamer);
    assert_eq!(renamed.name, "renamed");

    let mut tx = begin(store).await;
    let after = tx
        .lock_products(&[product.id])
        .await
        .expect("lock_products");
    assert_eq!(after[0].name, "renamed", "the rename is kept");
}

async fn settings_can_be_updated<S: Store>(store: &S) {
    assert_eq!(
        store
            .update_settings(Some("x".to_owned()), None, None, None, None, None)
            .await,
        Err(StoreError::NotFound),
        "update_settings before initialize"
    );
    init_owner(store).await;
    let original = business("Contract Co", "MXN");
    assert_eq!(
        store
            .update_settings(None, None, None, None, None, None)
            .await,
        Ok(original.clone()),
        "no change"
    );
    let renamed = store
        .update_settings(Some("New Name".to_owned()), None, None, None, None, None)
        .await
        .expect("rename");
    assert_eq!(renamed.business_name, "New Name");
    assert_eq!(
        renamed.serial_threshold, original.serial_threshold,
        "an absent threshold is kept"
    );
    let off = store
        .update_settings(None, Some(None), None, None, None, None)
        .await
        .expect("turn the threshold off");
    assert_eq!(off.serial_threshold, None);
    assert_eq!(off.business_name, "New Name", "the name is kept");
    let on = store
        .update_settings(None, Some(Some(250)), None, None, None, None)
        .await
        .expect("set the threshold");
    assert_eq!(on.serial_threshold, Some(250));
    let both = store
        .update_settings(
            Some("Third".to_owned()),
            Some(Some(7)),
            None,
            None,
            None,
            None,
        )
        .await
        .expect("both");
    assert_eq!(both.business_name, "Third");
    assert_eq!(both.serial_threshold, Some(7));
    assert_eq!(
        both.closed_through, None,
        "the closed period is not touched"
    );
    assert_eq!(
        store.settings().await,
        Ok(both),
        "what is returned is stored"
    );
}

async fn settings_report_fields_round_trip<S: Store>(store: &S) {
    init_owner(store).await;
    let none = IsrConfig {
        regime: TaxRegime::None,
        rate_bp: None,
        basis: None,
    };
    let defaults = store.settings().await.expect("settings");
    assert_eq!(defaults.fiscal_year_start_month, 1, "default fiscal year");
    assert_eq!(defaults.isr, none, "default tax regime");
    assert_eq!(defaults.report_language, "es", "default language");

    let april = store
        .update_settings(None, None, Some(4), None, None, None)
        .await
        .expect("fiscal year");
    assert_eq!(april.fiscal_year_start_month, 4);
    assert_eq!(april.isr, none, "the regime is kept");
    assert_eq!(april.report_language, "es", "the language is kept");
    assert_eq!(april.business_name, defaults.business_name);
    assert_eq!(april.serial_threshold, defaults.serial_threshold);

    let regimes = [
        IsrConfig {
            regime: TaxRegime::ResicoPf,
            rate_bp: None,
            basis: None,
        },
        IsrConfig {
            regime: TaxRegime::ActividadEmpresarial,
            rate_bp: Some(3500),
            basis: Some(IsrBasis::OperatingProfit),
        },
        IsrConfig {
            regime: TaxRegime::PersonaMoralGeneral,
            rate_bp: Some(3000),
            basis: Some(IsrBasis::OperatingProfit),
        },
        IsrConfig {
            regime: TaxRegime::Custom,
            rate_bp: Some(1250),
            basis: Some(IsrBasis::Income),
        },
        IsrConfig {
            regime: TaxRegime::Custom,
            rate_bp: Some(10_000),
            basis: Some(IsrBasis::OperatingProfit),
        },
        none,
    ];
    for isr in regimes {
        let updated = store
            .update_settings(None, None, None, Some(isr), None, None)
            .await
            .unwrap_or_else(|error| panic!("update_settings({isr:?}) failed: {error}"));
        assert_eq!(updated.isr, isr, "returned regime");
        assert_eq!(
            updated.fiscal_year_start_month, 4,
            "the fiscal year is kept"
        );
        assert_eq!(
            store.settings().await,
            Ok(updated),
            "stored regime: {isr:?}"
        );
    }

    let english = store
        .update_settings(None, None, None, None, Some("en".to_owned()), None)
        .await
        .expect("language");
    assert_eq!(english.report_language, "en");
    assert_eq!(english.fiscal_year_start_month, 4);
    assert_eq!(english.isr, none);

    let every_field = IsrConfig {
        regime: TaxRegime::Custom,
        rate_bp: Some(2000),
        basis: Some(IsrBasis::Income),
    };
    let all = store
        .update_settings(
            Some("Everything".to_owned()),
            Some(Some(9)),
            Some(12),
            Some(every_field),
            Some("es".to_owned()),
            None,
        )
        .await
        .expect("every field at once");
    assert_eq!(all.business_name, "Everything");
    assert_eq!(all.serial_threshold, Some(9));
    assert_eq!(all.fiscal_year_start_month, 12);
    assert_eq!(all.isr, every_field);
    assert_eq!(all.report_language, "es");
    assert_eq!(store.settings().await, Ok(all.clone()));

    let renamed = store
        .update_settings(Some("Renamed".to_owned()), None, None, None, None, None)
        .await
        .expect("rename");
    assert_eq!(
        renamed.fiscal_year_start_month, 12,
        "a rename keeps the year"
    );
    assert_eq!(renamed.isr, every_field, "a rename keeps the regime");
    assert_eq!(renamed.report_language, "es", "a rename keeps the language");

    let out_of_range = [
        (Some(0), None, None),
        (Some(13), None, None),
        (
            None,
            Some(IsrConfig {
                regime: TaxRegime::Custom,
                rate_bp: Some(0),
                basis: Some(IsrBasis::Income),
            }),
            None,
        ),
        (
            None,
            Some(IsrConfig {
                regime: TaxRegime::Custom,
                rate_bp: Some(10_001),
                basis: Some(IsrBasis::Income),
            }),
            None,
        ),
        (None, None, Some("fr".to_owned())),
    ];
    for (month, isr, language) in out_of_range {
        let result = store
            .update_settings(None, None, month, isr, language.clone(), None)
            .await;
        assert!(
            matches!(result, Err(StoreError::Backend(_))),
            "the engine refuses {month:?} {isr:?} {language:?}: {result:?}"
        );
    }
    assert_eq!(
        store.settings().await,
        Ok(renamed),
        "a refused update changes nothing"
    );
}

async fn settings_vat_rates_round_trip<S: Store>(store: &S) {
    assert_eq!(
        business("Acme", "MXN").vat_rates_bp,
        vec![1600, 800, 0],
        "new installs offer 16 %, 8 % and 0 %"
    );
    let settings = BusinessSettings {
        vat_rates_bp: vec![800],
        ..business("Contract Co", "MXN")
    };
    store
        .initialize(settings.clone(), new_user("owner", Role::Owner), Vec::new())
        .await
        .expect("initialize");
    assert_eq!(
        store.settings().await,
        Ok(settings.clone()),
        "initialize writes the rates"
    );

    let reordered = store
        .update_settings(None, None, None, None, None, Some(vec![800, 1600]))
        .await
        .expect("vat rates");
    assert_eq!(reordered.vat_rates_bp, vec![800, 1600], "the order is kept");
    assert_eq!(
        reordered,
        BusinessSettings {
            vat_rates_bp: vec![800, 1600],
            ..settings.clone()
        },
        "only the rates change"
    );
    assert_eq!(store.settings().await, Ok(reordered.clone()));

    let renamed = store
        .update_settings(Some("Renamed".to_owned()), None, None, None, None, None)
        .await
        .expect("rename");
    assert_eq!(
        renamed.vat_rates_bp,
        vec![800, 1600],
        "a rename keeps the rates"
    );

    for rates in [
        vec![0],
        vec![10_000, 0],
        vec![1600, 1500, 1100, 1000, 800, 400, 100, 0],
    ] {
        let updated = store
            .update_settings(None, None, None, None, None, Some(rates.clone()))
            .await
            .unwrap_or_else(|error| panic!("update_settings({rates:?}) failed: {error}"));
        assert_eq!(updated.vat_rates_bp, rates, "returned rates");
        assert_eq!(
            store.settings().await,
            Ok(updated),
            "stored rates: {rates:?}"
        );
    }

    let before = store.settings().await.expect("settings");
    let result = store
        .update_settings(None, None, None, None, None, Some(Vec::new()))
        .await;
    assert!(
        matches!(result, Err(StoreError::Invalid(_))),
        "an empty list is refused: {result:?}"
    );
    assert_eq!(
        store.settings().await,
        Ok(before),
        "a refused update changes nothing"
    );
}

async fn profile_and_logo_round_trip<S: Store>(store: &S) {
    let at = DateTime::from_timestamp(1_800_000_000, 0).expect("timestamp");
    let logo = |media_type: &str, bytes: Vec<u8>, seed: u8| Logo {
        media_type: media_type.to_owned(),
        bytes,
        sha256: [seed; 32],
        updated_at: at,
    };
    let defaults = BusinessProfile {
        legal_name: None,
        tax_id: None,
        address: None,
        phone: None,
        email: None,
        website: None,
        brand_primary: "#1F2937".to_owned(),
        brand_secondary: "#4B5563".to_owned(),
        brand_accent: "#1565C0".to_owned(),
    };
    assert_eq!(
        store.business_profile().await,
        Err(StoreError::NotFound),
        "business_profile before initialize"
    );
    assert_eq!(
        store.update_business_profile(defaults.clone()).await,
        Err(StoreError::NotFound),
        "update_business_profile before initialize"
    );
    assert_eq!(store.logo().await, Ok(None), "logo before initialize");
    assert_eq!(
        store
            .set_logo(Some(logo("image/png", vec![1, 2, 3], 1)))
            .await,
        Err(StoreError::NotFound),
        "set_logo before initialize"
    );
    assert_eq!(store.logo().await, Ok(None), "a refused logo is not stored");

    init_owner(store).await;
    assert_eq!(
        store.business_profile().await,
        Ok(defaults.clone()),
        "the profile exists after initialize, with the default colours"
    );
    assert_eq!(store.logo().await, Ok(None), "no logo after initialize");

    let full = BusinessProfile {
        legal_name: Some("Contract Co S.A. de C.V.".to_owned()),
        tax_id: Some("CCO010101AB1".to_owned()),
        address: Some("Av. Siempre Viva 742, Ciudad de México".to_owned()),
        phone: Some("+52 55 1234 5678".to_owned()),
        email: Some("hola@contract.example".to_owned()),
        website: Some("https://contract.example".to_owned()),
        brand_primary: "#112233".to_owned(),
        brand_secondary: "#445566".to_owned(),
        brand_accent: "#ABCDEF".to_owned(),
    };
    assert_eq!(
        store.update_business_profile(full.clone()).await,
        Ok(full.clone()),
        "returned profile"
    );
    assert_eq!(
        store.business_profile().await,
        Ok(full.clone()),
        "stored profile"
    );
    let cleared = BusinessProfile {
        legal_name: None,
        email: None,
        ..full.clone()
    };
    assert_eq!(
        store.update_business_profile(cleared.clone()).await,
        Ok(cleared.clone()),
        "fields can be cleared"
    );
    assert_eq!(store.business_profile().await, Ok(cleared.clone()));

    let png = logo("image/png", vec![0x89, b'P', b'N', b'G', 0, 255, 7], 7);
    assert_eq!(store.set_logo(Some(png.clone())).await, Ok(()), "set");
    assert_eq!(store.logo().await, Ok(Some(png)), "stored logo");
    let large: Vec<u8> = (0..1_048_576_u32).map(|i| (i % 251) as u8).collect();
    let svg = logo("image/svg+xml", large, 9);
    assert_eq!(store.set_logo(Some(svg.clone())).await, Ok(()), "replace");
    assert_eq!(store.logo().await, Ok(Some(svg)), "the newest logo wins");
    assert_eq!(store.set_logo(None).await, Ok(()), "remove");
    assert_eq!(store.logo().await, Ok(None), "removed");
    assert_eq!(store.set_logo(None).await, Ok(()), "removing twice is fine");
    assert_eq!(
        store.business_profile().await,
        Ok(cleared),
        "the logo does not touch the profile"
    );
}

fn currency(code: &str) -> Currency {
    Currency::parse(code).expect("built-in currency")
}

fn tax_rate(basis_points: u32) -> TaxTreatment {
    TaxTreatment::Rate { basis_points }
}

fn op_id(n: u128) -> Uuid {
    Uuid::from_u128(0x0A00_0000_0000_0000_0000_0000_0000_0000 + n)
}

/// A balanced entry and an operation over it, not yet written. Operations in these checks are
/// in MXN with no contact, which tests change as needed.
fn drafted(owner: &User, n: u128, kind: OperationKind, on: NaiveDate) -> (JournalEntry, Operation) {
    let cash = AccountRef::Money(Uuid::from_u128(0xC0FFEE));
    let revenue = AccountRef::System(SystemAccount::Revenue);
    let posted = entry(
        on,
        &format!("{} {n}", kind.key()),
        vec![line(&cash, 100, 0, None), line(&revenue, 0, 100, None)],
    );
    let operation = Operation {
        id: op_id(n),
        kind,
        date: on,
        contact_id: None,
        currency: currency("MXN"),
        rate: None,
        memo: format!("{} {n}", kind.key()),
        status: OperationStatus::Active,
        related_id: None,
        cancels_id: None,
        journal_entry_id: posted.id,
        created_by: owner.id,
        created_at: now(),
    };
    (posted, operation)
}

/// A line with no product, category or tax that tests fill in.
fn plain_line(operation_id: Uuid, line_no: i32, subtotal: i64) -> OperationLine {
    OperationLine {
        operation_id,
        line_no,
        product_id: None,
        category_id: None,
        fixed_asset_id: None,
        description: format!("line {line_no}"),
        quantity: None,
        unit_price: None,
        subtotal,
        treatment: TaxTreatment::Exempt,
        tax: 0,
        total: subtotal,
        subtotal_base: subtotal,
        tax_base: 0,
        cost_base: 0,
        source: None,
        adjustment_kind: None,
        production_role: None,
    }
}

async fn write_operation<S: Store>(
    store: &S,
    drafted: &(JournalEntry, Operation),
    lines: &[OperationLine],
) {
    let mut tx = begin(store).await;
    tx.post_journal_entry(&drafted.0)
        .await
        .expect("post_journal_entry");
    tx.insert_operation(&drafted.1)
        .await
        .expect("insert_operation");
    tx.insert_lines(lines).await.expect("insert_lines");
    tx.commit().await.expect("commit");
}

fn open_item(id: u128, operation_id: Uuid, kind: OpenItemKind, original: i64) -> OpenItem {
    OpenItem {
        id: Uuid::from_u128(id),
        operation_id,
        kind,
        contact_id: None,
        currency: currency("MXN"),
        due_date: None,
        original,
        outstanding: original,
        outstanding_base: original,
        vat_pending_base: 0,
        active: true,
    }
}

fn settlement(id: u128, operation_id: Uuid, open_item_id: Uuid, amount: i64) -> SettlementRow {
    SettlementRow {
        id: Uuid::from_u128(id),
        operation_id,
        open_item_id,
        amount,
        carrying_base: amount,
        paid_base: amount,
        vat_base: 0,
    }
}

fn movement(
    id: u128,
    operation_id: Uuid,
    account_id: Uuid,
    amount: i64,
    base: i64,
) -> MoneyMovement {
    MoneyMovement {
        id: Uuid::from_u128(id),
        operation_id,
        account_id,
        amount,
        amount_base: base,
    }
}

async fn money_account<S: Store>(store: &S, name: &str, code: &str) -> MoneyAccount {
    store
        .create_money_account(NewMoneyAccount {
            name: name.to_owned(),
            kind: MoneyAccountKind::Bank,
            currency: currency(code),
        })
        .await
        .expect("create_money_account")
}

async fn contact_named<S: Store>(store: &S, name: &str, kind: ContactKind) -> Contact {
    store
        .create_contact(NewContact {
            name: name.to_owned(),
            kind,
            tax_id: None,
        })
        .await
        .expect("create_contact")
}

async fn operations_round_trip<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let customer = contact_named(store, "Ana", ContactKind::Customer).await;
    let revenue = store
        .create_category(new_category("Sales", CategoryLevel::Revenue))
        .await
        .expect("create_category");
    let freight = store
        .create_category(new_category("Freight", CategoryLevel::OperatingExpenses))
        .await
        .expect("create_category");
    let product = store
        .create_product(new_product(Some("BOLT"), "Bolt", ProductKind::Resale))
        .await
        .expect("create_product");

    let (sale_entry, mut sale) = drafted(&owner, 1, OperationKind::Sale, date(2026, 12, 10));
    sale.contact_id = Some(customer.id);
    sale.currency = currency("USD");
    sale.rate = Some(ExchangeRate::from_micro(17_854_200).expect("a positive rate"));
    let sale_lines = vec![
        OperationLine {
            product_id: Some(product.id),
            category_id: Some(revenue.id),
            description: "Bolts".to_owned(),
            quantity: Some(Quantity::from_milli(1_500)),
            unit_price: Some(10_000),
            treatment: tax_rate(1_600),
            tax: 2_400,
            total: 17_400,
            subtotal_base: 267_813,
            tax_base: 42_850,
            cost_base: 5_000,
            ..plain_line(sale.id, 0, 15_000)
        },
        OperationLine {
            category_id: Some(freight.id),
            fixed_asset_id: Some(Uuid::from_u128(0xA55E7)),
            description: "Delivery".to_owned(),
            subtotal_base: 17_854,
            ..plain_line(sale.id, 1, 1_000)
        },
    ];
    write_operation(store, &(sale_entry.clone(), sale.clone()), &sale_lines).await;

    let (return_entry, mut returned) =
        drafted(&owner, 2, OperationKind::CustomerReturn, date(2026, 12, 12));
    returned.contact_id = Some(customer.id);
    returned.related_id = Some(sale.id);
    let return_lines = vec![OperationLine {
        product_id: Some(product.id),
        quantity: Some(Quantity::from_milli(500)),
        treatment: tax_rate(0),
        source: Some((sale.id, 0)),
        ..plain_line(returned.id, 0, 5_000)
    }];
    write_operation(
        store,
        &(return_entry.clone(), returned.clone()),
        &return_lines,
    )
    .await;

    let detail = store
        .operation_detail(sale.id)
        .await
        .expect("operation_detail");
    assert_eq!(
        detail,
        OperationDetail {
            operation: sale.clone(),
            lines: sale_lines.clone(),
            settlements: Vec::new(),
            movements: Vec::new(),
            entry: sale_entry.clone(),
        }
    );
    assert_eq!(
        detail.lines[0].treatment,
        tax_rate(1_600),
        "a rate keeps its basis points"
    );
    assert_eq!(detail.lines[1].treatment, TaxTreatment::Exempt);
    let detail = store
        .operation_detail(returned.id)
        .await
        .expect("operation_detail");
    assert_eq!(detail.operation, returned);
    assert_eq!(detail.lines, return_lines);
    assert_eq!(
        detail.lines[0].treatment,
        tax_rate(0),
        "a zero rate is not exempt"
    );
    assert_eq!(detail.entry, return_entry);

    let ghost = op_id(99);
    assert_eq!(
        store.operation_detail(ghost).await,
        Err(StoreError::NotFound)
    );
    let mut tx = begin(store).await;
    assert_eq!(tx.lock_operation(sale.id).await, Ok(sale.clone()));
    assert_eq!(tx.operation_lines(sale.id).await, Ok(sale_lines.clone()));
    assert_eq!(tx.operation_lines(ghost).await, Ok(Vec::new()));
    assert_eq!(tx.lock_operation(ghost).await, Err(StoreError::NotFound));
    assert_eq!(
        tx.set_operation_status(ghost, OperationStatus::Cancelled)
            .await,
        Err(StoreError::NotFound)
    );
    tx.set_operation_status(sale.id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    assert_eq!(
        tx.lock_operation(sale.id).await.map(|op| op.status),
        Ok(OperationStatus::Cancelled),
        "the change is visible inside the transaction"
    );
    tx.commit().await.expect("commit");
    let cancelled = Operation {
        status: OperationStatus::Cancelled,
        ..sale
    };
    assert_eq!(
        store
            .operation_detail(cancelled.id)
            .await
            .map(|detail| detail.operation),
        Ok(cancelled.clone()),
        "only the status changed"
    );

    let (reversal_entry, mut reversal) =
        drafted(&owner, 3, OperationKind::Cancellation, date(2026, 12, 10));
    reversal.contact_id = Some(customer.id);
    reversal.cancels_id = Some(cancelled.id);
    write_operation(store, &(reversal_entry.clone(), reversal.clone()), &[]).await;
    let detail = store
        .operation_detail(reversal.id)
        .await
        .expect("operation_detail");
    assert_eq!(detail.operation, reversal);
    assert_eq!(
        detail.operation.cancels_id,
        Some(cancelled.id),
        "a cancellation keeps the operation it cancels"
    );
    assert_eq!(detail.operation.related_id, None);
    assert_eq!(detail.lines, Vec::new());
    assert_eq!(detail.entry, reversal_entry);
    let mut tx = begin(store).await;
    assert_eq!(
        tx.lock_operation(reversal.id).await.map(|op| op.cancels_id),
        Ok(Some(cancelled.id))
    );
}

/// Each open item comes with the date of its own operation, neither the latest one nor its due
/// date, in the usual order: by due date, those without one last, then id.
async fn open_items_carry_their_document_date<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let mut expected = Vec::new();
    for (n, on, due, kind) in [
        (1, date(2026, 12, 20), None, OpenItemKind::Payable),
        (
            2,
            date(2026, 12, 10),
            Some(date(2027, 1, 31)),
            OpenItemKind::Payable,
        ),
        (
            3,
            date(2027, 1, 5),
            Some(date(2027, 1, 15)),
            OpenItemKind::Payable,
        ),
        (4, date(2026, 11, 2), None, OpenItemKind::Receivable),
    ] {
        let operation_kind = match kind {
            OpenItemKind::Payable => OperationKind::Purchase,
            OpenItemKind::Receivable => OperationKind::Sale,
        };
        let (posted, operation) = drafted(&owner, n, operation_kind, on);
        let item = OpenItem {
            due_date: due,
            ..open_item(n, operation.id, kind, 1_000)
        };
        let mut tx = begin(store).await;
        tx.post_journal_entry(&posted)
            .await
            .expect("post_journal_entry");
        tx.insert_operation(&operation)
            .await
            .expect("insert_operation");
        tx.insert_open_item(&item).await.expect("insert_open_item");
        tx.commit().await.expect("commit");
        expected.push((item, on));
    }
    let receivable = expected.pop().expect("four items");
    expected.reverse();
    for only_open in [true, false] {
        assert_eq!(
            store
                .list_open_items(OpenItemKind::Payable, only_open)
                .await,
            Ok(expected.clone())
        );
        assert_eq!(
            store
                .list_open_items(OpenItemKind::Receivable, only_open)
                .await,
            Ok(vec![receivable.clone()])
        );
    }
}

async fn open_item_settlement_round_trip<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let supplier = contact_named(store, "Supplies SA", ContactKind::Supplier).await;
    let account = money_account(store, "Dollars", "USD").await;

    let (purchase_entry, mut purchase) =
        drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 10));
    purchase.contact_id = Some(supplier.id);
    purchase.currency = currency("USD");
    purchase.rate = Some(ExchangeRate::from_micro(17_500_000).expect("a positive rate"));
    let main = OpenItem {
        contact_id: Some(supplier.id),
        currency: currency("USD"),
        due_date: Some(date(2027, 1, 15)),
        outstanding_base: 2_030_000,
        vat_pending_base: 280_000,
        ..open_item(0x10, purchase.id, OpenItemKind::Payable, 116_000)
    };
    let extra = OpenItem {
        contact_id: Some(supplier.id),
        currency: currency("USD"),
        outstanding_base: 875_000,
        ..open_item(0x20, purchase.id, OpenItemKind::Payable, 50_000)
    };
    let mut tx = begin(store).await;
    tx.post_journal_entry(&purchase_entry)
        .await
        .expect("post_journal_entry");
    tx.insert_operation(&purchase)
        .await
        .expect("insert_operation");
    tx.insert_open_item(&extra).await.expect("insert_open_item");
    tx.insert_open_item(&main).await.expect("insert_open_item");
    tx.commit().await.expect("commit");

    let (payment_entry, mut payment) =
        drafted(&owner, 2, OperationKind::Payment, date(2027, 1, 10));
    payment.contact_id = Some(supplier.id);
    payment.currency = currency("USD");
    payment.rate = Some(ExchangeRate::from_micro(18_000_000).expect("a positive rate"));
    let first = SettlementRow {
        carrying_base: 700_000,
        paid_base: 720_000,
        vat_base: 96_552,
        ..settlement(0x31, payment.id, main.id, 40_000)
    };
    let paid_out = movement(0x41, payment.id, account.id, -40_000, -720_000);
    let mut tx = begin(store).await;
    tx.post_journal_entry(&payment_entry)
        .await
        .expect("post_journal_entry");
    tx.insert_operation(&payment)
        .await
        .expect("insert_operation");
    let locked = tx
        .lock_open_items(&[extra.id, main.id, extra.id])
        .await
        .expect("lock_open_items");
    assert_eq!(
        locked,
        vec![main.clone(), extra.clone()],
        "lock_open_items returns each item once, in ascending id order"
    );
    assert_eq!(
        tx.lock_open_items(&[main.id, Uuid::from_u128(0x99)]).await,
        Err(StoreError::NotFound),
        "one unknown id fails the whole call"
    );
    assert_eq!(tx.lock_open_items(&[]).await, Ok(Vec::new()));
    tx.update_open_item(main.id, 76_000, 1_330_000, 183_448, true)
        .await
        .expect("update_open_item");
    tx.insert_settlements(std::slice::from_ref(&first))
        .await
        .expect("insert_settlements");
    tx.insert_money_movements(std::slice::from_ref(&paid_out))
        .await
        .expect("insert_money_movements");
    tx.commit().await.expect("commit");

    let after_first = OpenItem {
        outstanding: 76_000,
        outstanding_base: 1_330_000,
        vat_pending_base: 183_448,
        ..main.clone()
    };
    let mut tx = begin(store).await;
    assert_eq!(
        tx.open_items_for_operation(purchase.id).await,
        Ok(vec![after_first.clone(), extra.clone()]),
        "several open items per operation, by id"
    );
    assert_eq!(
        tx.open_items_for_operation(payment.id).await,
        Ok(Vec::new())
    );
    assert_eq!(
        tx.settlements_for_open_item(main.id).await,
        Ok(vec![first.clone()])
    );
    assert_eq!(tx.settlements_for_open_item(extra.id).await, Ok(Vec::new()));
    assert_eq!(
        tx.settlements_for_operation(payment.id).await,
        Ok(vec![first.clone()])
    );
    assert_eq!(
        tx.settlements_for_operation(purchase.id).await,
        Ok(Vec::new())
    );
    assert_eq!(
        tx.money_movements_for_operation(payment.id).await,
        Ok(vec![paid_out.clone()])
    );
    assert_eq!(
        tx.money_movements_for_operation(purchase.id).await,
        Ok(Vec::new())
    );
    assert_eq!(
        tx.update_open_item(Uuid::from_u128(0x99), 0, 0, 0, true)
            .await,
        Err(StoreError::NotFound)
    );
    tx.commit().await.expect("commit a read-only transaction");

    let detail = store
        .operation_detail(payment.id)
        .await
        .expect("operation_detail");
    assert_eq!(detail.settlements, vec![first.clone()]);
    assert_eq!(detail.movements, vec![paid_out.clone()]);
    assert_eq!(detail.entry, payment_entry);

    assert_eq!(
        store.list_open_items(OpenItemKind::Payable, true).await,
        Ok(vec![
            (after_first.clone(), purchase.date),
            (extra.clone(), purchase.date)
        ]),
        "by due date, items without one last"
    );
    assert_eq!(
        store.list_open_items(OpenItemKind::Receivable, false).await,
        Ok(Vec::new())
    );

    let second = settlement(0x32, payment.id, main.id, 76_000);
    let mut tx = begin(store).await;
    tx.insert_settlements(std::slice::from_ref(&second))
        .await
        .expect("insert_settlements");
    tx.update_open_item(main.id, 0, 0, 0, true)
        .await
        .expect("update_open_item");
    tx.update_open_item(extra.id, 50_000, 875_000, 0, false)
        .await
        .expect("update_open_item");
    tx.commit().await.expect("commit");
    let settled = OpenItem {
        outstanding: 0,
        outstanding_base: 0,
        vat_pending_base: 0,
        ..main.clone()
    };
    let deactivated = OpenItem {
        active: false,
        ..extra.clone()
    };
    let mut tx = begin(store).await;
    assert_eq!(
        tx.settlements_for_open_item(main.id).await,
        Ok(vec![first.clone(), second.clone()]),
        "settlements by id"
    );
    assert_eq!(
        tx.settlements_for_operation(payment.id).await,
        Ok(vec![first, second])
    );
    drop(tx);
    assert_eq!(
        store.list_open_items(OpenItemKind::Payable, true).await,
        Ok(Vec::new()),
        "a settled item and an inactive one are not open"
    );
    assert_eq!(
        store.list_open_items(OpenItemKind::Payable, false).await,
        Ok(vec![(settled, purchase.date), (deactivated, purchase.date)])
    );

    let mut tx = begin(store).await;
    assert!(
        matches!(
            tx.update_open_item(main.id, 116_001, 0, 0, true).await,
            Err(StoreError::Invalid(_))
        ),
        "outstanding above the original amount"
    );
    drop(tx);
    let mut tx = begin(store).await;
    let broken = open_item(0x50, purchase.id, OpenItemKind::Payable, 0);
    assert!(
        matches!(
            tx.insert_open_item(&broken).await,
            Err(StoreError::Invalid(_))
        ),
        "an original amount that is not positive"
    );
    drop(tx);
    let mut tx = begin(store).await;
    let empty = settlement(0x60, payment.id, main.id, 0);
    assert!(
        matches!(
            tx.insert_settlements(&[empty]).await,
            Err(StoreError::Invalid(_))
        ),
        "a settlement that pays nothing"
    );
}

async fn money_balances_sum_movements<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    assert_eq!(
        store.money_account_balances().await,
        Ok(Vec::new()),
        "no accounts, no balances"
    );
    let dollars = money_account(store, "Dollars", "USD").await;
    let pesos = money_account(store, "Pesos", "MXN").await;
    let idle = money_account(store, "Idle", "MXN").await;
    assert_eq!(
        store.money_account_balances().await,
        Ok(vec![(dollars.id, 0, 0), (pesos.id, 0, 0), (idle.id, 0, 0)]),
        "accounts without movements are zero"
    );

    let contribution = drafted(
        &owner,
        1,
        OperationKind::OwnerContribution,
        date(2026, 12, 1),
    );
    let transfer = drafted(&owner, 2, OperationKind::Transfer, date(2026, 12, 2));
    write_operation(store, &contribution, &[]).await;
    write_operation(store, &transfer, &[]).await;
    let mut tx = begin(store).await;
    tx.insert_money_movements(&[
        movement(1, contribution.1.id, dollars.id, 100_000, 1_750_000),
        movement(2, transfer.1.id, dollars.id, -25_000, -437_500),
        movement(3, transfer.1.id, pesos.id, 437_500, 437_500),
    ])
    .await
    .expect("insert_money_movements");
    tx.commit().await.expect("commit");

    assert_eq!(
        store.money_account_balances().await,
        Ok(vec![
            (dollars.id, 75_000, 1_312_500),
            (pesos.id, 437_500, 437_500),
            (idle.id, 0, 0),
        ]),
        "the sums of amount and amount_base, oldest account first"
    );
    let mut tx = begin(store).await;
    tx.insert_money_movements(&[movement(4, transfer.1.id, idle.id, -900, -900)])
        .await
        .expect("insert_money_movements");
    tx.commit().await.expect("commit");
    assert_eq!(
        store
            .money_account_balances()
            .await
            .map(|balances| balances[2]),
        Ok((idle.id, -900, -900)),
        "a balance can be negative"
    );
}

async fn money_account_balance_sees_own_writes<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let dollars = money_account(store, "Dollars", "USD").await;
    let pesos = money_account(store, "Pesos", "MXN").await;
    let contribution = drafted(
        &owner,
        1,
        OperationKind::OwnerContribution,
        date(2026, 12, 1),
    );
    let withdrawal = drafted(&owner, 2, OperationKind::OwnerWithdrawal, date(2026, 12, 2));
    write_operation(store, &contribution, &[]).await;
    write_operation(store, &withdrawal, &[]).await;

    let mut tx = begin(store).await;
    assert_eq!(
        tx.money_account_balance(dollars.id).await,
        Ok((0, 0)),
        "an account without movements is at zero"
    );
    tx.insert_money_movements(&[
        movement(1, contribution.1.id, dollars.id, 10_000, 175_000),
        movement(2, contribution.1.id, pesos.id, 99_000, 99_000),
    ])
    .await
    .expect("insert_money_movements");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.money_account_balance(dollars.id).await,
        Ok((10_000, 175_000)),
        "committed movements of that account only"
    );
    tx.insert_money_movements(&[movement(3, withdrawal.1.id, dollars.id, -15_000, -270_000)])
        .await
        .expect("insert_money_movements");
    assert_eq!(
        tx.money_account_balance(dollars.id).await,
        Ok((-5_000, -95_000)),
        "the transaction sees its own writes, and a balance can be negative"
    );
    assert_eq!(
        tx.money_account_balance(pesos.id).await,
        Ok((99_000, 99_000))
    );
    drop(tx);

    let mut tx = begin(store).await;
    assert_eq!(
        tx.money_account_balance(dollars.id).await,
        Ok((10_000, 175_000)),
        "a dropped transaction leaves the balance as it was"
    );
}

async fn uncommitted_operation_leaves_nothing<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let account = money_account(store, "Cash", "MXN").await;
    let (posted, operation) = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 10));
    let item = open_item(0x10, operation.id, OpenItemKind::Payable, 5_000);

    let mut tx = begin(store).await;
    tx.post_journal_entry(&posted)
        .await
        .expect("post_journal_entry");
    tx.insert_operation(&operation)
        .await
        .expect("insert_operation");
    tx.insert_lines(&[plain_line(operation.id, 0, 5_000)])
        .await
        .expect("insert_lines");
    tx.insert_open_item(&item).await.expect("insert_open_item");
    tx.insert_settlements(&[settlement(0x20, operation.id, item.id, 5_000)])
        .await
        .expect("insert_settlements");
    tx.insert_money_movements(&[movement(0x30, operation.id, account.id, -5_000, -5_000)])
        .await
        .expect("insert_money_movements");
    assert_eq!(
        tx.lock_operation(operation.id).await,
        Ok(operation.clone()),
        "the transaction sees its own writes"
    );
    drop(tx);

    assert_eq!(
        store.operation_detail(operation.id).await,
        Err(StoreError::NotFound)
    );
    assert_eq!(
        store.journal_entry(posted.id).await,
        Err(StoreError::NotFound),
        "the entry is rolled back with the operation"
    );
    assert_eq!(
        store.list_operations(OperationFilter::default()).await,
        Ok(Vec::new())
    );
    assert_eq!(
        store.list_open_items(OpenItemKind::Payable, false).await,
        Ok(Vec::new())
    );
    assert_eq!(
        store.money_account_balances().await,
        Ok(vec![(account.id, 0, 0)])
    );
    let mut tx = begin(store).await;
    assert_eq!(tx.active_operations_exist(&[]).await, Ok(false));
    assert_eq!(tx.operation_lines(operation.id).await, Ok(Vec::new()));
    assert_eq!(
        tx.open_items_for_operation(operation.id).await,
        Ok(Vec::new())
    );
    assert_eq!(
        tx.settlements_for_operation(operation.id).await,
        Ok(Vec::new())
    );
    assert_eq!(
        tx.money_movements_for_operation(operation.id).await,
        Ok(Vec::new())
    );
    drop(tx);

    write_operation(store, &(posted, operation.clone()), &[]).await;
    assert_eq!(
        store
            .operation_detail(operation.id)
            .await
            .map(|detail| detail.operation),
        Ok(operation),
        "the rolled-back ids are free again"
    );
}

async fn list_operations_filters<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let ana = contact_named(store, "Ana", ContactKind::Both).await;
    let beto = contact_named(store, "Beto", ContactKind::Both).await;
    let rows = [
        (1, OperationKind::Purchase, date(2026, 12, 1), Some(ana.id)),
        (2, OperationKind::Sale, date(2026, 12, 5), Some(ana.id)),
        (3, OperationKind::Sale, date(2026, 12, 5), Some(beto.id)),
        (4, OperationKind::Sale, date(2026, 12, 20), Some(beto.id)),
        (5, OperationKind::Expense, date(2026, 12, 20), None),
    ];
    let mut operations = Vec::new();
    for (n, kind, on, contact_id) in rows {
        let mut draft = drafted(&owner, n, kind, on);
        draft.1.contact_id = contact_id;
        write_operation(store, &draft, &[]).await;
        operations.push(draft.1);
    }
    let mut tx = begin(store).await;
    tx.set_operation_status(operations[2].id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    tx.commit().await.expect("commit");
    operations[2].status = OperationStatus::Cancelled;
    let [o1, o2, o3, o4, o5] = [0, 1, 2, 3, 4].map(|index| operations[index].clone());

    let listed = |filter: OperationFilter| async move {
        store
            .list_operations(filter.clone())
            .await
            .unwrap_or_else(|error| panic!("list_operations({filter:?}) failed: {error}"))
            .into_iter()
            .map(|row| row.operation)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        listed(OperationFilter::default()).await,
        vec![o5.clone(), o4.clone(), o3.clone(), o2.clone(), o1.clone()],
        "date descending, then id descending"
    );
    assert_eq!(
        listed(OperationFilter {
            kind: Some(OperationKind::Sale),
            ..Default::default()
        })
        .await,
        vec![o4.clone(), o3.clone(), o2.clone()]
    );
    assert_eq!(
        listed(OperationFilter {
            kind: Some(OperationKind::Sale),
            status: Some(OperationStatus::Active),
            ..Default::default()
        })
        .await,
        vec![o4.clone(), o2.clone()]
    );
    assert_eq!(
        listed(OperationFilter {
            status: Some(OperationStatus::Cancelled),
            ..Default::default()
        })
        .await,
        vec![o3.clone()]
    );
    assert_eq!(
        listed(OperationFilter {
            from: Some(date(2026, 12, 5)),
            to: Some(date(2026, 12, 20)),
            ..Default::default()
        })
        .await,
        vec![o5.clone(), o4.clone(), o3.clone(), o2.clone()],
        "both ends of the date range are inclusive"
    );
    assert_eq!(
        listed(OperationFilter {
            from: Some(date(2026, 12, 6)),
            ..Default::default()
        })
        .await,
        vec![o5.clone(), o4.clone()]
    );
    assert_eq!(
        listed(OperationFilter {
            to: Some(date(2026, 12, 4)),
            ..Default::default()
        })
        .await,
        vec![o1.clone()]
    );
    assert_eq!(
        listed(OperationFilter {
            from: Some(date(2026, 12, 21)),
            ..Default::default()
        })
        .await,
        Vec::new()
    );
    assert_eq!(
        listed(OperationFilter {
            contact_id: Some(ana.id),
            ..Default::default()
        })
        .await,
        vec![o2.clone(), o1.clone()]
    );
    assert_eq!(
        listed(OperationFilter {
            kind: Some(OperationKind::Sale),
            from: Some(date(2026, 12, 2)),
            to: Some(date(2026, 12, 31)),
            status: Some(OperationStatus::Active),
            contact_id: Some(beto.id),
            ..Default::default()
        })
        .await,
        vec![o4]
    );
    assert_eq!(
        listed(OperationFilter {
            contact_id: Some(Uuid::from_u128(0x6057)),
            ..Default::default()
        })
        .await,
        Vec::new(),
        "a contact with no operations"
    );
}

async fn list_operations_is_capped<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let mut tx = begin(store).await;
    for n in 1..=501_u128 {
        let on = if n <= 250 {
            date(2026, 12, 1)
        } else {
            date(2026, 12, 2)
        };
        let (posted, operation) = drafted(&owner, n, OperationKind::Sale, on);
        tx.post_journal_entry(&posted)
            .await
            .expect("post_journal_entry");
        tx.insert_operation(&operation)
            .await
            .expect("insert_operation");
    }
    tx.commit().await.expect("commit");

    let listed = store
        .list_operations(OperationFilter::default())
        .await
        .expect("list_operations");
    assert_eq!(listed.len(), 500, "at most 500 operations");
    let id = |index: usize| listed[index].operation.id;
    assert_eq!(id(0), op_id(501), "the newest first");
    assert_eq!(id(250), op_id(251), "the last of the newer date");
    assert_eq!(id(251), op_id(250), "the older date follows");
    assert_eq!(id(499), op_id(2), "the oldest operation is cut off");
}

async fn list_operations_pages_without_gaps_or_repeats<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let rows = [
        (0x01, date(2026, 12, 1)),
        (0x02, date(2026, 12, 1)),
        (0x09, date(2026, 12, 5)),
        (0x0A, date(2026, 12, 5)),
        (0x0F, date(2026, 12, 5)),
        (0x10, date(2026, 12, 20)),
        (0x1A, date(2026, 12, 20)),
    ];
    for (n, on) in rows {
        write_operation(store, &drafted(&owner, n, OperationKind::Sale, on), &[]).await;
    }
    let full = store
        .list_operations(OperationFilter::default())
        .await
        .expect("list_operations");
    assert_eq!(
        full.iter().map(|o| o.operation.id).collect::<Vec<_>>(),
        [0x1A, 0x10, 0x0F, 0x0A, 0x09, 0x02, 0x01].map(op_id),
        "date descending, then id descending"
    );

    let page = |after: Option<(NaiveDate, Uuid)>, limit: u32| {
        let filter = OperationFilter {
            after,
            limit,
            ..Default::default()
        };
        async move {
            store
                .list_operations(filter.clone())
                .await
                .unwrap_or_else(|error| panic!("list_operations({filter:?}) failed: {error}"))
        }
    };
    let cursor = |rows: &[ListedOperation]| {
        rows.last()
            .map(|row| (row.operation.date, row.operation.id))
    };

    let first = page(None, 3).await;
    assert_eq!(first, full[0..3], "the first page is the head of the list");
    let second = page(cursor(&first), 3).await;
    assert_eq!(
        second,
        full[3..6],
        "a page boundary may fall inside one date"
    );
    let third = page(cursor(&second), 3).await;
    assert_eq!(third, full[6..7], "the last page is the short one");
    assert_eq!(page(cursor(&third), 3).await, Vec::new(), "nothing is left");
    let walked: Vec<ListedOperation> = [first, second, third].concat();
    assert_eq!(walked, full, "the pages join into the full list");

    let by_one = {
        let mut walked = Vec::new();
        let mut after = None;
        loop {
            let next = page(after, 1).await;
            let Some(last) = cursor(&next) else {
                break;
            };
            walked.extend(next);
            after = Some(last);
        }
        walked
    };
    assert_eq!(by_one, full, "one row per page walks the same list");

    assert_eq!(
        page(Some((date(2026, 12, 5), op_id(0x0A))), 500).await,
        full[4..],
        "after is exclusive: the row at the cursor is not repeated"
    );
    assert_eq!(
        page(Some((date(2026, 12, 5), Uuid::nil())), 500).await,
        full[5..],
        "the rows of the cursor date with a smaller id come after it, and none with a greater one"
    );
    assert_eq!(
        page(Some((date(2026, 12, 6), Uuid::nil())), 2).await,
        full[2..4],
        "a cursor between two dates need not be a row"
    );
    assert_eq!(
        page(Some((date(2026, 12, 1), Uuid::nil())), 500).await,
        Vec::new(),
        "nothing is older than the oldest date"
    );
    assert_eq!(
        store
            .list_operations(OperationFilter {
                from: Some(date(2026, 12, 5)),
                to: Some(date(2026, 12, 5)),
                after: Some((date(2026, 12, 5), op_id(0x0F))),
                limit: 1,
                ..Default::default()
            })
            .await,
        Ok(vec![full[3].clone()]),
        "the cursor combines with the other filters"
    );
}

async fn active_operation_queries<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let mut tx = begin(store).await;
    assert_eq!(tx.active_operations_exist(&[]).await, Ok(false));
    assert_eq!(tx.active_opening().await, Ok(None));
    tx.commit().await.expect("commit");

    let old_opening = drafted(&owner, 1, OperationKind::Opening, date(2026, 1, 1));
    let opening = drafted(&owner, 2, OperationKind::Opening, date(2026, 1, 2));
    let sale = drafted(&owner, 3, OperationKind::Sale, date(2026, 1, 3));
    for draft in [&old_opening, &opening, &sale] {
        write_operation(store, draft, &[]).await;
    }
    let mut tx = begin(store).await;
    tx.set_operation_status(old_opening.1.id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    assert_eq!(
        tx.active_opening().await,
        Ok(Some(opening.1.clone())),
        "a cancelled opening does not count"
    );
    assert_eq!(tx.active_operations_exist(&[]).await, Ok(true));
    assert_eq!(
        tx.active_operations_exist(&[OperationKind::Opening]).await,
        Ok(true),
        "the sale is not an opening"
    );
    assert_eq!(
        tx.active_operations_exist(&[OperationKind::Opening, OperationKind::Sale])
            .await,
        Ok(false)
    );
    assert_eq!(
        tx.active_operations_exist(&[OperationKind::Sale]).await,
        Ok(true)
    );
    tx.set_operation_status(sale.1.id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    assert_eq!(
        tx.active_operations_exist(&[OperationKind::Opening]).await,
        Ok(false),
        "a cancelled sale does not count"
    );
    tx.set_operation_status(opening.1.id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    assert_eq!(tx.active_operations_exist(&[]).await, Ok(false));
    assert_eq!(tx.active_opening().await, Ok(None));
}

async fn dependents_follow_related_and_settlements<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let account = money_account(store, "Cash", "MXN").await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    let item = open_item(0x10, purchase.1.id, OpenItemKind::Payable, 10_000);
    let mut paying = drafted(&owner, 2, OperationKind::Payment, date(2027, 1, 10));
    paying.1.related_id = Some(purchase.1.id);
    let late = drafted(&owner, 3, OperationKind::Payment, date(2027, 1, 20));
    let cancelled_payment = drafted(&owner, 4, OperationKind::Payment, date(2027, 1, 11));
    let mut credit_note = drafted(&owner, 5, OperationKind::SaleDiscount, date(2027, 1, 5));
    credit_note.1.related_id = Some(purchase.1.id);
    let mut cancelled_note = drafted(&owner, 6, OperationKind::SaleDiscount, date(2027, 1, 6));
    cancelled_note.1.related_id = Some(purchase.1.id);
    let unrelated = drafted(&owner, 7, OperationKind::Expense, date(2027, 1, 7));

    let mut tx = begin(store).await;
    for draft in [
        &purchase,
        &paying,
        &late,
        &cancelled_payment,
        &credit_note,
        &cancelled_note,
        &unrelated,
    ] {
        tx.post_journal_entry(&draft.0)
            .await
            .expect("post_journal_entry");
        tx.insert_operation(&draft.1)
            .await
            .expect("insert_operation");
    }
    tx.insert_open_item(&item).await.expect("insert_open_item");
    tx.insert_settlements(&[
        settlement(0x21, purchase.1.id, item.id, 1_000),
        settlement(0x22, paying.1.id, item.id, 2_000),
        settlement(0x23, late.1.id, item.id, 3_000),
        settlement(0x24, cancelled_payment.1.id, item.id, 4_000),
    ])
    .await
    .expect("insert_settlements");
    tx.insert_money_movements(&[movement(0x31, late.1.id, account.id, -3_000, -3_000)])
        .await
        .expect("insert_money_movements");
    tx.set_operation_status(cancelled_payment.1.id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    tx.set_operation_status(cancelled_note.1.id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.dependents(purchase.1.id).await,
        Ok(vec![
            credit_note.1.clone(),
            paying.1.clone(),
            late.1.clone()
        ]),
        "related or settling, active only, once each, by date then id; not the purchase itself"
    );
    assert_eq!(tx.dependents(paying.1.id).await, Ok(Vec::new()));
    assert_eq!(tx.dependents(unrelated.1.id).await, Ok(Vec::new()));
    assert_eq!(tx.dependents(op_id(99)).await, Ok(Vec::new()));
}

async fn lines_sourced_from_follow_kind_and_status<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let sale = drafted(&owner, 1, OperationKind::Sale, date(2027, 1, 1));
    let other_sale = drafted(&owner, 2, OperationKind::Sale, date(2027, 1, 1));
    let first_return = drafted(&owner, 3, OperationKind::CustomerReturn, date(2027, 1, 5));
    let second_return = drafted(&owner, 4, OperationKind::CustomerReturn, date(2027, 1, 6));
    let cancelled_return = drafted(&owner, 5, OperationKind::CustomerReturn, date(2027, 1, 7));
    let discount = drafted(&owner, 6, OperationKind::SaleDiscount, date(2027, 1, 8));
    let other_return = drafted(&owner, 7, OperationKind::CustomerReturn, date(2027, 1, 9));
    let sourced = |operation_id: Uuid, line_no: i32, source: (Uuid, i32)| OperationLine {
        source: Some(source),
        ..plain_line(operation_id, line_no, 100 + i64::from(line_no))
    };
    let first_lines = vec![
        sourced(first_return.1.id, 0, (sale.1.id, 1)),
        sourced(first_return.1.id, 1, (sale.1.id, 0)),
    ];
    let second_lines = vec![
        plain_line(second_return.1.id, 0, 5),
        sourced(second_return.1.id, 1, (sale.1.id, 1)),
    ];

    write_operation(
        store,
        &sale,
        &[
            plain_line(sale.1.id, 0, 1_000),
            plain_line(sale.1.id, 1, 2_000),
        ],
    )
    .await;
    write_operation(store, &other_sale, &[plain_line(other_sale.1.id, 0, 1_000)]).await;
    write_operation(store, &first_return, &first_lines).await;
    write_operation(store, &second_return, &second_lines).await;
    write_operation(
        store,
        &cancelled_return,
        &[sourced(cancelled_return.1.id, 0, (sale.1.id, 0))],
    )
    .await;
    write_operation(
        store,
        &discount,
        &[sourced(discount.1.id, 0, (sale.1.id, 0))],
    )
    .await;
    write_operation(
        store,
        &other_return,
        &[sourced(other_return.1.id, 0, (other_sale.1.id, 0))],
    )
    .await;
    let mut tx = begin(store).await;
    tx.set_operation_status(cancelled_return.1.id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    let mut expected = first_lines.clone();
    expected.push(second_lines[1].clone());
    assert_eq!(
        tx.lines_sourced_from(sale.1.id, OperationKind::CustomerReturn)
            .await,
        Ok(expected),
        "active returns only, by operation then line; not other sales' returns or unsourced lines"
    );
    assert_eq!(
        tx.lines_sourced_from(sale.1.id, OperationKind::SaleDiscount)
            .await,
        Ok(vec![sourced(discount.1.id, 0, (sale.1.id, 0))])
    );
    assert_eq!(
        tx.lines_sourced_from(sale.1.id, OperationKind::SupplierReturn)
            .await,
        Ok(Vec::new())
    );
    assert_eq!(
        tx.lines_sourced_from(op_id(99), OperationKind::CustomerReturn)
            .await,
        Ok(Vec::new())
    );
}

async fn operation_dates_read_by_id<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let sale = drafted(&owner, 1, OperationKind::Sale, date(2027, 1, 1));
    let purchase = drafted(&owner, 2, OperationKind::Purchase, date(2027, 3, 15));
    let cancelled = drafted(&owner, 3, OperationKind::Expense, date(2027, 2, 10));
    write_operation(store, &sale, &[]).await;
    write_operation(store, &purchase, &[]).await;
    write_operation(store, &cancelled, &[]).await;
    let mut tx = begin(store).await;
    tx.set_operation_status(cancelled.1.id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.operation_dates(&[purchase.1.id, sale.1.id, purchase.1.id, cancelled.1.id])
            .await,
        Ok(BTreeMap::from([
            (sale.1.id, date(2027, 1, 1)),
            (purchase.1.id, date(2027, 3, 15)),
            (cancelled.1.id, date(2027, 2, 10)),
        ])),
        "each distinct id once, whatever the status, in any order"
    );
    assert_eq!(
        tx.operation_dates(&[sale.1.id, op_id(99)]).await,
        Ok(BTreeMap::from([(sale.1.id, date(2027, 1, 1))])),
        "unknown ids are absent, not an error"
    );
    assert_eq!(tx.operation_dates(&[op_id(99)]).await, Ok(BTreeMap::new()));
    assert_eq!(tx.operation_dates(&[]).await, Ok(BTreeMap::new()));
}

async fn latest_rate_follows_date_status_and_currency<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let micro = |value: i64| Some(ExchangeRate::from_micro(value).expect("a positive rate"));
    let priced = |n: u128, kind: OperationKind, on: NaiveDate, code: &str, rate: Option<i64>| {
        let mut op = drafted(&owner, n, kind, on);
        op.1.currency = currency(code);
        op.1.rate = rate.and_then(micro);
        op
    };
    let early = priced(
        1,
        OperationKind::Sale,
        date(2027, 1, 5),
        "USD",
        Some(17_000_000),
    );
    let first_tie = priced(
        2,
        OperationKind::Purchase,
        date(2027, 1, 10),
        "USD",
        Some(17_500_000),
    );
    let second_tie = priced(
        3,
        OperationKind::Expense,
        date(2027, 1, 10),
        "USD",
        Some(17_600_000),
    );
    let cancelled = priced(
        4,
        OperationKind::Sale,
        date(2027, 1, 12),
        "USD",
        Some(99_000_000),
    );
    let mut cancellation = priced(
        5,
        OperationKind::Cancellation,
        date(2027, 1, 13),
        "USD",
        Some(99_000_000),
    );
    cancellation.1.cancels_id = Some(cancelled.1.id);
    let without_rate = priced(6, OperationKind::Sale, date(2027, 1, 15), "USD", None);
    let later = priced(
        7,
        OperationKind::Sale,
        date(2027, 2, 1),
        "USD",
        Some(18_000_000),
    );
    let euros = priced(
        8,
        OperationKind::Sale,
        date(2027, 1, 14),
        "EUR",
        Some(19_000_000),
    );
    let copies = [
        OperationKind::CustomerReturn,
        OperationKind::SupplierReturn,
        OperationKind::SaleDiscount,
        OperationKind::PurchaseDiscount,
    ]
    .into_iter()
    .zip(9..)
    .map(|(kind, n)| {
        let on = date(2027, 1, 7 + n as u32);
        priced(n, kind, on, "USD", Some(99_000_000))
    })
    .collect::<Vec<_>>();
    for op in [
        &early,
        &first_tie,
        &second_tie,
        &cancelled,
        &cancellation,
        &without_rate,
        &later,
        &euros,
    ]
    .into_iter()
    .chain(&copies)
    {
        write_operation(store, op, &[]).await;
    }
    let mut tx = begin(store).await;
    tx.set_operation_status(cancelled.1.id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    let usd = currency("USD");
    assert_eq!(
        tx.latest_rate(usd, date(2027, 1, 4)).await,
        Ok(None),
        "nothing is dated on or before"
    );
    assert_eq!(
        tx.latest_rate(usd, date(2027, 1, 5)).await,
        Ok(micro(17_000_000)),
        "the date itself counts"
    );
    assert_eq!(
        tx.latest_rate(usd, date(2027, 1, 10)).await,
        Ok(micro(17_600_000)),
        "newest by date, then by id"
    );
    assert_eq!(
        tx.latest_rate(usd, date(2027, 1, 31)).await,
        Ok(micro(17_600_000)),
        "a cancelled operation, an operation without a rate and the operations that copy the rate \
         of their source (a cancellation, a return, a discount) are ignored"
    );
    assert_eq!(
        tx.latest_rate(usd, date(2027, 2, 1)).await,
        Ok(micro(18_000_000))
    );
    assert_eq!(
        tx.latest_rate(currency("EUR"), date(2027, 2, 1)).await,
        Ok(micro(19_000_000)),
        "one currency at a time"
    );
    assert_eq!(
        tx.latest_rate(currency("EUR"), date(2027, 1, 13)).await,
        Ok(None)
    );
    assert_eq!(
        tx.latest_rate(currency("MXN"), date(2027, 2, 1)).await,
        Ok(None),
        "no operation in the currency has a rate"
    );
}

async fn tx_operation_locks_serialize<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    let item = open_item(0x10, purchase.1.id, OpenItemKind::Payable, 10_000);
    write_operation(store, &purchase, &[]).await;
    let mut tx = begin(store).await;
    tx.insert_open_item(&item).await.expect("insert_open_item");
    tx.commit().await.expect("commit");
    let (locked_tx, locked_rx) = futures::channel::oneshot::channel::<()>();

    // The holder locks the operation, signals, and holds the lock while it reads the operation
    // again. The changer starts only after the signal, so it must wait for the holder to commit:
    // without the row lock it would change the operation in the middle of the holder's
    // transaction.
    let holder = async {
        let mut tx = begin(store).await;
        let first = tx
            .lock_operation(purchase.1.id)
            .await
            .expect("lock_operation");
        assert_eq!(first.status, OperationStatus::Active);
        locked_tx.send(()).expect("the changer is waiting");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let second = tx
            .lock_operation(purchase.1.id)
            .await
            .expect("lock_operation again");
        assert_eq!(
            second.status,
            OperationStatus::Active,
            "a locked operation cannot change under the transaction that locked it"
        );
        tx.commit().await.expect("commit");
    };
    let changer = async {
        locked_rx
            .await
            .expect("the holder signals once it holds the lock");
        let mut tx = begin(store).await;
        tx.lock_operation(purchase.1.id)
            .await
            .expect("lock_operation");
        tx.set_operation_status(purchase.1.id, OperationStatus::Cancelled)
            .await
            .expect("set_operation_status");
        tx.commit().await.expect("commit");
    };
    tokio::join!(holder, changer);

    // The same for an open item, which the changer reaches without touching the operation.
    let (locked_tx, locked_rx) = futures::channel::oneshot::channel::<()>();
    let holder = async {
        let mut tx = begin(store).await;
        let first = tx
            .lock_open_items(&[item.id])
            .await
            .expect("lock_open_items");
        assert_eq!(first[0].outstanding, 10_000);
        locked_tx.send(()).expect("the changer is waiting");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let second = tx
            .lock_open_items(&[item.id])
            .await
            .expect("lock_open_items again");
        assert_eq!(
            second[0].outstanding, 10_000,
            "a locked open item cannot change under the transaction that locked it"
        );
        tx.commit().await.expect("commit");
    };
    let changer = async {
        locked_rx
            .await
            .expect("the holder signals once it holds the lock");
        let mut tx = begin(store).await;
        tx.lock_open_items(&[item.id])
            .await
            .expect("lock_open_items");
        tx.update_open_item(item.id, 0, 0, 0, false)
            .await
            .expect("update_open_item");
        tx.commit().await.expect("commit");
    };
    tokio::join!(holder, changer);

    let mut tx = begin(store).await;
    assert_eq!(
        tx.lock_operation(purchase.1.id).await.map(|op| op.status),
        Ok(OperationStatus::Cancelled),
        "the change is kept"
    );
    assert_eq!(
        tx.lock_open_items(&[item.id])
            .await
            .map(|items| (items[0].outstanding, items[0].active)),
        Ok((0, false))
    );
}

fn milli(value: i64) -> Quantity {
    Quantity::from_milli(value)
}

async fn stocked_product<S: Store>(store: &S, sku: &str, serial_tracked: bool) -> Product {
    store
        .create_product(NewProduct {
            serial_tracked,
            ..new_product(Some(sku), sku, ProductKind::Resale)
        })
        .await
        .unwrap_or_else(|error| panic!("create_product({sku:?}) failed: {error}"))
}

fn layer(
    id: u128,
    product_id: Uuid,
    operation_id: Uuid,
    line_no: i32,
    on: NaiveDate,
    quantity_milli: i64,
    cost: i64,
) -> InventoryLayer {
    InventoryLayer {
        id: Uuid::from_u128(id),
        product_id,
        operation_id,
        line_no,
        date: on,
        qty_in: milli(quantity_milli),
        cost_in: cost,
        qty_remaining: milli(quantity_milli),
        cost_remaining: cost,
        active: true,
    }
}

fn serial_item(
    id: u128,
    product_id: Uuid,
    serial: &str,
    cost: i64,
    status: SerialStatus,
) -> SerialItem {
    SerialItem {
        id: Uuid::from_u128(id),
        product_id,
        serial: serial.to_owned(),
        cost,
        status,
    }
}

async fn commit_layers<S: Store>(store: &S, layers: &[InventoryLayer]) {
    let mut tx = begin(store).await;
    for layer in layers {
        tx.insert_layer(layer)
            .await
            .unwrap_or_else(|error| panic!("insert_layer({}) failed: {error}", layer.id));
    }
    tx.commit().await.expect("commit");
}

async fn commit_serial_items<S: Store>(store: &S, items: &[SerialItem]) {
    let mut tx = begin(store).await;
    for item in items {
        tx.insert_serial_item(item).await.unwrap_or_else(|error| {
            panic!("insert_serial_item({:?}) failed: {error}", item.serial)
        });
    }
    tx.commit().await.expect("commit");
}

async fn layers_fifo_order<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let bolts = stocked_product(store, "BOLT", false).await;
    let nuts = stocked_product(store, "NUT", false).await;
    let first = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    let second = drafted(&owner, 2, OperationKind::Purchase, date(2026, 12, 5));
    write_operation(store, &first, &[]).await;
    write_operation(store, &second, &[]).await;

    let newest = layer(
        0x30,
        bolts.id,
        second.1.id,
        1,
        date(2026, 12, 5),
        2_000,
        2_000,
    );
    let tie_high = layer(
        0x50,
        bolts.id,
        first.1.id,
        0,
        date(2026, 12, 3),
        1_000,
        1_500,
    );
    let oldest = layer(
        0x40,
        bolts.id,
        first.1.id,
        2,
        date(2026, 12, 1),
        5_000,
        4_000,
    );
    let tie_low = layer(
        0x10,
        bolts.id,
        second.1.id,
        2,
        date(2026, 12, 3),
        3_000,
        2_100,
    );
    let used_up = InventoryLayer {
        qty_remaining: Quantity::ZERO,
        cost_remaining: 0,
        ..layer(0x01, bolts.id, first.1.id, 1, date(2026, 11, 1), 1_000, 900)
    };
    let retired = InventoryLayer {
        active: false,
        ..layer(
            0x02,
            bolts.id,
            second.1.id,
            0,
            date(2026, 11, 2),
            1_000,
            900,
        )
    };
    let other_product = layer(0x03, nuts.id, second.1.id, 0, date(2026, 10, 1), 500, 250);
    commit_layers(
        store,
        &[
            newest.clone(),
            tie_high.clone(),
            oldest.clone(),
            tie_low.clone(),
            used_up.clone(),
            retired.clone(),
            other_product.clone(),
        ],
    )
    .await;

    let mut tx = begin(store).await;
    assert_eq!(
        tx.open_layers(bolts.id, NaiveDate::MAX).await,
        Ok(vec![
            oldest.clone(),
            tie_low.clone(),
            tie_high.clone(),
            newest.clone()
        ]),
        "active layers with goods left, by date and then id, whatever the insertion order"
    );
    assert_eq!(
        tx.open_layers(nuts.id, NaiveDate::MAX).await,
        Ok(vec![other_product.clone()]),
        "only the layers of the product"
    );
    assert_eq!(
        tx.open_layers(Uuid::from_u128(0x6057), NaiveDate::MAX)
            .await,
        Ok(Vec::new()),
        "an unknown product has no layers"
    );
    assert_eq!(
        tx.open_layers(bolts.id, date(2026, 12, 3)).await,
        Ok(vec![oldest.clone(), tie_low.clone(), tie_high.clone()]),
        "a layer dated exactly on `through` is included, a later one is not"
    );
    assert_eq!(
        tx.open_layers(bolts.id, date(2026, 12, 2)).await,
        Ok(vec![oldest.clone()]),
        "only the layers dated on or before `through`"
    );
    assert_eq!(
        tx.open_layers(bolts.id, date(2026, 11, 30)).await,
        Ok(Vec::new()),
        "nothing is open before the oldest open layer"
    );
    assert_eq!(
        tx.layers_for_operation(first.1.id).await,
        Ok(vec![tie_high, used_up, oldest]),
        "every layer of the operation, used up or not, by line number"
    );
    assert_eq!(
        tx.layers_for_operation(second.1.id).await,
        Ok(vec![retired, other_product, newest, tie_low]),
        "by line number and then id"
    );
    assert_eq!(
        tx.layers_for_operation(Uuid::from_u128(0x6057)).await,
        Ok(Vec::new())
    );
}

async fn consumption_updates_layer<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let bolts = stocked_product(store, "BOLT", false).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    let sale = drafted(&owner, 2, OperationKind::Sale, date(2026, 12, 10));
    let later_sale = drafted(&owner, 3, OperationKind::Sale, date(2026, 12, 11));
    write_operation(store, &purchase, &[]).await;
    write_operation(store, &sale, &[]).await;
    write_operation(store, &later_sale, &[]).await;
    let big = layer(
        0x10,
        bolts.id,
        purchase.1.id,
        0,
        date(2026, 12, 1),
        10_000,
        5_000,
    );
    let small = layer(
        0x20,
        bolts.id,
        purchase.1.id,
        1,
        date(2026, 12, 2),
        4_000,
        3_000,
    );
    commit_layers(store, &[big.clone(), small.clone()]).await;

    let taken = |operation_id, line_no, layer: &InventoryLayer, quantity_milli, cost| Consumption {
        operation_id,
        line_no,
        layer_id: layer.id,
        quantity: milli(quantity_milli),
        cost,
    };
    let sale_rows = [
        taken(sale.1.id, 1, &small, 1_000, 750),
        taken(sale.1.id, 1, &big, 6_000, 3_000),
        taken(sale.1.id, 0, &big, 4_000, 2_000),
    ];
    let emptied = InventoryLayer {
        qty_remaining: Quantity::ZERO,
        cost_remaining: 0,
        ..big.clone()
    };
    let reduced = InventoryLayer {
        qty_remaining: milli(3_000),
        cost_remaining: 2_250,
        ..small.clone()
    };

    let mut tx = begin(store).await;
    tx.lock_products(&[bolts.id]).await.expect("lock_products");
    tx.update_layer(big.id, Quantity::ZERO, 0, true)
        .await
        .expect("update_layer");
    tx.update_layer(small.id, milli(3_000), 2_250, true)
        .await
        .expect("update_layer");
    tx.insert_consumptions(&sale_rows)
        .await
        .expect("insert_consumptions");
    assert_eq!(
        tx.open_layers(bolts.id, NaiveDate::MAX).await,
        Ok(vec![reduced.clone()]),
        "the transaction sees its own writes: a layer with nothing left is not open"
    );
    assert_eq!(
        tx.consumptions_for_operation(sale.1.id)
            .await
            .map(|rows| rows.len()),
        Ok(3)
    );
    drop(tx);

    let mut tx = begin(store).await;
    assert_eq!(
        tx.open_layers(bolts.id, NaiveDate::MAX).await,
        Ok(vec![big.clone(), small.clone()]),
        "a dropped transaction leaves the layers as they were"
    );
    assert_eq!(
        tx.consumptions_for_operation(sale.1.id).await,
        Ok(Vec::new())
    );
    tx.lock_products(&[bolts.id]).await.expect("lock_products");
    tx.update_layer(big.id, Quantity::ZERO, 0, true)
        .await
        .expect("update_layer");
    tx.update_layer(small.id, milli(3_000), 2_250, true)
        .await
        .expect("update_layer");
    tx.insert_consumptions(&sale_rows)
        .await
        .expect("insert_consumptions");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.open_layers(bolts.id, NaiveDate::MAX).await,
        Ok(vec![reduced.clone()]),
        "only the layer with goods left is open"
    );
    assert_eq!(
        tx.layers_for_operation(purchase.1.id).await,
        Ok(vec![emptied.clone(), reduced.clone()]),
        "a used-up layer stays; qty_in and cost_in never change"
    );
    assert_eq!(
        tx.consumptions_for_operation(sale.1.id).await,
        Ok(vec![
            taken(sale.1.id, 0, &big, 4_000, 2_000),
            taken(sale.1.id, 1, &big, 6_000, 3_000),
            taken(sale.1.id, 1, &small, 1_000, 750),
        ]),
        "by line number and then layer id"
    );
    assert_eq!(
        tx.consumptions_for_operation(purchase.1.id).await,
        Ok(Vec::new())
    );
    drop(tx);

    let last = taken(later_sale.1.id, 0, &small, 3_000, 2_250);
    let mut tx = begin(store).await;
    tx.update_layer(small.id, Quantity::ZERO, 0, false)
        .await
        .expect("update_layer");
    tx.insert_consumptions(std::slice::from_ref(&last))
        .await
        .expect("insert_consumptions");
    tx.commit().await.expect("commit");
    let retired = InventoryLayer {
        qty_remaining: Quantity::ZERO,
        cost_remaining: 0,
        active: false,
        ..small.clone()
    };
    let mut tx = begin(store).await;
    assert_eq!(
        tx.open_layers(bolts.id, NaiveDate::MAX).await,
        Ok(Vec::new())
    );
    assert_eq!(
        tx.layers_for_operation(purchase.1.id).await,
        Ok(vec![emptied.clone(), retired]),
        "an inactive layer keeps its other fields"
    );
    assert_eq!(
        tx.consumptions_for_operation(later_sale.1.id).await,
        Ok(vec![last])
    );
    assert_eq!(
        tx.consumptions_for_operation(sale.1.id)
            .await
            .map(|rows| rows.len()),
        Ok(3),
        "each operation has its own rows"
    );
    drop(tx);

    let mut tx = begin(store).await;
    tx.update_layer(big.id, milli(10_000), 5_000, true)
        .await
        .expect("a layer can be restored, as a cancellation does");
    tx.commit().await.expect("commit");
    let mut tx = begin(store).await;
    assert_eq!(
        tx.open_layers(bolts.id, NaiveDate::MAX).await,
        Ok(vec![big])
    );
}

async fn layer_costs_can_be_lowered<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let bolts = stocked_product(store, "BOLT", false).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    write_operation(store, &purchase, &[]).await;
    let good = layer(
        0x10,
        bolts.id,
        purchase.1.id,
        0,
        date(2026, 12, 1),
        10_000,
        5_000,
    );
    commit_layers(store, std::slice::from_ref(&good)).await;

    let mut tx = begin(store).await;
    assert_eq!(
        tx.reprice_layer(Uuid::from_u128(0x6057), 0, 0).await,
        Err(StoreError::NotFound)
    );
    drop(tx);
    for (cost_in, cost_remaining) in [(-1, 0), (0, -1)] {
        let mut tx = begin(store).await;
        assert!(
            matches!(
                tx.reprice_layer(good.id, cost_in, cost_remaining).await,
                Err(StoreError::Invalid(_))
            ),
            "reprice_layer({cost_in}, {cost_remaining})"
        );
    }

    let mut tx = begin(store).await;
    tx.reprice_layer(good.id, 4_500, 4_500)
        .await
        .expect("reprice_layer");
    drop(tx);
    let mut tx = begin(store).await;
    assert_eq!(
        tx.layers_for_operation(purchase.1.id).await,
        Ok(vec![good.clone()]),
        "dropping the transaction keeps the old cost"
    );
    tx.reprice_layer(good.id, 4_500, 4_400)
        .await
        .expect("reprice_layer");
    tx.commit().await.expect("commit");
    let repriced = InventoryLayer {
        cost_in: 4_500,
        cost_remaining: 4_400,
        ..good
    };
    let mut tx = begin(store).await;
    assert_eq!(
        tx.layers_for_operation(purchase.1.id).await,
        Ok(vec![repriced.clone()]),
        "only the costs change"
    );
    assert_eq!(
        tx.open_layers(bolts.id, NaiveDate::MAX).await,
        Ok(vec![repriced])
    );
}

async fn layers_read_by_id<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let bolts = stocked_product(store, "BOLT", false).await;
    let nuts = stocked_product(store, "NUT", false).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    write_operation(store, &purchase, &[]).await;
    let first = layer(
        0x20,
        bolts.id,
        purchase.1.id,
        0,
        date(2026, 12, 1),
        10_000,
        5_000,
    );
    let second = InventoryLayer {
        qty_remaining: milli(0),
        cost_remaining: 0,
        active: false,
        ..layer(
            0x10,
            nuts.id,
            purchase.1.id,
            1,
            date(2026, 12, 1),
            2_000,
            800,
        )
    };
    commit_layers(store, &[first.clone(), second.clone()]).await;

    let mut tx = begin(store).await;
    assert_eq!(
        tx.layers_by_id(&[first.id, second.id, first.id]).await,
        Ok(vec![second.clone(), first.clone()]),
        "each once, by ascending id, used up and inactive ones included"
    );
    assert_eq!(tx.layers_by_id(&[]).await, Ok(Vec::new()));
    assert_eq!(
        tx.layers_by_id(&[first.id, Uuid::from_u128(0x6057)]).await,
        Err(StoreError::NotFound)
    );
}

async fn cost_adjustments_round_trip<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let bolts = stocked_product(store, "BOLT", false).await;
    let phones = stocked_product(store, "PHONE", true).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    let discount = drafted(
        &owner,
        2,
        OperationKind::PurchaseDiscount,
        date(2026, 12, 5),
    );
    write_operation(store, &purchase, &[]).await;
    write_operation(store, &discount, &[]).await;
    let bolt_layer = layer(
        0x10,
        bolts.id,
        purchase.1.id,
        0,
        date(2026, 12, 1),
        10_000,
        5_000,
    );
    commit_layers(store, std::slice::from_ref(&bolt_layer)).await;
    let items = [
        serial_item(0x30, phones.id, "SN-1", 100, SerialStatus::InStock),
        serial_item(0x20, phones.id, "SN-2", 200, SerialStatus::InStock),
    ];
    commit_serial_items(store, &items).await;
    let adjusted = |target, amount| CostAdjustment {
        operation_id: discount.1.id,
        target,
        amount,
    };
    let rows = [
        adjusted(CostTarget::SerialItem(items[0].id), 10),
        adjusted(CostTarget::Layer(bolt_layer.id), 500),
        adjusted(CostTarget::SerialItem(items[1].id), 20),
    ];

    let mut tx = begin(store).await;
    tx.insert_cost_adjustments(&rows)
        .await
        .expect("insert_cost_adjustments");
    drop(tx);
    let mut tx = begin(store).await;
    assert_eq!(
        tx.cost_adjustments_for_operation(discount.1.id).await,
        Ok(Vec::new()),
        "a dropped transaction writes nothing"
    );
    tx.insert_cost_adjustments(&rows)
        .await
        .expect("insert_cost_adjustments");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.cost_adjustments_for_operation(discount.1.id).await,
        Ok(vec![rows[1].clone(), rows[2].clone(), rows[0].clone()]),
        "layers first, then serial items, each by ascending id"
    );
    assert_eq!(
        tx.cost_adjustments_for_operation(purchase.1.id).await,
        Ok(Vec::new())
    );
    assert!(matches!(
        tx.insert_cost_adjustments(&[adjusted(CostTarget::Layer(Uuid::from_u128(0x6057)), 1)])
            .await,
        Err(StoreError::Backend(_))
    ));
}

/// An owner, a product with two layers and a serial-tracked unit, and an active cost correction of
/// the opening that loaded them.
struct Corrected {
    owner: User,
    product: Product,
    layers: [InventoryLayer; 2],
    unit: SerialItem,
    correction: (JournalEntry, Operation),
}

impl Corrected {
    async fn new<S: Store>(store: &S) -> Corrected {
        let owner = init_owner(store).await;
        let product = stocked_product(store, "BOLT", false).await;
        let phones = stocked_product(store, "PHONE", true).await;
        let on = date(2026, 12, 1);
        let opening = drafted(&owner, 1, OperationKind::Opening, on);
        let mut correction = drafted(&owner, 2, OperationKind::CostCorrection, date(2026, 12, 5));
        correction.1.related_id = Some(opening.1.id);
        write_operation(store, &opening, &[]).await;
        write_operation(store, &correction, &[]).await;
        let layers = [
            layer(0x10, product.id, opening.1.id, 0, on, 10_000, 5_000),
            layer(0x20, product.id, opening.1.id, 1, on, 4_000, 3_000),
        ];
        commit_layers(store, &layers).await;
        let unit = serial_item(0x30, phones.id, "SN-1", 100, SerialStatus::InStock);
        commit_serial_items(store, std::slice::from_ref(&unit)).await;
        Corrected {
            owner,
            product,
            layers,
            unit,
            correction,
        }
    }

    fn adjusted(&self, target: CostTarget, amount: i64) -> CostAdjustment {
        CostAdjustment {
            operation_id: self.correction.1.id,
            target,
            amount,
        }
    }
}

async fn negative_cost_adjustment_round_trips<S: Store>(store: &S) {
    let books = Corrected::new(store).await;
    let rows = vec![
        books.adjusted(CostTarget::Layer(books.layers[0].id), -10_800),
        books.adjusted(CostTarget::SerialItem(books.unit.id), -1),
    ];
    let mut tx = begin(store).await;
    tx.insert_cost_adjustments(&rows)
        .await
        .expect("insert_cost_adjustments");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.cost_adjustments_for_operation(books.correction.1.id)
            .await,
        Ok(rows)
    );
    let stored = tx
        .lock_operation(books.correction.1.id)
        .await
        .expect("lock_operation");
    assert_eq!(stored.kind, OperationKind::CostCorrection);
}

async fn zero_cost_adjustment_is_invalid<S: Store>(store: &S) {
    let books = Corrected::new(store).await;
    for target in [
        CostTarget::Layer(books.layers[0].id),
        CostTarget::SerialItem(books.unit.id),
    ] {
        let mut tx = begin(store).await;
        assert!(
            matches!(
                tx.insert_cost_adjustments(&[books.adjusted(target, 0)])
                    .await,
                Err(StoreError::Invalid(_))
            ),
            "{target:?}"
        );
    }
}

fn idempotency_record(owner: &User, key: u128, operation_id: Uuid) -> IdempotencyRecord {
    IdempotencyRecord {
        key: Uuid::from_u128(key),
        user_id: owner.id,
        request_hash: std::array::from_fn(|index| (index * 8) as u8),
        operation_id,
        warnings_json: r#"[{"code":"negative_balance","message":"Caja está en -1.00"}]"#.to_owned(),
    }
}

async fn claimed_key_is_found_after_commit<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let sale = drafted(&owner, 1, OperationKind::Sale, date(2026, 12, 1));
    let record = idempotency_record(&owner, 0xA, sale.1.id);

    let mut tx = begin(store).await;
    assert_eq!(tx.claim_idempotency_key(record.key).await, Ok(None));
    tx.post_journal_entry(&sale.0)
        .await
        .expect("post_journal_entry");
    tx.insert_operation(&sale.1)
        .await
        .expect("insert_operation");
    tx.insert_idempotency_record(&record)
        .await
        .expect("insert_idempotency_record");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.claim_idempotency_key(record.key).await,
        Ok(Some(record.clone()))
    );
    assert_eq!(
        tx.claim_idempotency_key(Uuid::from_u128(0xB)).await,
        Ok(None)
    );
    drop(tx);

    for (repeated, why) in [
        (
            idempotency_record(&owner, 0xA, op_id(1)),
            "a key is stored once",
        ),
        (
            idempotency_record(&owner, 0xB, op_id(1)),
            "an operation has one key",
        ),
        (
            idempotency_record(&owner, 0xB, op_id(9)),
            "the operation must exist",
        ),
    ] {
        let mut tx = begin(store).await;
        assert!(
            matches!(
                tx.insert_idempotency_record(&repeated).await,
                Err(StoreError::Backend(_))
            ),
            "{why}"
        );
    }
}

async fn rolled_back_key_is_free<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let sale = drafted(&owner, 1, OperationKind::Sale, date(2026, 12, 1));
    write_operation(store, &sale, &[]).await;
    let record = idempotency_record(&owner, 0xA, sale.1.id);

    let mut tx = begin(store).await;
    assert_eq!(tx.claim_idempotency_key(record.key).await, Ok(None));
    tx.insert_idempotency_record(&record)
        .await
        .expect("insert_idempotency_record");
    drop(tx);

    let mut tx = begin(store).await;
    assert_eq!(tx.claim_idempotency_key(record.key).await, Ok(None));
    tx.insert_idempotency_record(&record)
        .await
        .expect("the key can be used again");
    tx.commit().await.expect("commit");
}

async fn layer_writes_are_checked<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let bolts = stocked_product(store, "BOLT", false).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    write_operation(store, &purchase, &[]).await;
    let good = layer(
        0x10,
        bolts.id,
        purchase.1.id,
        0,
        date(2026, 12, 1),
        10_000,
        5_000,
    );
    commit_layers(store, std::slice::from_ref(&good)).await;

    let mut tx = begin(store).await;
    assert_eq!(
        tx.update_layer(Uuid::from_u128(0x6057), Quantity::ZERO, 0, true)
            .await,
        Err(StoreError::NotFound)
    );
    drop(tx);
    for (quantity, cost) in [(10_001, 5_000), (-1, 5_000), (5_000, -1)] {
        let mut tx = begin(store).await;
        assert!(
            matches!(
                tx.update_layer(good.id, milli(quantity), cost, true).await,
                Err(StoreError::Invalid(_))
            ),
            "update_layer({quantity}, {cost})"
        );
    }

    let bad_layers = [
        InventoryLayer {
            qty_in: Quantity::ZERO,
            qty_remaining: Quantity::ZERO,
            ..good.clone()
        },
        InventoryLayer {
            qty_in: milli(-1_000),
            qty_remaining: Quantity::ZERO,
            ..good.clone()
        },
        InventoryLayer {
            qty_remaining: milli(10_001),
            ..good.clone()
        },
        InventoryLayer {
            qty_remaining: milli(-1),
            ..good.clone()
        },
        InventoryLayer {
            cost_in: -1,
            ..good.clone()
        },
        InventoryLayer {
            cost_remaining: -1,
            ..good.clone()
        },
    ]
    .map(|layer| InventoryLayer {
        id: Uuid::from_u128(0x11),
        ..layer
    });
    for bad in bad_layers {
        let mut tx = begin(store).await;
        assert!(
            matches!(tx.insert_layer(&bad).await, Err(StoreError::Invalid(_))),
            "{bad:?}"
        );
    }

    let consumption = Consumption {
        operation_id: purchase.1.id,
        line_no: 0,
        layer_id: good.id,
        quantity: milli(1_000),
        cost: 500,
    };
    for bad in [
        Consumption {
            quantity: Quantity::ZERO,
            ..consumption.clone()
        },
        Consumption {
            quantity: milli(-1_000),
            ..consumption.clone()
        },
        Consumption {
            cost: -1,
            ..consumption.clone()
        },
    ] {
        let mut tx = begin(store).await;
        assert!(
            matches!(
                tx.insert_consumptions(std::slice::from_ref(&bad)).await,
                Err(StoreError::Invalid(_))
            ),
            "{bad:?}"
        );
    }
    let mut tx = begin(store).await;
    tx.insert_consumptions(&[Consumption {
        cost: 0,
        ..consumption
    }])
    .await
    .expect("a consumption may carry no cost");
    drop(tx);

    let mut tx = begin(store).await;
    assert_eq!(
        tx.layers_for_operation(purchase.1.id).await,
        Ok(vec![good]),
        "none of the refused writes left anything"
    );
}

async fn serial_items_unique_per_product<S: Store>(store: &S) {
    init_owner(store).await;
    let phones = stocked_product(store, "PHONE", true).await;
    let laptops = stocked_product(store, "LAPTOP", true).await;
    let first = serial_item(0x10, phones.id, "SN-1", 1_000, SerialStatus::InStock);
    commit_serial_items(store, std::slice::from_ref(&first)).await;

    let mut tx = begin(store).await;
    let again = SerialItem {
        id: Uuid::from_u128(0x11),
        ..first.clone()
    };
    assert_eq!(
        tx.insert_serial_item(&again).await,
        Err(StoreError::Conflict("serial_taken")),
        "the same serial of the same product"
    );
    let second = serial_item(0x12, phones.id, "SN-2", 2_000, SerialStatus::InStock);
    tx.insert_serial_item(&second)
        .await
        .expect("a conflict leaves the transaction usable");
    assert_eq!(
        tx.insert_serial_item(&SerialItem {
            id: Uuid::from_u128(0x13),
            ..second.clone()
        })
        .await,
        Err(StoreError::Conflict("serial_taken")),
        "a serial written earlier in the same transaction"
    );
    tx.commit().await.expect("commit");

    let sold = serial_item(0x14, phones.id, "SN-3", 3_000, SerialStatus::Sold);
    commit_serial_items(store, std::slice::from_ref(&sold)).await;
    let mut tx = begin(store).await;
    assert_eq!(
        tx.insert_serial_item(&SerialItem {
            id: Uuid::from_u128(0x15),
            status: SerialStatus::InStock,
            ..sold.clone()
        })
        .await,
        Err(StoreError::Conflict("serial_taken")),
        "a serial stays taken whatever the status of its item"
    );
    drop(tx);

    let elsewhere = serial_item(0x20, laptops.id, "SN-1", 9_000, SerialStatus::InStock);
    let lower_case = serial_item(0x21, phones.id, "sn-1", 1_000, SerialStatus::InStock);
    let mut tx = begin(store).await;
    tx.insert_serial_item(&elsewhere)
        .await
        .expect("the same serial in another product");
    tx.insert_serial_item(&lower_case)
        .await
        .expect("serials are compared exactly");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    tx.insert_serial_item(&serial_item(
        0x30,
        phones.id,
        "SN-9",
        500,
        SerialStatus::InStock,
    ))
    .await
    .expect("insert_serial_item");
    drop(tx);
    let reused = serial_item(0x31, phones.id, "SN-9", 600, SerialStatus::InStock);
    commit_serial_items(store, std::slice::from_ref(&reused)).await;

    let tablets = stocked_product(store, "TABLET", true).await;
    let gone = serial_item(0x50, tablets.id, "T-1", 700, SerialStatus::InStock);
    commit_serial_items(store, std::slice::from_ref(&gone)).await;
    let mut tx = begin(store).await;
    tx.set_serial_status(gone.id, SerialStatus::Cancelled, None)
        .await
        .expect("set_serial_status");
    let back = serial_item(0x51, tablets.id, "T-1", 800, SerialStatus::InStock);
    tx.insert_serial_item(&back)
        .await
        .expect("a cancelled item does not hold its serial");
    assert_eq!(
        tx.insert_serial_item(&serial_item(
            0x52,
            tablets.id,
            "T-1",
            900,
            SerialStatus::InStock
        ))
        .await,
        Err(StoreError::Conflict("serial_taken")),
        "the serial is taken again by its live item"
    );
    assert_eq!(
        tx.serial_items(tablets.id, &["T-1".to_owned()]).await,
        Ok(vec![back.clone()]),
        "the lookup finds the live item, not the cancelled one"
    );
    tx.commit().await.expect("commit");
    let mut tx = begin(store).await;
    tx.set_serial_status(back.id, SerialStatus::Sold, None)
        .await
        .expect("set_serial_status");
    assert_eq!(
        tx.insert_serial_item(&serial_item(
            0x53,
            tablets.id,
            "T-1",
            900,
            SerialStatus::InStock
        ))
        .await,
        Err(StoreError::Conflict("serial_taken")),
        "a sold item still holds its serial"
    );
    drop(tx);
    let mut stored = store
        .serial_items_for_product(tablets.id, None)
        .await
        .expect("serial_items_for_product");
    stored.sort_by_key(|item| item.id);
    assert_eq!(
        stored,
        vec![
            SerialItem {
                status: SerialStatus::Cancelled,
                ..gone
            },
            back
        ],
        "both rows are kept"
    );

    let mut tx = begin(store).await;
    let negative = serial_item(0x40, phones.id, "SN-NEG", -1, SerialStatus::InStock);
    assert!(
        matches!(
            tx.insert_serial_item(&negative).await,
            Err(StoreError::Invalid(_))
        ),
        "a negative cost"
    );
    drop(tx);
    assert_eq!(
        store.serial_items_for_product(phones.id, None).await,
        Ok(vec![first, second, sold, reused, lower_case]),
        "the rolled-back serial was never stored and the refused writes left nothing"
    );
}

async fn returned_and_written_off_serials_are_free<S: Store>(store: &S) {
    init_owner(store).await;
    let phones = stocked_product(store, "PHONE", true).await;
    let laptops = stocked_product(store, "LAPTOP", true).await;
    let wanted = |serials: &[&str]| {
        serials
            .iter()
            .map(|serial| (*serial).to_owned())
            .collect::<Vec<_>>()
    };

    let first = serial_item(0x10, phones.id, "SN-1", 100, SerialStatus::InStock);
    commit_serial_items(store, std::slice::from_ref(&first)).await;
    let mut tx = begin(store).await;
    tx.set_serial_status(first.id, SerialStatus::Returned, None)
        .await
        .expect("set_serial_status");
    let again = serial_item(0x11, phones.id, "SN-1", 110, SerialStatus::InStock);
    tx.insert_serial_item(&again)
        .await
        .expect("a returned item does not hold its serial");
    let returned_first = SerialItem {
        status: SerialStatus::Returned,
        ..first.clone()
    };
    assert_eq!(
        tx.serial_items(phones.id, &wanted(&["SN-1"])).await,
        Ok(vec![again.clone()]),
        "the lookup finds the live item, not the returned one"
    );
    assert_eq!(
        tx.insert_serial_item(&serial_item(
            0x12,
            phones.id,
            "SN-1",
            120,
            SerialStatus::InStock
        ))
        .await,
        Err(StoreError::Conflict("serial_taken")),
        "the serial is taken again by its live item"
    );
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    tx.set_serial_status(again.id, SerialStatus::Sold, None)
        .await
        .expect("set_serial_status");
    assert_eq!(
        tx.insert_serial_item(&serial_item(
            0x13,
            phones.id,
            "SN-1",
            130,
            SerialStatus::InStock
        ))
        .await,
        Err(StoreError::Conflict("serial_taken")),
        "a sold item still holds its serial"
    );
    tx.set_serial_status(again.id, SerialStatus::WrittenOff, None)
        .await
        .expect("set_serial_status");
    let third = serial_item(0x14, phones.id, "SN-1", 140, SerialStatus::InStock);
    tx.insert_serial_item(&third)
        .await
        .expect("a written-off item does not hold its serial");
    let written_off_again = SerialItem {
        status: SerialStatus::WrittenOff,
        ..again.clone()
    };
    assert_eq!(
        tx.serial_items(phones.id, &wanted(&["SN-1"])).await,
        Ok(vec![third.clone()])
    );
    tx.commit().await.expect("commit");
    assert_eq!(
        store.serial_items_for_product(phones.id, None).await,
        Ok(vec![returned_first, written_off_again, third.clone()]),
        "every item of the serial is kept, units sharing a serial by id"
    );

    let mut tx = begin(store).await;
    assert_eq!(
        tx.set_serial_status(first.id, SerialStatus::InStock, None)
            .await,
        Err(StoreError::Conflict("serial_taken")),
        "a returned item cannot come back while a live item has its serial"
    );
    drop(tx);
    let mut tx = begin(store).await;
    assert_eq!(
        tx.set_serial_status(again.id, SerialStatus::Sold, Some(1))
            .await,
        Err(StoreError::Conflict("serial_taken")),
        "nor can a written-off item be sold"
    );
    drop(tx);
    let mut tx = begin(store).await;
    tx.set_serial_status(third.id, SerialStatus::Sold, Some(150))
        .await
        .expect("a live item changes between live statuses");
    tx.set_serial_status(first.id, SerialStatus::WrittenOff, None)
        .await
        .expect("an item that is not live changes freely");
    drop(tx);
    assert_eq!(
        store
            .serial_items_for_product(phones.id, Some(SerialStatus::InStock))
            .await,
        Ok(vec![third.clone()]),
        "the refused and dropped changes left nothing"
    );

    let old_returned = serial_item(0x20, phones.id, "SN-2", 200, SerialStatus::Returned);
    let new_written_off = serial_item(0x21, phones.id, "SN-2", 210, SerialStatus::WrittenOff);
    let cancelled = serial_item(0x22, phones.id, "SN-2", 220, SerialStatus::Cancelled);
    commit_serial_items(store, &[new_written_off.clone(), cancelled, old_returned]).await;
    let mut tx = begin(store).await;
    assert_eq!(
        tx.serial_items(phones.id, &wanted(&["SN-2"])).await,
        Ok(vec![new_written_off.clone()]),
        "with no live item, the newest by id, never a cancelled one"
    );
    drop(tx);

    let old_live = serial_item(0x30, phones.id, "SN-3", 300, SerialStatus::InStock);
    let new_returned = serial_item(0x31, phones.id, "SN-3", 310, SerialStatus::Returned);
    commit_serial_items(store, &[new_returned, old_live.clone()]).await;
    let mut tx = begin(store).await;
    assert_eq!(
        tx.serial_items(phones.id, &wanted(&["SN-3", "SN-2", "SN-1", "SN-3"]))
            .await,
        Ok(vec![old_live.clone(), new_written_off.clone(), third,]),
        "a live item wins over a newer one that is not live, in the order asked"
    );
    drop(tx);

    let elsewhere = serial_item(0x40, laptops.id, "SN-1", 900, SerialStatus::InStock);
    commit_serial_items(store, std::slice::from_ref(&elsewhere)).await;
    let mut tx = begin(store).await;
    assert_eq!(
        tx.serial_items(laptops.id, &wanted(&["SN-1"])).await,
        Ok(vec![elsewhere]),
        "only the items of the product"
    );
    drop(tx);
}

async fn serial_items_lookup_and_status<S: Store>(store: &S) {
    init_owner(store).await;
    let phones = stocked_product(store, "PHONE", true).await;
    let laptops = stocked_product(store, "LAPTOP", true).await;
    let empty = stocked_product(store, "EMPTY", true).await;
    let sn3 = serial_item(0x30, phones.id, "SN-3", 300, SerialStatus::Sold);
    let sn1 = serial_item(0x10, phones.id, "SN-1", 100, SerialStatus::InStock);
    let sn2 = serial_item(0x20, phones.id, "SN-2", 200, SerialStatus::InStock);
    let sn10 = serial_item(0x40, phones.id, "SN-10", 1_000, SerialStatus::WrittenOff);
    let lower = serial_item(0x50, phones.id, "a-1", 10, SerialStatus::InStock);
    let upper = serial_item(0x60, phones.id, "B-1", 20, SerialStatus::Cancelled);
    let on_laptop = serial_item(0x70, laptops.id, "SN-1", 9_100, SerialStatus::InStock);
    commit_serial_items(
        store,
        &[
            sn3.clone(),
            sn1.clone(),
            sn2.clone(),
            sn10.clone(),
            lower.clone(),
            upper.clone(),
            on_laptop.clone(),
        ],
    )
    .await;

    let wanted = |serials: &[&str]| {
        serials
            .iter()
            .map(|serial| (*serial).to_owned())
            .collect::<Vec<_>>()
    };
    let mut tx = begin(store).await;
    assert_eq!(
        tx.serial_items(phones.id, &wanted(&["SN-3", "ghost", "SN-1", "SN-3"]))
            .await,
        Ok(vec![sn3.clone(), sn1.clone()]),
        "in the order asked, any live status, unknown serials skipped, repeated ones once"
    );
    assert_eq!(
        tx.serial_items(phones.id, &wanted(&["SN-2", "SN-1", "B-1", "SN-10"]))
            .await,
        Ok(vec![sn2.clone(), sn1.clone(), sn10.clone()]),
        "the order of the input, not of the ids, cancelled items skipped"
    );
    assert_eq!(tx.serial_items(phones.id, &[]).await, Ok(Vec::new()));
    assert_eq!(
        tx.serial_items(laptops.id, &wanted(&["SN-1", "SN-2"]))
            .await,
        Ok(vec![on_laptop.clone()]),
        "only the items of the product"
    );
    assert_eq!(
        tx.serial_items(Uuid::from_u128(0x6057), &wanted(&["SN-1"]))
            .await,
        Ok(Vec::new())
    );
    assert_eq!(
        tx.serial_items(phones.id, &wanted(&["sn-1", "SN-1 "]))
            .await,
        Ok(Vec::new()),
        "serials match exactly"
    );
    assert_eq!(
        tx.lock_serial_items(&[on_laptop.id, sn3.id, sn1.id, sn3.id])
            .await,
        Ok(vec![sn1.clone(), sn3.clone(), on_laptop.clone()]),
        "by id, ascending, each once, of any product and status"
    );
    assert_eq!(tx.lock_serial_items(&[]).await, Ok(Vec::new()));
    assert_eq!(
        tx.lock_serial_items(&[sn1.id, Uuid::from_u128(0x6057)])
            .await,
        Err(StoreError::NotFound)
    );

    tx.set_serial_status(sn1.id, SerialStatus::Sold, None)
        .await
        .expect("set_serial_status");
    tx.set_serial_status(sn2.id, SerialStatus::Returned, Some(150))
        .await
        .expect("set_serial_status");
    assert_eq!(
        tx.set_serial_status(Uuid::from_u128(0x6057), SerialStatus::Sold, None)
            .await,
        Err(StoreError::NotFound)
    );
    let sold_sn1 = SerialItem {
        status: SerialStatus::Sold,
        ..sn1.clone()
    };
    let returned_sn2 = SerialItem {
        status: SerialStatus::Returned,
        cost: 150,
        ..sn2.clone()
    };
    assert_eq!(
        tx.serial_items(phones.id, &wanted(&["SN-1", "SN-2"])).await,
        Ok(vec![sold_sn1.clone(), returned_sn2.clone()]),
        "the status changes, and the cost only when one is given"
    );
    drop(tx);
    assert_eq!(
        store
            .serial_items_for_product(phones.id, Some(SerialStatus::Returned))
            .await,
        Ok(Vec::new()),
        "a dropped transaction changes nothing"
    );

    let mut tx = begin(store).await;
    assert!(
        matches!(
            tx.set_serial_status(sn1.id, SerialStatus::Sold, Some(-1))
                .await,
            Err(StoreError::Invalid(_))
        ),
        "a negative cost"
    );
    drop(tx);
    let mut tx = begin(store).await;
    for item in [&sold_sn1, &returned_sn2] {
        tx.set_serial_status(item.id, item.status, Some(item.cost))
            .await
            .expect("set_serial_status");
    }
    tx.commit().await.expect("commit");

    assert_eq!(
        store.serial_items_for_product(phones.id, None).await,
        Ok(vec![
            upper.clone(),
            sold_sn1.clone(),
            sn10.clone(),
            returned_sn2.clone(),
            sn3.clone(),
            lower.clone(),
        ]),
        "by serial, byte by byte: uppercase before lowercase, `SN-10` between `SN-1` and `SN-2`"
    );
    assert_eq!(
        store
            .serial_items_for_product(phones.id, Some(SerialStatus::Sold))
            .await,
        Ok(vec![sold_sn1, sn3])
    );
    for (status, expected) in [
        (SerialStatus::InStock, vec![lower]),
        (SerialStatus::Returned, vec![returned_sn2]),
        (SerialStatus::WrittenOff, vec![sn10]),
        (SerialStatus::Cancelled, vec![upper]),
    ] {
        assert_eq!(
            store
                .serial_items_for_product(phones.id, Some(status))
                .await,
            Ok(expected),
            "{status:?}"
        );
    }
    assert_eq!(
        store.serial_items_for_product(laptops.id, None).await,
        Ok(vec![on_laptop])
    );
    assert_eq!(
        store.serial_items_for_product(empty.id, None).await,
        Ok(Vec::new()),
        "a product without items"
    );
    assert_eq!(
        store
            .serial_items_for_product(Uuid::from_u128(0x6057), None)
            .await,
        Err(StoreError::NotFound),
        "no such product"
    );
}

async fn serial_movements_round_trip<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let phones = stocked_product(store, "PHONE", true).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    let sale = drafted(&owner, 2, OperationKind::Sale, date(2026, 12, 10));
    write_operation(store, &purchase, &[]).await;
    write_operation(store, &sale, &[]).await;
    let items = [
        serial_item(0x10, phones.id, "SN-1", 100, SerialStatus::InStock),
        serial_item(0x20, phones.id, "SN-2", 200, SerialStatus::InStock),
        serial_item(0x30, phones.id, "SN-3", 300, SerialStatus::InStock),
    ];
    commit_serial_items(store, &items).await;
    let moved = |item: &SerialItem, operation_id, line_no, direction| SerialMovement {
        serial_item_id: item.id,
        operation_id,
        line_no,
        direction,
        cost: item.cost,
    };
    let arrivals = [
        moved(&items[1], purchase.1.id, 1, Direction::In),
        moved(&items[2], purchase.1.id, 0, Direction::In),
        moved(&items[0], purchase.1.id, 1, Direction::In),
    ];
    let departure = moved(&items[0], sale.1.id, 0, Direction::Out);

    let mut tx = begin(store).await;
    tx.insert_serial_movements(&arrivals)
        .await
        .expect("insert_serial_movements");
    drop(tx);
    let mut tx = begin(store).await;
    assert_eq!(
        tx.serial_movements_for_operation(purchase.1.id).await,
        Ok(Vec::new()),
        "a dropped transaction writes nothing"
    );
    tx.insert_serial_movements(&arrivals)
        .await
        .expect("insert_serial_movements");
    tx.insert_serial_movements(std::slice::from_ref(&departure))
        .await
        .expect("insert_serial_movements");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.serial_movements_for_operation(purchase.1.id).await,
        Ok(vec![
            arrivals[1].clone(),
            arrivals[2].clone(),
            arrivals[0].clone()
        ]),
        "by line number and then serial item id"
    );
    assert_eq!(
        tx.serial_movements_for_operation(sale.1.id).await,
        Ok(vec![departure])
    );
    assert_eq!(
        tx.serial_movements_for_operation(Uuid::from_u128(0x6057))
            .await,
        Ok(Vec::new())
    );
}

async fn serial_stock_dates_follow_the_latest_active_arrival<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let phones = stocked_product(store, "PHONE", true).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    let sale = drafted(&owner, 2, OperationKind::Sale, date(2026, 12, 5));
    let comeback = drafted(&owner, 3, OperationKind::CustomerReturn, date(2026, 12, 20));
    let (entry, cancelled) = drafted(&owner, 4, OperationKind::CustomerReturn, date(2026, 12, 28));
    let cancelled = (
        entry,
        Operation {
            status: OperationStatus::Cancelled,
            ..cancelled
        },
    );
    let later_sale = drafted(&owner, 5, OperationKind::Sale, date(2026, 12, 31));
    for operation in [&purchase, &sale, &comeback, &cancelled, &later_sale] {
        write_operation(store, operation, &[]).await;
    }
    let items = [
        serial_item(0x10, phones.id, "SN-1", 100, SerialStatus::InStock),
        serial_item(0x20, phones.id, "SN-2", 200, SerialStatus::InStock),
        serial_item(0x30, phones.id, "SN-3", 300, SerialStatus::InStock),
    ];
    commit_serial_items(store, &items).await;
    let moved = |item: &SerialItem, operation: &Operation, direction| SerialMovement {
        serial_item_id: item.id,
        operation_id: operation.id,
        line_no: 0,
        direction,
        cost: item.cost,
    };
    let mut tx = begin(store).await;
    tx.insert_serial_movements(&[
        moved(&items[0], &purchase.1, Direction::In),
        moved(&items[1], &purchase.1, Direction::In),
        moved(&items[0], &sale.1, Direction::Out),
        moved(&items[0], &comeback.1, Direction::In),
        moved(&items[1], &cancelled.1, Direction::In),
        moved(&items[1], &later_sale.1, Direction::Out),
    ])
    .await
    .expect("insert_serial_movements");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.serial_stock_dates(&[
            items[1].id,
            items[0].id,
            items[2].id,
            Uuid::from_u128(0x6057)
        ])
        .await,
        Ok(BTreeMap::from([
            (items[0].id, date(2026, 12, 20)),
            (items[1].id, date(2026, 12, 1)),
        ])),
        "the latest `in` of an active operation; `out` movements, cancelled operations, items \
         without movements and unknown ids do not count"
    );
    assert_eq!(tx.serial_stock_dates(&[]).await, Ok(BTreeMap::new()));
}

async fn serial_stock_dates_count_later_cancellations<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let phones = stocked_product(store, "PHONE", true).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    write_operation(store, &purchase, &[]).await;
    let late = drafted(&owner, 2, OperationKind::Sale, date(2026, 12, 5));
    let same_day = drafted(&owner, 3, OperationKind::Sale, date(2026, 12, 6));
    let comeback = drafted(&owner, 4, OperationKind::CustomerReturn, date(2026, 12, 7));
    let active = drafted(&owner, 5, OperationKind::Sale, date(2026, 12, 8));
    for operation in [&late, &same_day, &comeback, &active] {
        write_operation(store, operation, &[]).await;
    }
    let items = [
        serial_item(0x10, phones.id, "SN-1", 100, SerialStatus::InStock),
        serial_item(0x20, phones.id, "SN-2", 200, SerialStatus::InStock),
        serial_item(0x30, phones.id, "SN-3", 300, SerialStatus::InStock),
        serial_item(0x40, phones.id, "SN-4", 400, SerialStatus::InStock),
    ];
    commit_serial_items(store, &items).await;
    let mut tx = begin(store).await;
    let mut rows: Vec<SerialMovement> = items
        .iter()
        .map(|item| serial_move(item.id, purchase.1.id, Direction::In, item.cost))
        .collect();
    rows.extend([
        serial_move(items[0].id, late.1.id, Direction::Out, 100),
        serial_move(items[1].id, same_day.1.id, Direction::Out, 200),
        serial_move(items[2].id, comeback.1.id, Direction::In, 300),
        serial_move(items[3].id, active.1.id, Direction::Out, 400),
    ]);
    tx.insert_serial_movements(&rows)
        .await
        .expect("insert_serial_movements");
    tx.commit().await.expect("commit");
    for (n, cancelled, on) in [
        (11, &late, date(2027, 1, 20)),
        (12, &same_day, date(2026, 12, 6)),
        (13, &comeback, date(2027, 1, 21)),
    ] {
        let tx = cancelling(store, &owner, n, cancelled, on).await;
        tx.commit().await.expect("commit");
    }

    let ids: Vec<Uuid> = items.iter().map(|item| item.id).collect();
    let mut tx = begin(store).await;
    assert_eq!(
        tx.serial_stock_dates(&ids).await,
        Ok(BTreeMap::from([
            (items[0].id, date(2027, 1, 20)),
            (items[1].id, date(2026, 12, 1)),
            (items[2].id, date(2026, 12, 1)),
            (items[3].id, date(2026, 12, 1)),
        ])),
        "the later cancellation of an `out` brings the unit back; one on the same day, the \
         cancellation of an `in` and an active `out` do not"
    );
}

async fn later_consumptions_follow_dates_and_cancellations<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let bolts = stocked_product(store, "BOLT", false).await;
    let nuts = stocked_product(store, "NUT", false).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    let late = drafted(&owner, 2, OperationKind::Sale, date(2026, 12, 5));
    let later = drafted(&owner, 3, OperationKind::Sale, date(2026, 12, 6));
    let same_day = drafted(&owner, 4, OperationKind::Sale, date(2026, 12, 7));
    let active = drafted(&owner, 5, OperationKind::Sale, date(2026, 12, 8));
    for operation in [&purchase, &late, &later, &same_day, &active] {
        write_operation(store, operation, &[]).await;
    }
    let on = date(2026, 12, 1);
    let open = layer(0x10, bolts.id, purchase.1.id, 0, on, 10_000, 5_000);
    let second = layer(0x20, bolts.id, purchase.1.id, 1, on, 4_000, 3_000);
    let empty = InventoryLayer {
        qty_remaining: Quantity::ZERO,
        cost_remaining: 0,
        ..layer(0x30, bolts.id, purchase.1.id, 2, on, 4_000, 3_000)
    };
    let retired = InventoryLayer {
        active: false,
        ..layer(0x40, bolts.id, purchase.1.id, 3, on, 4_000, 3_000)
    };
    let other = layer(0x50, nuts.id, purchase.1.id, 4, on, 4_000, 3_000);
    let layers = [&open, &second, &empty, &retired, &other].map(Clone::clone);
    commit_layers(store, &layers).await;
    let mut tx = begin(store).await;
    let mut rows: Vec<Consumption> = layers
        .iter()
        .map(|layer| consumption(late.1.id, layer.id, 1_000, 500))
        .collect();
    rows.extend([
        consumption(later.1.id, open.id, 2_000, 1_000),
        consumption(same_day.1.id, open.id, 3_000, 1_500),
        consumption(active.1.id, open.id, 4_000, 2_000),
    ]);
    tx.insert_consumptions(&rows)
        .await
        .expect("insert_consumptions");
    tx.commit().await.expect("commit");
    for (n, cancelled, on) in [
        (11, &late, date(2027, 1, 20)),
        (12, &later, date(2027, 1, 25)),
        (13, &same_day, date(2026, 12, 7)),
    ] {
        let tx = cancelling(store, &owner, n, cancelled, on).await;
        tx.commit().await.expect("commit");
    }

    let later_row = |layer: &InventoryLayer, used_on, back_on, quantity, cost| LaterConsumption {
        layer_id: layer.id,
        used_on,
        back_on,
        quantity: milli(quantity),
        cost,
    };
    let back = Some(date(2027, 1, 20));
    let first = later_row(&open, date(2026, 12, 5), back, 1_000, 500);
    let back = Some(date(2027, 1, 25));
    let last = later_row(&open, date(2026, 12, 6), back, 2_000, 1_000);
    let ahead = later_row(&open, date(2026, 12, 8), None, 4_000, 2_000);
    let beside = LaterConsumption {
        layer_id: second.id,
        ..first.clone()
    };
    let mut tx = begin(store).await;
    for (on, expected, why) in [
        (
            date(2026, 12, 7),
            vec![first.clone(), last.clone(), ahead, beside.clone()],
            "open layers of the product only; not the one cancelled on its own day",
        ),
        (
            date(2026, 12, 8),
            vec![first.clone(), last.clone(), beside.clone()],
            "an active operation dated on the day is not after it",
        ),
        (
            date(2027, 1, 19),
            vec![first, last.clone(), beside],
            "until the day before the cancellation",
        ),
        (
            date(2027, 1, 20),
            vec![last],
            "goods are back on the day of the cancellation",
        ),
        (date(2027, 1, 25), Vec::new(), "everything is back"),
        (NaiveDate::MAX, Vec::new(), "nothing is dated after it"),
    ] {
        assert_eq!(
            tx.later_consumptions(bolts.id, on).await,
            Ok(expected),
            "{on}: {why}"
        );
    }
}

async fn layer_last_moved_follows_uses_and_cancellations<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let bolts = stocked_product(store, "BOLT", false).await;
    let on = date(2026, 12, 1);
    let purchase = drafted(&owner, 1, OperationKind::Purchase, on);
    let undone = drafted(&owner, 2, OperationKind::Sale, date(2026, 12, 5));
    let active = drafted(&owner, 3, OperationKind::Sale, date(2026, 12, 6));
    let same_day = drafted(&owner, 4, OperationKind::Sale, date(2026, 12, 7));
    for operation in [&purchase, &undone, &active, &same_day] {
        write_operation(store, operation, &[]).await;
    }
    let unused = layer(0x10, bolts.id, purchase.1.id, 0, on, 4_000, 3_000);
    let used = layer(0x20, bolts.id, purchase.1.id, 1, on, 4_000, 3_000);
    let emptied = InventoryLayer {
        qty_remaining: Quantity::ZERO,
        cost_remaining: 0,
        ..layer(0x30, bolts.id, purchase.1.id, 2, on, 4_000, 3_000)
    };
    let brought_back = layer(0x40, bolts.id, purchase.1.id, 3, on, 4_000, 3_000);
    let never_left = layer(0x50, bolts.id, purchase.1.id, 4, on, 4_000, 3_000);
    let layers = [&unused, &used, &emptied, &brought_back, &never_left].map(Clone::clone);
    commit_layers(store, &layers).await;
    let mut tx = begin(store).await;
    tx.insert_consumptions(&[
        consumption(active.1.id, used.id, 1_000, 500),
        consumption(same_day.1.id, used.id, 1_000, 500),
        consumption(active.1.id, emptied.id, 4_000, 3_000),
        consumption(undone.1.id, brought_back.id, 1_000, 500),
        consumption(active.1.id, brought_back.id, 1_000, 500),
        consumption(same_day.1.id, never_left.id, 1_000, 500),
    ])
    .await
    .expect("insert_consumptions");
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.layer_last_moved(used.id).await,
        Ok(Some(date(2026, 12, 7))),
        "the latest use while none is cancelled"
    );
    drop(tx);
    for (n, cancelled, on) in [
        (11, &undone, date(2027, 1, 20)),
        (12, &same_day, date(2026, 12, 7)),
    ] {
        let tx = cancelling(store, &owner, n, cancelled, on).await;
        tx.commit().await.expect("commit");
    }

    let mut tx = begin(store).await;
    for (layer, expected, why) in [
        (unused.id, None, "nothing took from it"),
        (
            used.id,
            Some(date(2026, 12, 6)),
            "a use cancelled on its own day never counted",
        ),
        (emptied.id, Some(date(2026, 12, 6)), "a used-up layer"),
        (
            brought_back.id,
            Some(date(2027, 1, 20)),
            "the day a later cancellation brought goods back",
        ),
        (never_left.id, None, "only a use cancelled on its own day"),
        (Uuid::from_u128(0x6057), None, "an unknown layer"),
    ] {
        assert_eq!(tx.layer_last_moved(layer).await, Ok(expected), "{why}");
    }
}

async fn cost_changes_follow_open_goods_and_later_cancellations<S: Store>(store: &S) {
    let books = Corrected::new(store).await;
    let [first, second] = &books.layers;
    let on = first.date;
    let opening = first.operation_id;
    let emptied = InventoryLayer {
        qty_remaining: Quantity::ZERO,
        cost_remaining: 0,
        ..layer(0x40, books.product.id, opening, 2, on, 4_000, 3_000)
    };
    let retired = InventoryLayer {
        active: false,
        ..layer(0x50, books.product.id, opening, 3, on, 4_000, 3_000)
    };
    let nuts = stocked_product(store, "NUT", false).await;
    let other = layer(0x70, nuts.id, opening, 5, on, 4_000, 3_000);
    commit_layers(store, &[emptied.clone(), retired.clone(), other.clone()]).await;
    let phones = books.unit.product_id;
    let sold = serial_item(0x80, phones, "SN-2", 100, SerialStatus::Sold);
    commit_serial_items(store, std::slice::from_ref(&sold)).await;
    let correction = |n, on| drafted(&books.owner, n, OperationKind::CostCorrection, on);
    let undone = correction(3, date(2026, 12, 9));
    let same_day = correction(4, date(2026, 12, 12));
    let discount = drafted(
        &books.owner,
        5,
        OperationKind::PurchaseDiscount,
        date(2026, 12, 14),
    );
    for operation in [&undone, &same_day, &discount] {
        write_operation(store, operation, &[]).await;
    }

    let mut tx = begin(store).await;
    assert_eq!(
        tx.cost_changes(books.product.id).await,
        Ok(Vec::new()),
        "no adjustments yet"
    );
    let by = |operation: &(JournalEntry, Operation), target, amount| CostAdjustment {
        operation_id: operation.1.id,
        target,
        amount,
    };
    let of = |layer: &InventoryLayer| CostTarget::Layer(layer.id);
    let unit = CostTarget::SerialItem(books.unit.id);
    tx.insert_cost_adjustments(&[
        by(&books.correction, of(second), -100),
        by(&books.correction, of(first), -100),
        by(&undone, of(first), 50),
        by(&same_day, of(first), -100),
        by(&discount, of(first), 10),
        by(&books.correction, of(&emptied), -100),
        by(&books.correction, of(&retired), -100),
        by(&books.correction, of(&other), -100),
        by(&books.correction, unit, -1),
        by(&undone, unit, 1),
        by(&books.correction, CostTarget::SerialItem(sold.id), -1),
    ])
    .await
    .expect("insert_cost_adjustments");
    tx.commit().await.expect("commit");
    for (n, cancelled, on) in [
        (11, &undone, date(2027, 1, 20)),
        (12, &same_day, date(2026, 12, 12)),
    ] {
        let tx = cancelling(store, &books.owner, n, cancelled, on).await;
        tx.commit().await.expect("commit");
    }

    let row = |operation: &(JournalEntry, Operation), target, back_on, amount| CostChange {
        operation_id: operation.1.id,
        target,
        changed_on: operation.1.date,
        back_on,
        amount,
    };
    let back_on = Some(date(2027, 1, 20));
    let mut tx = begin(store).await;
    assert_eq!(
        tx.cost_changes(books.product.id).await,
        Ok(vec![
            row(&books.correction, of(first), None, -100),
            row(&books.correction, of(second), None, -100),
            row(&undone, of(first), back_on, 50),
            row(&discount, of(first), None, 10),
        ]),
        "open layers of the product; not a correction cancelled on its own day"
    );
    assert_eq!(
        tx.cost_changes(phones).await,
        Ok(vec![
            row(&books.correction, unit, None, -1),
            row(&undone, unit, back_on, 1),
        ]),
        "units in stock"
    );
}

async fn tx_serial_item_locks_serialize<S: Store>(store: &S) {
    init_owner(store).await;
    let phones = stocked_product(store, "PHONE", true).await;
    let unit = serial_item(0x10, phones.id, "SN-1", 100, SerialStatus::InStock);
    commit_serial_items(store, std::slice::from_ref(&unit)).await;
    let serials = vec!["SN-1".to_owned()];
    let (locked_tx, locked_rx) = futures::channel::oneshot::channel::<()>();

    // The holder reads the item through `serial_items`, signals, and holds on to it while it
    // reads it again. The changer starts only after the signal, so it must wait for the holder to
    // commit: without the row lock it would change the status in the middle of the holder's
    // transaction.
    let holder = async {
        let mut tx = begin(store).await;
        tx.lock_products(&[phones.id]).await.expect("lock_products");
        let first = tx
            .serial_items(phones.id, &serials)
            .await
            .expect("serial_items");
        assert_eq!(first[0].status, SerialStatus::InStock);
        locked_tx.send(()).expect("the changer is waiting");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let second = tx
            .serial_items(phones.id, &serials)
            .await
            .expect("serial_items again");
        assert_eq!(
            second[0].status,
            SerialStatus::InStock,
            "a serial item read by a transaction cannot change under it"
        );
        tx.commit().await.expect("commit");
    };
    let changer = async {
        locked_rx
            .await
            .expect("the holder signals once it holds the item");
        let mut tx = begin(store).await;
        tx.set_serial_status(unit.id, SerialStatus::Cancelled, None)
            .await
            .expect("set_serial_status");
        tx.commit().await.expect("commit");
    };
    tokio::join!(holder, changer);

    assert_eq!(
        store
            .serial_items_for_product(phones.id, Some(SerialStatus::Cancelled))
            .await
            .map(|items| items.len()),
        Ok(1),
        "the change is kept"
    );
}

async fn stock_sums_layers_and_serials<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    assert_eq!(store.stock().await, Ok(Vec::new()), "nothing in stock");
    let bolts = stocked_product(store, "BOLT", false).await;
    let nuts = stocked_product(store, "NUT", false).await;
    let washers = stocked_product(store, "WASHER", false).await;
    let idle = stocked_product(store, "IDLE", false).await;
    let phones = stocked_product(store, "PHONE", true).await;
    let laptops = stocked_product(store, "LAPTOP", true).await;
    let spare = stocked_product(store, "SPARE", true).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    write_operation(store, &purchase, &[]).await;
    let op = purchase.1.id;

    commit_layers(
        store,
        &[
            layer(0x10, bolts.id, op, 0, date(2026, 12, 1), 3_000, 3_000),
            layer(0x11, bolts.id, op, 1, date(2026, 12, 2), 1_500, 1_250),
            InventoryLayer {
                active: false,
                ..layer(0x12, bolts.id, op, 2, date(2026, 12, 3), 9_000, 9_000)
            },
            InventoryLayer {
                qty_remaining: Quantity::ZERO,
                cost_remaining: 0,
                ..layer(0x13, bolts.id, op, 3, date(2026, 12, 4), 2_000, 2_000)
            },
            layer(0x20, nuts.id, op, 4, date(2026, 12, 1), 125, 77),
            InventoryLayer {
                active: false,
                ..layer(0x30, washers.id, op, 5, date(2026, 12, 1), 4_000, 400)
            },
        ],
    )
    .await;
    let item = |id, product: &Product, serial: &str, cost, status| {
        serial_item(id, product.id, serial, cost, status)
    };
    commit_serial_items(
        store,
        &[
            item(0x40, &phones, "P-1", 100, SerialStatus::InStock),
            item(0x41, &phones, "P-2", 200, SerialStatus::InStock),
            item(0x42, &phones, "P-3", 300, SerialStatus::InStock),
            item(0x43, &phones, "P-4", 400, SerialStatus::Sold),
            item(0x44, &phones, "P-5", 500, SerialStatus::WrittenOff),
            item(0x45, &phones, "P-6", 600, SerialStatus::Cancelled),
            item(0x46, &phones, "P-7", 700, SerialStatus::Returned),
            item(0x50, &laptops, "L-1", 9_000, SerialStatus::Sold),
        ],
    )
    .await;

    let row = |product: &Product, on_hand_milli, value_base| StockRow {
        product_id: product.id,
        on_hand: milli(on_hand_milli),
        value_base,
    };
    let mut expected = vec![
        row(&bolts, 4_500, 4_250),
        row(&nuts, 125, 77),
        row(&washers, 0, 0),
        row(&phones, 3_000, 600),
        row(&laptops, 0, 0),
    ];
    expected.sort_by_key(|row| row.product_id);
    assert_eq!(
        store.stock().await,
        Ok(expected),
        "one row per product with layers or serial items, by product id; only active layers \
         and in-stock items count, and a serial unit is 1000 thousandths; {} and {} have no row",
        idle.id,
        spare.id
    );

    let mut tx = begin(store).await;
    tx.update_layer(Uuid::from_u128(0x10), milli(1_000), 1_000, true)
        .await
        .expect("update_layer");
    tx.set_serial_status(Uuid::from_u128(0x43), SerialStatus::InStock, None)
        .await
        .expect("set_serial_status");
    tx.commit().await.expect("commit");
    let after = store.stock().await.expect("stock");
    let find = |product: &Product| {
        after
            .iter()
            .find(|row| row.product_id == product.id)
            .copied()
    };
    assert_eq!(
        find(&bolts),
        Some(row(&bolts, 2_500, 2_250)),
        "stock follows the layers"
    );
    assert_eq!(
        find(&phones),
        Some(row(&phones, 4_000, 1_000)),
        "a unit back in stock counts again, at its cost"
    );
}

async fn stock_overflow_fails_loudly<S: Store>(
    store: &S,
    serial_tracked: bool,
    quantity_milli: i64,
    cost: i64,
) {
    let owner = init_owner(store).await;
    let product = stocked_product(store, "BIG", serial_tracked).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    write_operation(store, &purchase, &[]).await;
    if serial_tracked {
        commit_serial_items(
            store,
            &[
                serial_item(0x10, product.id, "A", cost, SerialStatus::InStock),
                serial_item(0x11, product.id, "B", cost, SerialStatus::InStock),
            ],
        )
        .await;
    } else {
        let big = |id, line_no| {
            layer(
                id,
                product.id,
                purchase.1.id,
                line_no,
                date(2026, 12, 1),
                quantity_milli,
                cost,
            )
        };
        commit_layers(store, &[big(0x10, 0), big(0x11, 1)]).await;
    }
    assert!(
        matches!(store.stock().await, Err(StoreError::Backend(_))),
        "a total that does not fit in an i64 must fail, not wrap"
    );
}

async fn stock_layer_cost_overflow_fails_loudly<S: Store>(store: &S) {
    stock_overflow_fails_loudly(store, false, 1_000, i64::MAX).await;
}

async fn stock_layer_quantity_overflow_fails_loudly<S: Store>(store: &S) {
    stock_overflow_fails_loudly(store, false, i64::MAX / 2 + 1, 1).await;
}

async fn stock_serial_cost_overflow_fails_loudly<S: Store>(store: &S) {
    stock_overflow_fails_loudly(store, true, 1_000, i64::MAX).await;
}

async fn concurrent_layer_consumption<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let product = stocked_product(store, "LAST", false).await;
    let purchase = drafted(&owner, 1, OperationKind::Purchase, date(2026, 12, 1));
    write_operation(store, &purchase, &[]).await;
    let last_unit = layer(
        0x10,
        product.id,
        purchase.1.id,
        0,
        date(2026, 12, 1),
        1_000,
        700,
    );
    commit_layers(store, std::slice::from_ref(&last_unit)).await;

    // `join!` starts both tasks in the same poll, so they race for the product lock. Each one
    // holds what it read for a while before writing: without the lock both would see the unit
    // and both would take it.
    let take_the_unit = || async {
        let mut tx = begin(store).await;
        tx.lock_products(&[product.id])
            .await
            .expect("lock_products");
        let layers = tx
            .open_layers(product.id, NaiveDate::MAX)
            .await
            .expect("open_layers");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        match layers.first() {
            Some(layer) if layer.qty_remaining >= milli(1_000) => {
                tx.update_layer(layer.id, Quantity::ZERO, 0, true)
                    .await
                    .expect("update_layer");
                tx.commit().await.expect("commit");
                true
            }
            _ => false,
        }
    };
    let (first, second) = tokio::join!(take_the_unit(), take_the_unit());
    assert_eq!(
        [first, second].iter().filter(|taken| **taken).count(),
        1,
        "exactly one task takes the last unit: the other must see it gone"
    );

    let mut tx = begin(store).await;
    assert_eq!(
        tx.layers_for_operation(purchase.1.id)
            .await
            .map(|layers| layers.iter().map(|l| l.qty_remaining).collect::<Vec<_>>()),
        Ok(vec![Quantity::ZERO]),
        "nothing is left"
    );
    assert_eq!(
        tx.open_layers(product.id, NaiveDate::MAX).await,
        Ok(Vec::new())
    );
}

fn fixed_asset(id: u128, operation_id: Uuid, name: &str, cost_base: i64) -> FixedAsset {
    FixedAsset {
        id: Uuid::from_u128(id),
        operation_id,
        name: name.to_owned(),
        category: AssetCategory::Computer,
        cost_base,
        annual_rate_bp: 3000,
        in_service_date: date(2027, 1, 10),
        depreciated_through: None,
        accumulated_base: 0,
        status: AssetStatus::Active,
        disposal_operation_id: None,
    }
}

async fn commit_fixed_assets<S: Store>(store: &S, assets: &[FixedAsset]) {
    let mut tx = begin(store).await;
    for asset in assets {
        tx.insert_fixed_asset(asset)
            .await
            .expect("insert_fixed_asset");
    }
    tx.commit().await.expect("commit");
}

async fn fixed_asset_round_trip<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    assert_eq!(store.list_fixed_assets().await, Ok(Vec::new()));
    let bought = drafted(&owner, 1, OperationKind::AssetPurchase, date(2027, 1, 10));
    let disposal = drafted(&owner, 2, OperationKind::AssetDisposal, date(2027, 4, 15));
    write_operation(store, &bought, &[]).await;
    write_operation(store, &disposal, &[]).await;
    let mut laptop = fixed_asset(0x30, bought.1.id, "Laptop", 2_000_000);
    let mut desk = fixed_asset(0x10, bought.1.id, "Escritorio", 500_000);
    desk.category = AssetCategory::Furniture;
    desk.annual_rate_bp = 1000;
    desk.in_service_date = date(2027, 2, 1);
    let mut truck = fixed_asset(0x20, bought.1.id, "Camioneta", 30_000_000);
    truck.category = AssetCategory::Vehicle;
    truck.annual_rate_bp = 10_000;
    truck.depreciated_through = Some(date(2027, 3, 31));
    truck.accumulated_base = 30_000_000;
    truck.status = AssetStatus::Disposed;
    truck.disposal_operation_id = Some(disposal.1.id);

    let mut tx = begin(store).await;
    tx.insert_fixed_asset(&laptop)
        .await
        .expect("insert_fixed_asset");
    drop(tx);
    assert_eq!(
        store.list_fixed_assets().await,
        Ok(Vec::new()),
        "a dropped transaction writes nothing"
    );
    commit_fixed_assets(store, &[laptop.clone(), desk.clone(), truck.clone()]).await;

    assert_eq!(
        store.list_fixed_assets().await,
        Ok(vec![desk.clone(), truck.clone(), laptop.clone()]),
        "by ascending id, every status"
    );
    let mut tx = begin(store).await;
    assert_eq!(tx.fixed_asset(laptop.id).await, Ok(laptop.clone()));
    assert_eq!(
        tx.fixed_asset(Uuid::from_u128(0x6057)).await,
        Err(StoreError::NotFound)
    );
    assert_eq!(
        tx.lock_fixed_assets(&[laptop.id, desk.id, laptop.id, truck.id])
            .await,
        Ok(vec![desk.clone(), truck.clone(), laptop.clone()]),
        "each id once, by ascending id"
    );
    assert_eq!(tx.lock_fixed_assets(&[]).await, Ok(Vec::new()));
    assert_eq!(
        tx.active_fixed_assets_for_update().await,
        Ok(vec![desk.clone(), laptop.clone()]),
        "only active assets, by ascending id"
    );
    tx.commit().await.expect("commit");

    let mut tx = begin(store).await;
    assert_eq!(
        tx.lock_fixed_assets(&[laptop.id, Uuid::from_u128(0x6057)])
            .await,
        Err(StoreError::NotFound),
        "an unknown id fails the whole call"
    );
    drop(tx);

    let mut tx = begin(store).await;
    tx.update_fixed_asset(
        laptop.id,
        Some(date(2027, 3, 31)),
        100_000,
        AssetStatus::Disposed,
        Some(disposal.1.id),
    )
    .await
    .expect("update_fixed_asset");
    drop(tx);
    assert_eq!(
        store.list_fixed_assets().await.map(|all| all[2].clone()),
        Ok(laptop.clone()),
        "a dropped update changes nothing"
    );
    let mut tx = begin(store).await;
    tx.update_fixed_asset(
        laptop.id,
        Some(date(2027, 3, 31)),
        100_000,
        AssetStatus::Disposed,
        Some(disposal.1.id),
    )
    .await
    .expect("update_fixed_asset");
    tx.update_fixed_asset(truck.id, None, 0, AssetStatus::Cancelled, None)
        .await
        .expect("update_fixed_asset clears the date and the disposal");
    tx.commit().await.expect("commit");
    laptop.depreciated_through = Some(date(2027, 3, 31));
    laptop.accumulated_base = 100_000;
    laptop.status = AssetStatus::Disposed;
    laptop.disposal_operation_id = Some(disposal.1.id);
    truck.depreciated_through = None;
    truck.accumulated_base = 0;
    truck.status = AssetStatus::Cancelled;
    truck.disposal_operation_id = None;
    assert_eq!(
        store.list_fixed_assets().await,
        Ok(vec![desk.clone(), truck.clone(), laptop.clone()])
    );
    let mut tx = begin(store).await;
    assert_eq!(
        tx.active_fixed_assets_for_update().await,
        Ok(vec![desk.clone()])
    );
    assert_eq!(
        tx.update_fixed_asset(Uuid::from_u128(0x6057), None, 0, AssetStatus::Active, None)
            .await,
        Err(StoreError::NotFound)
    );
}

async fn fixed_asset_writes_are_checked<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let bought = drafted(&owner, 1, OperationKind::AssetPurchase, date(2027, 1, 10));
    write_operation(store, &bought, &[]).await;
    let valid = fixed_asset(0x10, bought.1.id, "Laptop", 2_000_000);
    let broken: Vec<(&str, FixedAsset)> = vec![
        (
            "zero cost",
            FixedAsset {
                cost_base: 0,
                ..valid.clone()
            },
        ),
        (
            "negative cost",
            FixedAsset {
                cost_base: -1,
                ..valid.clone()
            },
        ),
        (
            "zero rate",
            FixedAsset {
                annual_rate_bp: 0,
                ..valid.clone()
            },
        ),
        (
            "rate above 100 %",
            FixedAsset {
                annual_rate_bp: 10_001,
                ..valid.clone()
            },
        ),
        (
            "rate beyond the column",
            FixedAsset {
                annual_rate_bp: u32::MAX,
                ..valid.clone()
            },
        ),
        (
            "negative accumulated",
            FixedAsset {
                accumulated_base: -1,
                ..valid.clone()
            },
        ),
        (
            "accumulated above cost",
            FixedAsset {
                accumulated_base: 2_000_001,
                ..valid.clone()
            },
        ),
    ];
    for (case, asset) in &broken {
        let mut tx = begin(store).await;
        assert!(
            matches!(
                tx.insert_fixed_asset(asset).await,
                Err(StoreError::Invalid(_))
            ),
            "{case}"
        );
    }
    let mut tx = begin(store).await;
    assert!(
        matches!(
            tx.insert_fixed_asset(&fixed_asset(0x20, op_id(99), "Ghost", 100))
                .await,
            Err(StoreError::Backend(_))
        ),
        "an unknown operation"
    );
    drop(tx);
    assert_eq!(store.list_fixed_assets().await, Ok(Vec::new()));

    commit_fixed_assets(store, std::slice::from_ref(&valid)).await;
    for accumulated in [-1, 2_000_001] {
        let mut tx = begin(store).await;
        assert!(
            matches!(
                tx.update_fixed_asset(valid.id, None, accumulated, AssetStatus::Active, None)
                    .await,
                Err(StoreError::Invalid(_))
            ),
            "accumulated {accumulated}"
        );
    }
    let mut tx = begin(store).await;
    assert!(
        matches!(
            tx.update_fixed_asset(valid.id, None, 0, AssetStatus::Disposed, Some(op_id(99)))
                .await,
            Err(StoreError::Backend(_))
        ),
        "an unknown disposal operation"
    );
    drop(tx);
    let mut tx = begin(store).await;
    tx.update_fixed_asset(
        valid.id,
        Some(date(2027, 12, 31)),
        2_000_000,
        AssetStatus::Active,
        None,
    )
    .await
    .expect("the whole cost can be depreciated");
    tx.commit().await.expect("commit");
    assert_eq!(
        store
            .list_fixed_assets()
            .await
            .map(|all| all[0].accumulated_base),
        Ok(2_000_000)
    );
}

async fn tx_fixed_asset_locks_serialize<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let bought = drafted(&owner, 1, OperationKind::AssetPurchase, date(2027, 1, 10));
    write_operation(store, &bought, &[]).await;
    let laptop = fixed_asset(0x10, bought.1.id, "Laptop", 2_000_000);
    let desk = fixed_asset(0x20, bought.1.id, "Escritorio", 500_000);
    commit_fixed_assets(store, &[laptop.clone(), desk.clone()]).await;

    // Each holder reads the asset through one lock method, signals, and holds on to it while it
    // reads it again. The changer starts only after the signal, so it must wait for the holder to
    // commit: without the row lock it would change the asset in the middle of the holder's
    // transaction.
    for (round, through_active) in [(1_i64, false), (2, true)] {
        let (locked_tx, locked_rx) = futures::channel::oneshot::channel::<()>();
        let holder = async {
            let mut tx = begin(store).await;
            let read = |assets: Vec<FixedAsset>| {
                assets
                    .into_iter()
                    .find(|asset| asset.id == laptop.id)
                    .expect("the laptop is read")
            };
            let first = if through_active {
                read(tx.active_fixed_assets_for_update().await.expect("lock"))
            } else {
                read(tx.lock_fixed_assets(&[laptop.id]).await.expect("lock"))
            };
            locked_tx.send(()).expect("the changer is waiting");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let second = read(tx.lock_fixed_assets(&[laptop.id]).await.expect("again"));
            assert_eq!(
                first.accumulated_base, second.accumulated_base,
                "a fixed asset locked by a transaction cannot change under it"
            );
            tx.commit().await.expect("commit");
        };
        let changer = async {
            locked_rx
                .await
                .expect("the holder signals once it holds the asset");
            let mut tx = begin(store).await;
            tx.update_fixed_asset(laptop.id, None, round * 1_000, AssetStatus::Active, None)
                .await
                .expect("update_fixed_asset");
            tx.commit().await.expect("commit");
        };
        tokio::join!(holder, changer);
        assert_eq!(
            store
                .list_fixed_assets()
                .await
                .map(|all| all[0].accumulated_base),
            Ok(round * 1_000),
            "the change is kept"
        );
    }
}

fn range(from: NaiveDate, to: NaiveDate) -> DateRange {
    DateRange::new(from, to).expect("from <= to")
}

fn january() -> DateRange {
    range(date(2027, 1, 1), date(2027, 1, 31))
}

fn february() -> DateRange {
    range(date(2027, 2, 1), date(2027, 2, 28))
}

/// Opens a snapshot. Callers drop it before their next call on `store`: with a single
/// connection, a store call made while a snapshot is open waits forever.
async fn snapshot<S: Store>(store: &S) -> Box<dyn ReportReader> {
    store
        .read_snapshot()
        .await
        .unwrap_or_else(|error| panic!("read_snapshot failed: {error}"))
}

async fn totals_in<S: Store>(store: &S, period: DateRange) -> Vec<AccountTotal> {
    let mut reader = snapshot(store).await;
    reader
        .account_totals(period)
        .await
        .unwrap_or_else(|error| panic!("account_totals({period:?}) failed: {error}"))
}

async fn lines_in<S: Store>(
    store: &S,
    period: DateRange,
    kinds: &[OperationKind],
) -> Vec<ReportLine> {
    let mut reader = snapshot(store).await;
    reader
        .report_lines(period, kinds)
        .await
        .unwrap_or_else(|error| panic!("report_lines({period:?}) failed: {error}"))
}

async fn cash_income_in<S: Store>(store: &S, period: DateRange) -> Vec<(NaiveDate, i64)> {
    let mut reader = snapshot(store).await;
    reader
        .cash_income(period)
        .await
        .unwrap_or_else(|error| panic!("cash_income({period:?}) failed: {error}"))
}

fn total(account: &AccountRef, category_id: Option<Uuid>, debit: i64, credit: i64) -> AccountTotal {
    AccountTotal {
        account: account.clone(),
        category_id,
        debit,
        credit,
    }
}

fn report_line(
    date: NaiveDate,
    operation: &Operation,
    sign: i8,
    line: &OperationLine,
) -> ReportLine {
    ReportLine {
        date,
        operation_id: operation.id,
        kind: operation.kind,
        sign,
        line: line.clone(),
    }
}

/// A cancellation of `cancelled` dated `on`, not yet written.
fn cancellation_of(
    owner: &User,
    n: u128,
    cancelled: &Operation,
    on: NaiveDate,
) -> (JournalEntry, Operation) {
    let (posted, mut operation) = drafted(owner, n, OperationKind::Cancellation, on);
    operation.cancels_id = Some(cancelled.id);
    (posted, operation)
}

async fn production_lines_keep_their_role<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let order = drafted(&owner, 1, OperationKind::Production, date(2027, 1, 10));
    let sale = drafted(&owner, 2, OperationKind::Sale, date(2027, 1, 11));
    let lines = vec![
        OperationLine {
            production_role: Some(ProductionRole::Output),
            cost_base: 700,
            ..plain_line(order.1.id, 0, 0)
        },
        OperationLine {
            production_role: Some(ProductionRole::Input),
            cost_base: 700,
            ..plain_line(order.1.id, 1, 0)
        },
    ];
    let sold = vec![OperationLine {
        source: Some((order.1.id, 0)),
        ..plain_line(sale.1.id, 0, 900)
    }];
    write_operation(store, &order, &lines).await;
    write_operation(store, &sale, &sold).await;

    let detail = store.operation_detail(order.1.id).await.expect("detail");
    assert_eq!(detail.operation.kind, OperationKind::Production);
    assert_eq!(detail.lines, lines, "operation_detail keeps each role");
    let mut tx = begin(store).await;
    assert_eq!(tx.operation_lines(order.1.id).await, Ok(lines.clone()));
    assert_eq!(
        tx.lines_sourced_from(order.1.id, OperationKind::Sale).await,
        Ok(sold),
        "a line of another kind has no role"
    );
    drop(tx);
    assert_eq!(
        lines_in(store, january(), &[OperationKind::Production]).await,
        lines
            .iter()
            .map(|line| report_line(date(2027, 1, 10), &order.1, 1, line))
            .collect::<Vec<_>>(),
        "report_lines keeps each role"
    );
}

/// Of two output lines, which the API never writes, the first one counts and the order is still
/// one row of the page.
async fn listed_orders_say_what_they_made<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let cake = store
        .create_product(new_product(None, "Cake", ProductKind::FinishedGood))
        .await
        .expect("create_product");
    let made = |operation_id, line_no, milli, cost_base| OperationLine {
        product_id: Some(cake.id),
        quantity: Some(Quantity::from_milli(milli)),
        production_role: Some(ProductionRole::Output),
        cost_base,
        ..plain_line(operation_id, line_no, 0)
    };
    let older = drafted(&owner, 1, OperationKind::Production, date(2027, 1, 10));
    let sale = drafted(&owner, 2, OperationKind::Sale, date(2027, 1, 10));
    let newer = drafted(&owner, 3, OperationKind::Production, date(2027, 1, 11));
    let used = OperationLine {
        production_role: Some(ProductionRole::Input),
        ..made(older.1.id, 0, 5_000, 700)
    };
    let older_lines = [
        used,
        made(older.1.id, 1, 2_500, 700),
        made(older.1.id, 2, 9_000, 1),
    ];
    write_operation(store, &older, &older_lines).await;
    let sold = OperationLine {
        production_role: None,
        ..made(sale.1.id, 0, 1_000, 280)
    };
    write_operation(store, &sale, &[sold]).await;
    write_operation(store, &newer, &[made(newer.1.id, 0, 1_000, 90)]).await;

    let row = |operation: &Operation, produced: Option<(i32, i64, i64)>| ListedOperation {
        operation: operation.clone(),
        produced: produced.map(|(line_no, milli, cost_base)| Produced {
            product_id: cake.id,
            name: format!("line {line_no}"),
            quantity: Quantity::from_milli(milli),
            unit: "pza".into(),
            cost_base,
        }),
    };
    let expected = vec![
        row(&newer.1, Some((0, 1_000, 90))),
        row(&sale.1, None),
        row(&older.1, Some((1, 2_500, 700))),
    ];
    assert_eq!(
        store.list_operations(OperationFilter::default()).await,
        Ok(expected.clone())
    );
    let last = OperationFilter {
        after: Some((sale.1.date, sale.1.id)),
        limit: 1,
        ..Default::default()
    };
    assert_eq!(
        store.list_operations(last).await,
        Ok(expected[2..].to_vec()),
        "a page of one order"
    );
}

async fn adjustment_kind_written<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let adjusted = drafted(
        &owner,
        1,
        OperationKind::InventoryAdjustment,
        date(2027, 1, 10),
    );
    let lines = vec![
        OperationLine {
            adjustment_kind: Some(AdjustmentKind::Shrinkage),
            ..plain_line(adjusted.1.id, 0, 0)
        },
        OperationLine {
            adjustment_kind: Some(AdjustmentKind::Count),
            ..plain_line(adjusted.1.id, 1, 500)
        },
        plain_line(adjusted.1.id, 2, 700),
    ];
    write_operation(store, &adjusted, &lines).await;

    assert_eq!(
        store
            .operation_detail(adjusted.1.id)
            .await
            .map(|detail| detail.lines),
        Ok(lines.clone()),
        "operation_detail keeps each line's adjustment kind"
    );
    let mut tx = begin(store).await;
    assert_eq!(
        tx.operation_lines(adjusted.1.id).await,
        Ok(lines.clone()),
        "operation_lines keeps each line's adjustment kind"
    );
    drop(tx);
    assert_eq!(
        lines_in(store, january(), &[OperationKind::InventoryAdjustment]).await,
        lines
            .iter()
            .map(|line| report_line(date(2027, 1, 10), &adjusted.1, 1, line))
            .collect::<Vec<_>>(),
        "report_lines keeps each line's adjustment kind"
    );
    for kind in AdjustmentKind::ALL {
        assert_eq!(AdjustmentKind::from_key(kind.key()), Some(*kind));
    }
    assert_eq!(AdjustmentKind::Shrinkage.key(), "shrinkage");
    assert_eq!(AdjustmentKind::Count.key(), "count");
}

async fn reports_account_totals_by_category_and_range<S: Store>(store: &S) {
    init_owner(store).await;
    let goods = store
        .create_category(new_category("Goods", CategoryLevel::Revenue))
        .await
        .expect("create_category")
        .id;
    let cash = AccountRef::Money(Uuid::from_u128(0xCA5B));
    let revenue = AccountRef::System(SystemAccount::Revenue);
    for (on, lines) in [
        (
            date(2026, 12, 31),
            vec![
                line(&cash, 700, 0, None),
                line(&revenue, 0, 700, Some(goods)),
            ],
        ),
        (
            date(2027, 1, 1),
            vec![
                line(&revenue, 200, 0, Some(goods)),
                line(&cash, 0, 200, None),
            ],
        ),
        (
            date(2027, 1, 31),
            vec![
                line(&cash, 1_000, 0, None),
                line(&revenue, 0, 1_000, Some(goods)),
            ],
        ),
        (
            date(2027, 1, 31),
            vec![line(&cash, 300, 0, None), line(&revenue, 0, 300, None)],
        ),
        (
            date(2027, 2, 1),
            vec![
                line(&cash, 500, 0, None),
                line(&revenue, 0, 500, Some(goods)),
            ],
        ),
    ] {
        post(store, &entry(on, "sale", lines)).await;
    }

    assert_eq!(
        totals_in(store, january()).await,
        vec![
            total(&cash, None, 1_300, 200),
            total(&revenue, None, 0, 300),
            total(&revenue, Some(goods), 200, 1_000),
        ],
        "January: both ends of the range are included, December and February are not"
    );
    assert_eq!(
        totals_in(store, range(date(2027, 1, 31), date(2027, 1, 31))).await,
        vec![
            total(&cash, None, 1_300, 0),
            total(&revenue, None, 0, 300),
            total(&revenue, Some(goods), 0, 1_000),
        ],
        "a single day"
    );
    assert_eq!(
        totals_in(store, february()).await,
        vec![
            total(&cash, None, 500, 0),
            total(&revenue, Some(goods), 0, 500),
        ],
        "February sees only 2027-02-01"
    );
    assert_eq!(
        totals_in(store, range(date(2027, 3, 1), date(2027, 3, 31))).await,
        Vec::new(),
        "a range without entries"
    );
    let mut reader = snapshot(store).await;
    assert_eq!(
        reader.account_balance(&cash, date(2027, 1, 31)).await,
        Ok(1_800)
    );
    assert_eq!(
        reader.account_balance(&cash, date(2027, 2, 1)).await,
        Ok(2_300)
    );
    assert_eq!(
        reader.account_balance(&revenue, date(2026, 12, 30)).await,
        Ok(0)
    );
}

async fn reports_lines_count_cancellations_on_their_date<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let sale = drafted(&owner, 1, OperationKind::Sale, date(2027, 1, 10));
    let sale_lines = vec![
        plain_line(sale.1.id, 0, 1_000),
        plain_line(sale.1.id, 1, 2_000),
    ];
    write_operation(store, &sale, &sale_lines).await;
    let purchase = drafted(&owner, 2, OperationKind::Purchase, date(2027, 1, 15));
    let purchase_lines = vec![plain_line(purchase.1.id, 0, 400)];
    write_operation(store, &purchase, &purchase_lines).await;
    let cancellation = cancellation_of(&owner, 3, &sale.1, date(2027, 2, 3));
    write_operation(store, &cancellation, &[]).await;

    let plus = |line: &OperationLine| report_line(date(2027, 1, 10), &sale.1, 1, line);
    let minus = |line: &OperationLine| report_line(date(2027, 2, 3), &sale.1, -1, line);
    assert_eq!(
        lines_in(store, january(), &[OperationKind::Sale]).await,
        sale_lines.iter().map(plus).collect::<Vec<_>>(),
        "January counts the sale on its date"
    );
    assert_eq!(
        lines_in(store, february(), &[OperationKind::Sale]).await,
        sale_lines.iter().map(minus).collect::<Vec<_>>(),
        "February takes it back on the cancellation's date"
    );
    assert_eq!(
        lines_in(
            store,
            range(date(2027, 1, 1), date(2027, 2, 28)),
            &[OperationKind::Sale]
        )
        .await,
        sale_lines
            .iter()
            .map(plus)
            .chain(sale_lines.iter().map(minus))
            .collect::<Vec<_>>(),
        "January to February has both"
    );
    assert_eq!(
        lines_in(
            store,
            january(),
            &[OperationKind::Purchase, OperationKind::Sale]
        )
        .await,
        sale_lines
            .iter()
            .map(plus)
            .chain(purchase_lines.iter().map(|line| report_line(
                date(2027, 1, 15),
                &purchase.1,
                1,
                line
            )))
            .collect::<Vec<_>>(),
        "several kinds, by date"
    );
    assert_eq!(
        lines_in(store, january(), &[]).await,
        Vec::new(),
        "no kinds, no lines"
    );
    assert_eq!(
        lines_in(store, february(), &[OperationKind::Cancellation]).await,
        Vec::new(),
        "a cancellation has no lines of its own"
    );
}

async fn reports_cancel_same_day_nets_zero<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let cash = money_account(store, "Caja", "MXN").await;
    let sale = drafted(&owner, 1, OperationKind::Sale, date(2027, 1, 10));
    let sale_lines = vec![
        plain_line(sale.1.id, 0, 1_000),
        plain_line(sale.1.id, 1, 2_000),
    ];
    let receivable = open_item(0x10, sale.1.id, OpenItemKind::Receivable, 3_480);
    let collected = SettlementRow {
        vat_base: 480,
        ..settlement(0x20, sale.1.id, receivable.id, 3_480)
    };
    let mut tx = begin(store).await;
    tx.post_journal_entry(&sale.0)
        .await
        .expect("post_journal_entry");
    tx.insert_operation(&sale.1)
        .await
        .expect("insert_operation");
    tx.insert_lines(&sale_lines).await.expect("insert_lines");
    tx.insert_open_item(&receivable)
        .await
        .expect("insert_open_item");
    tx.insert_settlements(&[collected])
        .await
        .expect("insert_settlements");
    tx.insert_money_movements(&[movement(0x30, sale.1.id, cash.id, 3_480, 3_480)])
        .await
        .expect("insert_money_movements");
    tx.commit().await.expect("commit");
    let cancellation = cancellation_of(&owner, 2, &sale.1, date(2027, 1, 10));
    write_operation(store, &cancellation, &[]).await;

    let lines = lines_in(store, january(), &[OperationKind::Sale]).await;
    let on = date(2027, 1, 10);
    assert_eq!(
        lines,
        vec![
            report_line(on, &sale.1, 1, &sale_lines[0]),
            report_line(on, &sale.1, -1, &sale_lines[0]),
            report_line(on, &sale.1, 1, &sale_lines[1]),
            report_line(on, &sale.1, -1, &sale_lines[1]),
        ],
        "both counts land on the same day"
    );
    assert_eq!(
        lines
            .iter()
            .map(|row| i64::from(row.sign) * row.line.subtotal_base)
            .sum::<i64>(),
        0,
        "and net to zero"
    );
    assert_eq!(
        cash_income_in(store, january()).await,
        Vec::new(),
        "a day whose cash income nets to zero is not listed"
    );
}

/// An operation with the open items, settlements and money movements written with it.
type CashWrite<'a> = (
    &'a (JournalEntry, Operation),
    Vec<OpenItem>,
    Vec<SettlementRow>,
    Vec<MoneyMovement>,
);

async fn reports_cash_income_excludes_vat_and_refunds<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let cash = money_account(store, "Caja", "MXN").await;
    let till = AccountRef::Money(cash.id);
    let vat_collected = AccountRef::System(SystemAccount::VatOutputCollected);
    let revenue = AccountRef::System(SystemAccount::Revenue);

    // A cash sale: its own settlement of its receivable brings in 11 600, 1 600 of it VAT.
    let cash_sale = drafted(&owner, 1, OperationKind::Sale, date(2027, 1, 5));
    let paid_at_once = open_item(0x10, cash_sale.1.id, OpenItemKind::Receivable, 11_600);
    // A sale on credit: nothing comes in until it is collected.
    let credit_sale = drafted(&owner, 2, OperationKind::Sale, date(2027, 1, 6));
    let on_credit = open_item(0x11, credit_sale.1.id, OpenItemKind::Receivable, 23_200);
    // A purchase on credit, paid later: money going out is not income.
    let purchase = drafted(&owner, 3, OperationKind::Purchase, date(2027, 1, 7));
    let payable = open_item(0x12, purchase.1.id, OpenItemKind::Payable, 5_800);
    let first_collection = drafted(&owner, 4, OperationKind::Collection, date(2027, 1, 20));
    let payment = drafted(&owner, 5, OperationKind::Payment, date(2027, 1, 20));
    let second_collection = drafted(&owner, 6, OperationKind::Collection, date(2027, 1, 28));
    // A refund of 2 320 that gives back 320 of VAT collected takes 2 000 of income back.
    let refund_entry = entry(
        date(2027, 1, 25),
        "customer_return 7",
        vec![
            line(&revenue, 2_000, 0, None),
            line(&vat_collected, 320, 0, None),
            line(&till, 0, 2_320, None),
        ],
    );
    let (_, mut refund) = drafted(&owner, 7, OperationKind::CustomerReturn, date(2027, 1, 25));
    refund.journal_entry_id = refund_entry.id;
    let discount_entry = entry(
        date(2027, 2, 2),
        "sale_discount 8",
        vec![
            line(&revenue, 1_000, 0, None),
            line(&vat_collected, 160, 0, None),
            line(&till, 0, 1_160, None),
        ],
    );
    let (_, mut discount) = drafted(&owner, 8, OperationKind::SaleDiscount, date(2027, 2, 2));
    discount.journal_entry_id = discount_entry.id;
    let expense = drafted(&owner, 9, OperationKind::Expense, date(2027, 1, 22));

    let writes: Vec<CashWrite> = vec![
        (
            &cash_sale,
            vec![paid_at_once.clone()],
            vec![SettlementRow {
                vat_base: 1_600,
                ..settlement(0x20, cash_sale.1.id, paid_at_once.id, 11_600)
            }],
            vec![movement(0x30, cash_sale.1.id, cash.id, 11_600, 11_600)],
        ),
        (
            &credit_sale,
            vec![on_credit.clone()],
            Vec::new(),
            Vec::new(),
        ),
        (&purchase, vec![payable.clone()], Vec::new(), Vec::new()),
        (
            &first_collection,
            Vec::new(),
            vec![SettlementRow {
                vat_base: 1_600,
                ..settlement(0x21, first_collection.1.id, on_credit.id, 11_600)
            }],
            vec![movement(
                0x31,
                first_collection.1.id,
                cash.id,
                11_600,
                11_600,
            )],
        ),
        (
            &payment,
            Vec::new(),
            vec![SettlementRow {
                vat_base: 800,
                ..settlement(0x22, payment.1.id, payable.id, 5_800)
            }],
            vec![movement(0x32, payment.1.id, cash.id, -5_800, -5_800)],
        ),
        (
            &second_collection,
            Vec::new(),
            vec![SettlementRow {
                vat_base: 1_600,
                ..settlement(0x23, second_collection.1.id, on_credit.id, 11_600)
            }],
            vec![movement(
                0x33,
                second_collection.1.id,
                cash.id,
                11_600,
                11_600,
            )],
        ),
        (
            &expense,
            Vec::new(),
            Vec::new(),
            vec![movement(0x34, expense.1.id, cash.id, -900, -900)],
        ),
    ];
    for (drafted, open_items, settlements, movements) in writes {
        let mut tx = begin(store).await;
        tx.post_journal_entry(&drafted.0)
            .await
            .expect("post_journal_entry");
        tx.insert_operation(&drafted.1)
            .await
            .expect("insert_operation");
        for item in &open_items {
            tx.insert_open_item(item).await.expect("insert_open_item");
        }
        tx.insert_settlements(&settlements)
            .await
            .expect("insert_settlements");
        tx.insert_money_movements(&movements)
            .await
            .expect("insert_money_movements");
        tx.commit().await.expect("commit");
    }
    for (posted, operation, paid_out) in [
        (
            &refund_entry,
            &refund,
            movement(0x35, refund.id, cash.id, -2_320, -2_320),
        ),
        (
            &discount_entry,
            &discount,
            movement(0x36, discount.id, cash.id, -1_160, -1_160),
        ),
    ] {
        let mut tx = begin(store).await;
        tx.post_journal_entry(posted)
            .await
            .expect("post_journal_entry");
        tx.insert_operation(operation)
            .await
            .expect("insert_operation");
        tx.insert_money_movements(&[paid_out])
            .await
            .expect("insert_money_movements");
        tx.commit().await.expect("commit");
    }
    let cancellation = cancellation_of(&owner, 10, &second_collection.1, date(2027, 2, 5));
    write_operation(store, &cancellation, &[]).await;

    assert_eq!(
        cash_income_in(store, january()).await,
        vec![
            (date(2027, 1, 5), 10_000),
            (date(2027, 1, 20), 10_000),
            (date(2027, 1, 25), -2_000),
            (date(2027, 1, 28), 10_000),
        ],
        "January: collected income without VAT, less the refund without its VAT"
    );
    assert_eq!(
        cash_income_in(store, february()).await,
        vec![(date(2027, 2, 2), -1_000), (date(2027, 2, 5), -10_000)],
        "February: the discount refund, and the cancelled collection taken back on its date"
    );
    assert_eq!(
        cash_income_in(store, range(date(2027, 1, 20), date(2027, 1, 20))).await,
        vec![(date(2027, 1, 20), 10_000)],
        "the payment of the same day is not income"
    );
}

/// An operation over its own entry, not yet written.
fn booked(
    owner: &User,
    n: u128,
    kind: OperationKind,
    on: NaiveDate,
    lines: Vec<JournalLine>,
) -> (JournalEntry, Operation) {
    let (_, mut operation) = drafted(owner, n, kind, on);
    let posted = entry(on, &format!("{} {n}", kind.key()), lines);
    operation.journal_entry_id = posted.id;
    (posted, operation)
}

/// A transaction that has posted the entry and written the operation, for the caller to write
/// the rest and commit.
async fn writing<S: Store>(store: &S, booked: &(JournalEntry, Operation)) -> Box<dyn StoreTx> {
    let mut tx = begin(store).await;
    tx.post_journal_entry(&booked.0)
        .await
        .expect("post_journal_entry");
    tx.insert_operation(&booked.1)
        .await
        .expect("insert_operation");
    tx
}

/// A transaction that has written a cancellation of `cancelled` dated `on`, whose entry reverses
/// the original's, and marked the original cancelled. The caller undoes the rest and commits.
async fn cancelling<S: Store>(
    store: &S,
    owner: &User,
    n: u128,
    cancelled: &(JournalEntry, Operation),
    on: NaiveDate,
) -> Box<dyn StoreTx> {
    let (_, mut operation) = drafted(owner, n, OperationKind::Cancellation, on);
    let reversal = cancelled.0.reversal(on);
    operation.cancels_id = Some(cancelled.1.id);
    operation.journal_entry_id = reversal.id;
    let mut tx = writing(store, &(reversal, operation)).await;
    tx.set_operation_status(cancelled.1.id, OperationStatus::Cancelled)
        .await
        .expect("set_operation_status");
    tx
}

fn serial_move(item: Uuid, operation_id: Uuid, direction: Direction, cost: i64) -> SerialMovement {
    SerialMovement {
        serial_item_id: item,
        operation_id,
        line_no: 1,
        direction,
        cost,
    }
}

fn consumption(operation_id: Uuid, layer_id: Uuid, quantity_milli: i64, cost: i64) -> Consumption {
    Consumption {
        operation_id,
        line_no: 0,
        layer_id,
        quantity: milli(quantity_milli),
        cost,
    }
}

async fn reports_stock_at_matches_inventory_ledger<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let goods = stocked_product(store, "GOODS", false).await;
    let phones = stocked_product(store, "PHONE", true).await;
    let inventory = AccountRef::System(SystemAccount::Inventory);
    let payable = AccountRef::System(SystemAccount::AccountsPayable);
    let cost_of_sales = AccountRef::System(SystemAccount::CostOfSales);
    let stock_in = |amount| {
        vec![
            line(&inventory, amount, 0, None),
            line(&payable, 0, amount, None),
        ]
    };
    let stock_out = |against: &AccountRef, amount| {
        vec![
            line(against, amount, 0, None),
            line(&inventory, 0, amount, None),
        ]
    };

    // 2027-01-05: 10 goods for 1 000, and two phones for 500 each.
    let first = booked(
        &owner,
        1,
        OperationKind::Purchase,
        date(2027, 1, 5),
        stock_in(2_000),
    );
    let first_layer = layer(
        0x100,
        goods.id,
        first.1.id,
        0,
        date(2027, 1, 5),
        10_000,
        1_000,
    );
    let one = serial_item(0x200, phones.id, "P-1", 500, SerialStatus::InStock);
    let two = serial_item(0x201, phones.id, "P-2", 500, SerialStatus::InStock);
    let mut tx = writing(store, &first).await;
    tx.insert_layer(&first_layer).await.expect("insert_layer");
    tx.insert_serial_item(&one)
        .await
        .expect("insert_serial_item");
    tx.insert_serial_item(&two)
        .await
        .expect("insert_serial_item");
    tx.insert_serial_movements(&[
        serial_move(one.id, first.1.id, Direction::In, 500),
        serial_move(two.id, first.1.id, Direction::In, 500),
    ])
    .await
    .expect("insert_serial_movements");
    tx.commit().await.expect("commit");

    // 2027-01-10: 10 more goods for 1 200.
    let second = booked(
        &owner,
        2,
        OperationKind::Purchase,
        date(2027, 1, 10),
        stock_in(1_200),
    );
    let second_layer = layer(
        0x101,
        goods.id,
        second.1.id,
        0,
        date(2027, 1, 10),
        10_000,
        1_200,
    );
    let mut tx = writing(store, &second).await;
    tx.insert_layer(&second_layer).await.expect("insert_layer");
    tx.commit().await.expect("commit");

    // 2027-01-15: a purchase discount takes 200 off the untouched second layer and 100 off the
    // second phone.
    let discount = booked(
        &owner,
        3,
        OperationKind::PurchaseDiscount,
        date(2027, 1, 15),
        stock_out(&payable, 300),
    );
    let mut tx = writing(store, &discount).await;
    tx.reprice_layer(second_layer.id, 1_000, 1_000)
        .await
        .expect("reprice_layer");
    tx.set_serial_status(two.id, SerialStatus::InStock, Some(400))
        .await
        .expect("set_serial_status");
    tx.insert_cost_adjustments(&[
        CostAdjustment {
            operation_id: discount.1.id,
            target: CostTarget::Layer(second_layer.id),
            amount: 200,
        },
        CostAdjustment {
            operation_id: discount.1.id,
            target: CostTarget::SerialItem(two.id),
            amount: 100,
        },
    ])
    .await
    .expect("insert_cost_adjustments");
    tx.commit().await.expect("commit");

    // 2027-01-20: a FIFO sale of 12 goods (all of the first layer, 2 of the second) and the
    // first phone.
    let sale = booked(
        &owner,
        4,
        OperationKind::Sale,
        date(2027, 1, 20),
        stock_out(&cost_of_sales, 1_700),
    );
    let mut tx = writing(store, &sale).await;
    tx.insert_consumptions(&[
        consumption(sale.1.id, first_layer.id, 10_000, 1_000),
        consumption(sale.1.id, second_layer.id, 2_000, 200),
    ])
    .await
    .expect("insert_consumptions");
    tx.update_layer(first_layer.id, milli(0), 0, true)
        .await
        .expect("update_layer");
    tx.update_layer(second_layer.id, milli(8_000), 800, true)
        .await
        .expect("update_layer");
    tx.set_serial_status(one.id, SerialStatus::Sold, None)
        .await
        .expect("set_serial_status");
    tx.insert_serial_movements(&[serial_move(one.id, sale.1.id, Direction::Out, 500)])
        .await
        .expect("insert_serial_movements");
    tx.commit().await.expect("commit");

    // 2027-02-03: 3 goods go back to the supplier.
    let supplier_return = booked(
        &owner,
        5,
        OperationKind::SupplierReturn,
        date(2027, 2, 3),
        stock_out(&payable, 300),
    );
    let mut tx = writing(store, &supplier_return).await;
    tx.insert_consumptions(&[consumption(
        supplier_return.1.id,
        second_layer.id,
        3_000,
        300,
    )])
    .await
    .expect("insert_consumptions");
    tx.update_layer(second_layer.id, milli(5_000), 500, true)
        .await
        .expect("update_layer");
    tx.commit().await.expect("commit");

    // 2027-02-08: a sale of 1 good and the second phone, cancelled on 2027-03-02.
    let cancelled_sale = booked(
        &owner,
        6,
        OperationKind::Sale,
        date(2027, 2, 8),
        stock_out(&cost_of_sales, 500),
    );
    let mut tx = writing(store, &cancelled_sale).await;
    tx.insert_consumptions(&[consumption(
        cancelled_sale.1.id,
        second_layer.id,
        1_000,
        100,
    )])
    .await
    .expect("insert_consumptions");
    tx.update_layer(second_layer.id, milli(4_000), 400, true)
        .await
        .expect("update_layer");
    tx.set_serial_status(two.id, SerialStatus::Sold, None)
        .await
        .expect("set_serial_status");
    tx.insert_serial_movements(&[serial_move(
        two.id,
        cancelled_sale.1.id,
        Direction::Out,
        400,
    )])
    .await
    .expect("insert_serial_movements");
    tx.commit().await.expect("commit");
    let mut tx = cancelling(store, &owner, 7, &cancelled_sale, date(2027, 3, 2)).await;
    tx.update_layer(second_layer.id, milli(5_000), 500, true)
        .await
        .expect("update_layer");
    tx.set_serial_status(two.id, SerialStatus::InStock, None)
        .await
        .expect("set_serial_status");
    tx.commit().await.expect("commit");

    let now = store.stock().await.expect("stock");
    let row = |product: &Product, on_hand_milli, value_base| StockRow {
        product_id: product.id,
        on_hand: milli(on_hand_milli),
        value_base,
    };
    let by_product = |mut rows: Vec<StockRow>| {
        rows.sort_by_key(|row| row.product_id);
        rows
    };
    let mut reader = snapshot(store).await;
    assert_eq!(
        reader.stock_at(date(2027, 1, 4)).await,
        Ok(Vec::new()),
        "nothing before the first purchase"
    );
    for (on, expected) in [
        (
            date(2027, 1, 12),
            vec![row(&goods, 20_000, 2_200), row(&phones, 2_000, 1_000)],
        ),
        (
            date(2027, 1, 17),
            vec![row(&goods, 20_000, 2_000), row(&phones, 2_000, 900)],
        ),
        (
            date(2027, 1, 31),
            vec![row(&goods, 8_000, 800), row(&phones, 1_000, 400)],
        ),
        (date(2027, 2, 10), vec![row(&goods, 4_000, 400)]),
        (
            date(2027, 3, 5),
            vec![row(&goods, 5_000, 500), row(&phones, 1_000, 400)],
        ),
    ] {
        let stock = reader
            .stock_at(on)
            .await
            .unwrap_or_else(|error| panic!("stock_at({on}) failed: {error}"));
        let ledger = reader
            .account_balance(&inventory, on)
            .await
            .unwrap_or_else(|error| panic!("account_balance({on}) failed: {error}"));
        assert_eq!(stock, by_product(expected), "the stock on {on}");
        assert_eq!(
            stock.iter().map(|row| row.value_base).sum::<i64>(),
            ledger,
            "the stock on {on} is worth what Inventory holds"
        );
    }
    assert_eq!(
        reader.stock_at(date(2027, 3, 5)).await,
        Ok(now),
        "after the last operation the stock is what is stored now"
    );
}

async fn reports_open_items_at_match_receivables_and_payables<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let customer = contact_named(store, "Cliente", ContactKind::Customer).await;
    let supplier = contact_named(store, "Proveedor", ContactKind::Supplier).await;
    let receivable = AccountRef::System(SystemAccount::AccountsReceivable);
    let payable = AccountRef::System(SystemAccount::AccountsPayable);
    let revenue = AccountRef::System(SystemAccount::Revenue);
    let inventory = AccountRef::System(SystemAccount::Inventory);
    let fx_gain = AccountRef::System(SystemAccount::FxGain);
    let cash = AccountRef::Money(Uuid::from_u128(0xCA5B));
    let pair = |debit: &AccountRef, credit: &AccountRef, amount| {
        vec![line(debit, amount, 0, None), line(credit, 0, amount, None)]
    };

    let sale = booked(
        &owner,
        1,
        OperationKind::Sale,
        date(2027, 1, 10),
        pair(&receivable, &revenue, 11_600),
    );
    let local = OpenItem {
        contact_id: Some(customer.id),
        due_date: Some(date(2027, 2, 9)),
        vat_pending_base: 1_600,
        ..open_item(0x10, sale.1.id, OpenItemKind::Receivable, 11_600)
    };
    let purchase = booked(
        &owner,
        2,
        OperationKind::Purchase,
        date(2027, 1, 12),
        pair(&inventory, &payable, 5_800),
    );
    let owed = OpenItem {
        contact_id: Some(supplier.id),
        ..open_item(0x11, purchase.1.id, OpenItemKind::Payable, 5_800)
    };
    let usd_sale = booked(
        &owner,
        3,
        OperationKind::Sale,
        date(2027, 1, 15),
        pair(&receivable, &revenue, 200_000),
    );
    let foreign = OpenItem {
        contact_id: Some(customer.id),
        currency: currency("USD"),
        outstanding_base: 200_000,
        ..open_item(0x12, usd_sale.1.id, OpenItemKind::Receivable, 10_000)
    };
    let second_purchase = booked(
        &owner,
        6,
        OperationKind::Purchase,
        date(2027, 2, 1),
        pair(&inventory, &payable, 1_000),
    );
    let paid_off = OpenItem {
        contact_id: Some(supplier.id),
        ..open_item(0x13, second_purchase.1.id, OpenItemKind::Payable, 1_000)
    };
    for (document, item) in [
        (&sale, &local),
        (&purchase, &owed),
        (&usd_sale, &foreign),
        (&second_purchase, &paid_off),
    ] {
        let mut tx = writing(store, document).await;
        tx.insert_open_item(item).await.expect("insert_open_item");
        tx.commit().await.expect("commit");
    }
    // A sale partly collected at once and a purchase in dollars, both cancelled in March after
    // January and February were closed: cancelling zeroes what their items show as outstanding,
    // yet on earlier dates they still count in full.
    let cash_sale = booked(
        &owner,
        12,
        OperationKind::Sale,
        date(2027, 1, 18),
        vec![
            line(&receivable, 2_320, 0, None),
            line(&revenue, 0, 2_320, None),
            line(&cash, 1_000, 0, None),
            line(&receivable, 0, 1_000, None),
        ],
    );
    let partly_paid = OpenItem {
        contact_id: Some(customer.id),
        vat_pending_base: 320,
        ..open_item(0x14, cash_sale.1.id, OpenItemKind::Receivable, 2_320)
    };
    let mut tx = writing(store, &cash_sale).await;
    tx.insert_open_item(&partly_paid)
        .await
        .expect("insert_open_item");
    tx.insert_settlements(&[SettlementRow {
        vat_base: 100,
        ..settlement(0x26, cash_sale.1.id, partly_paid.id, 1_000)
    }])
    .await
    .expect("insert_settlements");
    tx.update_open_item(partly_paid.id, 1_320, 1_320, 220, true)
        .await
        .expect("update_open_item");
    tx.commit().await.expect("commit");
    let usd_purchase = booked(
        &owner,
        13,
        OperationKind::Purchase,
        date(2027, 1, 22),
        pair(&inventory, &payable, 10_000),
    );
    let usd_owed = OpenItem {
        contact_id: Some(supplier.id),
        currency: currency("USD"),
        outstanding_base: 10_000,
        vat_pending_base: 1_600,
        ..open_item(0x15, usd_purchase.1.id, OpenItemKind::Payable, 500)
    };
    let mut tx = writing(store, &usd_purchase).await;
    tx.insert_open_item(&usd_owed)
        .await
        .expect("insert_open_item");
    tx.commit().await.expect("commit");

    let collection = |n, on, amount| {
        booked(
            &owner,
            n,
            OperationKind::Collection,
            on,
            pair(&cash, &receivable, amount),
        )
    };
    let payment = |n, on, amount| {
        booked(
            &owner,
            n,
            OperationKind::Payment,
            on,
            pair(&payable, &cash, amount),
        )
    };
    let first_collection = collection(4, date(2027, 1, 20), 3_000);
    let first_payment = payment(5, date(2027, 1, 25), 2_000);
    let full_payment = payment(7, date(2027, 2, 2), 1_000);
    let second_collection = collection(8, date(2027, 2, 5), 4_000);
    let third_collection = collection(9, date(2027, 2, 10), 1_000);
    let usd_collection = booked(
        &owner,
        10,
        OperationKind::Collection,
        date(2027, 2, 15),
        vec![
            line(&cash, 82_000, 0, None),
            line(&receivable, 0, 80_000, None),
            line(&fx_gain, 0, 2_000, None),
        ],
    );
    // Each settlement with its item's state after it: (outstanding, base, VAT pending).
    let settled: Vec<(&(JournalEntry, Operation), SettlementRow, ItemState)> = vec![
        (
            &first_collection,
            SettlementRow {
                vat_base: 400,
                ..settlement(0x20, first_collection.1.id, local.id, 3_000)
            },
            (8_600, 8_600, 1_200),
        ),
        (
            &first_payment,
            settlement(0x21, first_payment.1.id, owed.id, 2_000),
            (3_800, 3_800, 0),
        ),
        (
            &full_payment,
            settlement(0x22, full_payment.1.id, paid_off.id, 1_000),
            (0, 0, 0),
        ),
        (
            &second_collection,
            SettlementRow {
                vat_base: 500,
                ..settlement(0x23, second_collection.1.id, local.id, 4_000)
            },
            (4_600, 4_600, 700),
        ),
        (
            &third_collection,
            SettlementRow {
                vat_base: 100,
                ..settlement(0x24, third_collection.1.id, local.id, 1_000)
            },
            (3_600, 3_600, 600),
        ),
        (
            &usd_collection,
            SettlementRow {
                carrying_base: 80_000,
                paid_base: 82_000,
                ..settlement(0x25, usd_collection.1.id, foreign.id, 4_000)
            },
            (6_000, 120_000, 0),
        ),
    ];
    for (document, row, (outstanding, base, vat)) in settled {
        let mut tx = writing(store, document).await;
        tx.insert_settlements(std::slice::from_ref(&row))
            .await
            .expect("insert_settlements");
        tx.update_open_item(row.open_item_id, outstanding, base, vat, outstanding > 0)
            .await
            .expect("update_open_item");
        tx.commit().await.expect("commit");
    }
    // The third collection is cancelled in March, after February was reported.
    let mut tx = cancelling(store, &owner, 11, &third_collection, date(2027, 3, 3)).await;
    tx.update_open_item(local.id, 4_600, 4_600, 700, true)
        .await
        .expect("update_open_item");
    tx.commit().await.expect("commit");
    for (n, document, item) in [
        (14, &cash_sale, &partly_paid),
        (15, &usd_purchase, &usd_owed),
    ] {
        let mut tx = cancelling(store, &owner, n, document, date(2027, 3, 10)).await;
        tx.update_open_item(item.id, 0, 0, 0, false)
            .await
            .expect("update_open_item");
        tx.commit().await.expect("commit");
    }

    let at = |item: &OpenItem, document: &(JournalEntry, Operation), state: ItemState| {
        let contact = if item.kind == OpenItemKind::Receivable {
            "Cliente"
        } else {
            "Proveedor"
        };
        OpenItemAt {
            item: OpenItem {
                outstanding: state.0,
                outstanding_base: state.1,
                vat_pending_base: state.2,
                active: true,
                ..item.clone()
            },
            document_date: document.1.date,
            contact_name: Some(contact.to_owned()),
        }
    };
    let mut reader = snapshot(store).await;
    for (on, receivables, payables) in [
        (
            date(2027, 1, 11),
            vec![at(&local, &sale, (11_600, 11_600, 1_600))],
            Vec::new(),
        ),
        (
            date(2027, 1, 31),
            vec![
                at(&local, &sale, (8_600, 8_600, 1_200)),
                at(&foreign, &usd_sale, (10_000, 200_000, 0)),
                at(&partly_paid, &cash_sale, (1_320, 1_320, 220)),
            ],
            vec![
                at(&owed, &purchase, (3_800, 3_800, 0)),
                at(&usd_owed, &usd_purchase, (500, 10_000, 1_600)),
            ],
        ),
        (
            date(2027, 2, 28),
            vec![
                at(&local, &sale, (3_600, 3_600, 600)),
                at(&foreign, &usd_sale, (6_000, 120_000, 0)),
                at(&partly_paid, &cash_sale, (1_320, 1_320, 220)),
            ],
            vec![
                at(&owed, &purchase, (3_800, 3_800, 0)),
                at(&usd_owed, &usd_purchase, (500, 10_000, 1_600)),
            ],
        ),
        (
            date(2027, 3, 31),
            vec![
                at(&local, &sale, (4_600, 4_600, 700)),
                at(&foreign, &usd_sale, (6_000, 120_000, 0)),
            ],
            vec![at(&owed, &purchase, (3_800, 3_800, 0))],
        ),
    ] {
        let found_receivables = reader
            .open_items_at(OpenItemKind::Receivable, on)
            .await
            .unwrap_or_else(|error| panic!("open_items_at(receivable, {on}) failed: {error}"));
        let found_payables = reader
            .open_items_at(OpenItemKind::Payable, on)
            .await
            .unwrap_or_else(|error| panic!("open_items_at(payable, {on}) failed: {error}"));
        let receivable_balance = reader
            .account_balance(&receivable, on)
            .await
            .expect("account_balance");
        let payable_balance = reader
            .account_balance(&payable, on)
            .await
            .expect("account_balance");
        assert_eq!(found_receivables, receivables, "receivables on {on}");
        assert_eq!(found_payables, payables, "payables on {on}");
        assert_eq!(
            found_receivables
                .iter()
                .map(|row| row.item.outstanding_base)
                .sum::<i64>(),
            receivable_balance,
            "receivables on {on} add up to Accounts receivable"
        );
        assert_eq!(
            found_payables
                .iter()
                .map(|row| row.item.outstanding_base)
                .sum::<i64>(),
            -payable_balance,
            "payables on {on} add up to minus Accounts payable"
        );
    }
}

/// An open item's (outstanding, outstanding base, VAT pending base).
type ItemState = (i64, i64, i64);

async fn reports_money_balances_at<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let till = money_account(store, "Caja", "MXN").await;
    let bank = money_account(store, "Bank USD", "USD").await;
    let contribution = drafted(
        &owner,
        1,
        OperationKind::OwnerContribution,
        date(2027, 1, 5),
    );
    let deposit = drafted(
        &owner,
        2,
        OperationKind::OwnerContribution,
        date(2027, 1, 10),
    );
    let expense = drafted(&owner, 3, OperationKind::Expense, date(2027, 1, 20));
    let collection = drafted(&owner, 4, OperationKind::Collection, date(2027, 2, 1));
    let transfer = drafted(&owner, 6, OperationKind::Transfer, date(2027, 2, 20));
    for (operation, movements) in [
        (
            &contribution,
            vec![movement(0x30, contribution.1.id, till.id, 1_000, 1_000)],
        ),
        (
            &deposit,
            vec![movement(0x31, deposit.1.id, bank.id, 500, 10_000)],
        ),
        (
            &expense,
            vec![movement(0x32, expense.1.id, till.id, -300, -300)],
        ),
        (
            &collection,
            vec![movement(0x33, collection.1.id, till.id, 700, 700)],
        ),
        (
            &transfer,
            vec![
                movement(0x35, transfer.1.id, till.id, -200, -200),
                movement(0x36, transfer.1.id, bank.id, 10, 200),
            ],
        ),
    ] {
        let mut tx = writing(store, operation).await;
        tx.insert_money_movements(&movements)
            .await
            .expect("insert_money_movements");
        tx.commit().await.expect("commit");
    }
    // The collection is cancelled on 2027-02-15 with a negated copy of its movement.
    let mut tx = cancelling(store, &owner, 5, &collection, date(2027, 2, 15)).await;
    tx.insert_money_movements(&[movement(0x34, op_id(5), till.id, -700, -700)])
        .await
        .expect("insert_money_movements");
    tx.commit().await.expect("commit");

    let now = store
        .money_account_balances()
        .await
        .expect("money_account_balances");
    let mut reader = snapshot(store).await;
    for (on, expected) in [
        (date(2026, 12, 31), vec![(till.id, 0, 0), (bank.id, 0, 0)]),
        (
            date(2027, 1, 31),
            vec![(till.id, 700, 700), (bank.id, 500, 10_000)],
        ),
        (
            date(2027, 2, 10),
            vec![(till.id, 1_400, 1_400), (bank.id, 500, 10_000)],
        ),
        (
            date(2027, 2, 28),
            vec![(till.id, 500, 500), (bank.id, 510, 10_200)],
        ),
    ] {
        assert_eq!(
            reader.money_balances_at(on).await,
            Ok(expected),
            "balances on {on}"
        );
    }
    assert_eq!(
        reader.money_balances_at(date(2027, 2, 28)).await,
        Ok(now),
        "after the last operation the balances are the stored ones"
    );
    assert_eq!(
        reader.money_flows_in(january()).await,
        Ok(vec![(till.id, 1_000, 300), (bank.id, 500, 0)]),
        "January's flows"
    );
    assert_eq!(
        reader.money_flows_in(february()).await,
        Ok(vec![(till.id, 700, 900), (bank.id, 10, 0)]),
        "February: the cancelled collection comes in on its date and goes out on the \
         cancellation's"
    );
    assert_eq!(
        reader
            .money_flows_in(range(date(2027, 3, 1), date(2027, 3, 31)))
            .await,
        Ok(vec![(till.id, 0, 0), (bank.id, 0, 0)]),
        "a range without movements lists every account with nothing"
    );
}

async fn reports_movements_truncate<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let till = money_account(store, "Caja", "MXN").await;
    let mut operations = Vec::new();
    for (n, on, amounts) in [
        (1, date(2027, 1, 31), vec![5_000]),
        (2, date(2027, 2, 3), vec![-400]),
        (3, date(2027, 2, 1), vec![1_000, -250]),
        (4, date(2027, 2, 3), vec![300]),
        (5, date(2027, 2, 28), vec![-50]),
        (6, date(2027, 2, 14), vec![700]),
        (7, date(2027, 3, 1), vec![-9_000]),
    ] {
        let operation = drafted(&owner, n, OperationKind::Transfer, on);
        let movements: Vec<MoneyMovement> = amounts
            .iter()
            .enumerate()
            .map(|(index, amount)| {
                let id = n * 0x10 + u128::try_from(index).expect("a small index");
                movement(id, operation.1.id, till.id, *amount, *amount)
            })
            .collect();
        let mut tx = writing(store, &operation).await;
        tx.insert_money_movements(&movements)
            .await
            .expect("insert_money_movements");
        tx.commit().await.expect("commit");
        operations.push((operation.1, movements));
    }
    let row = |n: usize, index: usize| {
        let (operation, movements) = &operations[n - 1];
        MoneyMovementRow {
            date: operation.date,
            operation_id: operation.id,
            kind: operation.kind,
            memo: operation.memo.clone(),
            account_id: till.id,
            amount: movements[index].amount,
            amount_base: movements[index].amount_base,
        }
    };
    let february_rows = vec![
        row(3, 0),
        row(3, 1),
        row(2, 0),
        row(4, 0),
        row(6, 0),
        row(5, 0),
    ];

    let mut reader = snapshot(store).await;
    assert_eq!(
        reader.money_movements_in(february(), 4).await,
        Ok((february_rows[..4].to_vec(), true)),
        "the first four by date, operation id and movement id, and more were left out"
    );
    assert_eq!(
        reader.money_movements_in(february(), 6).await,
        Ok((february_rows.clone(), false)),
        "exactly the limit is not truncated"
    );
    assert_eq!(
        reader.money_movements_in(february(), 1_000).await,
        Ok((february_rows, false))
    );
    assert_eq!(
        reader.money_movements_in(february(), 0).await,
        Ok((Vec::new(), true))
    );
    let opening = reader
        .money_balances_at(date(2027, 1, 31))
        .await
        .expect("money_balances_at");
    let closing = reader
        .money_balances_at(date(2027, 2, 28))
        .await
        .expect("money_balances_at");
    let flows = reader
        .money_flows_in(february())
        .await
        .expect("money_flows_in");
    assert_eq!(opening, vec![(till.id, 5_000, 5_000)]);
    assert_eq!(flows, vec![(till.id, 2_000, 700)]);
    assert_eq!(
        opening[0].1 + flows[0].1 - flows[0].2,
        closing[0].1,
        "opening plus inflows less outflows is the closing balance, whatever the list shows"
    );
}

/// A month's depreciation of `asset`, as a period close posts it.
fn depreciation_of(
    owner: &User,
    n: u128,
    asset: &FixedAsset,
    month_end: NaiveDate,
    amount: i64,
) -> ((JournalEntry, Operation), OperationLine) {
    let mut posted = booked(
        owner,
        n,
        OperationKind::Depreciation,
        month_end,
        vec![
            line(
                &AccountRef::System(SystemAccount::Depreciation),
                amount,
                0,
                None,
            ),
            line(
                &AccountRef::System(SystemAccount::AccumulatedDepreciation),
                0,
                amount,
                None,
            ),
        ],
    );
    posted.1.related_id = Some(asset.operation_id);
    let line = OperationLine {
        fixed_asset_id: Some(asset.id),
        ..plain_line(posted.1.id, 0, amount)
    };
    (posted, line)
}

async fn reports_fixed_assets_at<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let fixed = AccountRef::System(SystemAccount::FixedAssets);
    let accumulated = AccountRef::System(SystemAccount::AccumulatedDepreciation);
    let payable = AccountRef::System(SystemAccount::AccountsPayable);

    let opening = booked(
        &owner,
        1,
        OperationKind::Opening,
        date(2027, 1, 1),
        vec![
            line(&fixed, 12_000, 0, None),
            line(&accumulated, 0, 2_000, None),
            line(
                &AccountRef::System(SystemAccount::OpeningBalanceEquity),
                0,
                10_000,
                None,
            ),
        ],
    );
    let desk = FixedAsset {
        category: AssetCategory::Furniture,
        annual_rate_bp: 1_000,
        in_service_date: date(2026, 6, 1),
        depreciated_through: Some(date(2027, 1, 31)),
        accumulated_base: 2_000,
        ..fixed_asset(0x501, opening.1.id, "Desk", 12_000)
    };
    let bought = |n, on, cost| {
        booked(
            &owner,
            n,
            OperationKind::AssetPurchase,
            on,
            vec![line(&fixed, cost, 0, None), line(&payable, 0, cost, None)],
        )
    };
    let purchase = bought(2, date(2027, 1, 10), 36_000);
    let laptop = fixed_asset(0x500, purchase.1.id, "Laptop", 36_000);
    let cancelled_purchase = bought(3, date(2027, 2, 1), 6_000);
    let chair = FixedAsset {
        in_service_date: date(2027, 2, 1),
        ..fixed_asset(0x502, cancelled_purchase.1.id, "Chair", 6_000)
    };
    for (document, asset) in [
        (&opening, &desk),
        (&purchase, &laptop),
        (&cancelled_purchase, &chair),
    ] {
        let mut tx = writing(store, document).await;
        tx.insert_fixed_asset(asset)
            .await
            .expect("insert_fixed_asset");
        tx.commit().await.expect("commit");
    }
    let mut tx = cancelling(store, &owner, 4, &cancelled_purchase, date(2027, 2, 20)).await;
    tx.update_fixed_asset(chair.id, None, 0, AssetStatus::Cancelled, None)
        .await
        .expect("update_fixed_asset");
    tx.commit().await.expect("commit");

    // The February and March closes depreciate both assets.
    for (n, asset, month_end, amount, accumulated_after) in [
        (5, &laptop, date(2027, 2, 28), 900, 900),
        (6, &desk, date(2027, 2, 28), 100, 2_100),
        (7, &laptop, date(2027, 3, 31), 900, 1_800),
        (8, &desk, date(2027, 3, 31), 100, 2_200),
    ] {
        let (posted, posted_line) = depreciation_of(&owner, n, asset, month_end, amount);
        let mut tx = writing(store, &posted).await;
        tx.insert_lines(&[posted_line]).await.expect("insert_lines");
        tx.update_fixed_asset(
            asset.id,
            Some(month_end),
            accumulated_after,
            AssetStatus::Active,
            None,
        )
        .await
        .expect("update_fixed_asset");
        tx.commit().await.expect("commit");
    }
    // The laptop is disposed of on 2027-04-15, at a loss.
    let mut disposal = booked(
        &owner,
        9,
        OperationKind::AssetDisposal,
        date(2027, 4, 15),
        vec![
            line(&accumulated, 1_800, 0, None),
            line(
                &AccountRef::System(SystemAccount::OtherExpenses),
                34_200,
                0,
                None,
            ),
            line(&fixed, 0, 36_000, None),
        ],
    );
    disposal.1.related_id = Some(purchase.1.id);
    let mut tx = writing(store, &disposal).await;
    tx.insert_lines(&[OperationLine {
        fixed_asset_id: Some(laptop.id),
        ..plain_line(disposal.1.id, 0, 0)
    }])
    .await
    .expect("insert_lines");
    tx.update_fixed_asset(
        laptop.id,
        Some(date(2027, 3, 31)),
        1_800,
        AssetStatus::Disposed,
        Some(disposal.1.id),
    )
    .await
    .expect("update_fixed_asset");
    tx.commit().await.expect("commit");

    let stored: BTreeMap<Uuid, FixedAsset> = store
        .list_fixed_assets()
        .await
        .expect("list_fixed_assets")
        .into_iter()
        .map(|asset| (asset.id, asset))
        .collect();
    let at = |asset: &FixedAsset,
              acquired_on: NaiveDate,
              accumulated_at: i64,
              through: Option<NaiveDate>,
              disposed_on: Option<NaiveDate>| FixedAssetAt {
        asset: stored[&asset.id].clone(),
        acquired_on,
        accumulated_at,
        depreciated_through_at: through,
        disposed_on,
    };
    let (jan1, jan10, feb1) = (date(2027, 1, 1), date(2027, 1, 10), date(2027, 2, 1));
    let (jan31, feb28, mar31) = (date(2027, 1, 31), date(2027, 2, 28), date(2027, 3, 31));
    let mut reader = snapshot(store).await;
    for (on, expected) in [
        (date(2026, 12, 31), Vec::new()),
        (
            date(2027, 1, 5),
            vec![at(&desk, jan1, 2_000, Some(jan31), None)],
        ),
        (
            date(2027, 2, 10),
            vec![
                at(&laptop, jan10, 0, None, None),
                at(&desk, jan1, 2_000, Some(jan31), None),
                at(&chair, feb1, 0, None, None),
            ],
        ),
        (
            feb28,
            vec![
                at(&laptop, jan10, 900, Some(feb28), None),
                at(&desk, jan1, 2_100, Some(feb28), None),
            ],
        ),
        (
            date(2027, 4, 14),
            vec![
                at(&laptop, jan10, 1_800, Some(mar31), None),
                at(&desk, jan1, 2_200, Some(mar31), None),
            ],
        ),
        (
            date(2027, 4, 30),
            vec![
                at(&laptop, jan10, 1_800, Some(mar31), Some(date(2027, 4, 15))),
                at(&desk, jan1, 2_200, Some(mar31), None),
            ],
        ),
    ] {
        let found = reader
            .fixed_assets_at(on)
            .await
            .unwrap_or_else(|error| panic!("fixed_assets_at({on}) failed: {error}"));
        let fixed_balance = reader
            .account_balance(&fixed, on)
            .await
            .expect("account_balance");
        let accumulated_balance = reader
            .account_balance(&accumulated, on)
            .await
            .expect("account_balance");
        let in_use: Vec<&FixedAssetAt> = found
            .iter()
            .filter(|row| row.disposed_on.is_none())
            .collect();
        assert_eq!(found, expected, "fixed assets on {on}");
        assert_eq!(
            in_use.iter().map(|row| row.asset.cost_base).sum::<i64>(),
            fixed_balance,
            "the assets in use on {on} cost what Fixed assets holds"
        );
        assert_eq!(
            in_use.iter().map(|row| row.accumulated_at).sum::<i64>(),
            -accumulated_balance,
            "their depreciation on {on} is what Accumulated depreciation holds"
        );
    }
}

/// The snapshot is fixed by its first read: a write committed afterwards, through another
/// connection, is not seen until a new snapshot is opened.
async fn reports_snapshot_ignores_later_writes<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let cash = AccountRef::Money(Uuid::from_u128(0xC0FFEE));
    let first = drafted(&owner, 1, OperationKind::Sale, date(2027, 1, 10));
    let first_lines = vec![plain_line(first.1.id, 0, 100)];
    write_operation(store, &first, &first_lines).await;
    let before_totals = vec![
        total(&cash, None, 100, 0),
        total(&AccountRef::System(SystemAccount::Revenue), None, 0, 100),
    ];
    let before_lines = vec![report_line(date(2027, 1, 10), &first.1, 1, &first_lines[0])];

    let mut reader = snapshot(store).await;
    assert_eq!(
        reader.account_totals(january()).await,
        Ok(before_totals.clone())
    );

    let second = drafted(&owner, 2, OperationKind::Sale, date(2027, 1, 11));
    write_operation(store, &second, &[plain_line(second.1.id, 0, 100)]).await;

    assert_eq!(
        reader.account_totals(january()).await,
        Ok(before_totals.clone()),
        "the open snapshot does not see the committed write"
    );
    assert_eq!(
        reader.report_lines(january(), &[OperationKind::Sale]).await,
        Ok(before_lines),
        "nor do its other reads"
    );
    assert_eq!(
        reader.account_balance(&cash, date(2027, 1, 31)).await,
        Ok(100)
    );
    drop(reader);

    assert_eq!(
        totals_in(store, january()).await,
        vec![
            total(&cash, None, 200, 0),
            total(&AccountRef::System(SystemAccount::Revenue), None, 0, 200),
        ],
        "a new snapshot sees it"
    );
}

fn recipe_line(input: &Product, milli: i64, unit: &str) -> RecipeLine {
    RecipeLine {
        line_no: 7,
        input_product_id: input.id,
        quantity: Quantity::from_milli(milli),
        unit: unit.to_owned(),
    }
}

fn new_recipe(product: &Product, user: &User, lines: Vec<RecipeLine>) -> NewRecipe {
    NewRecipe {
        product_id: product.id,
        yield_qty: Quantity::from_milli(2000),
        notes: "Hornear 40 min".to_owned(),
        lines,
        updated_by: user.id,
    }
}

/// What `put_recipe` must store for `recipe`: the same, with the lines numbered by position.
fn stored_recipe(recipe: &NewRecipe, updated_at: DateTime<Utc>) -> Recipe {
    Recipe {
        product_id: recipe.product_id,
        yield_qty: recipe.yield_qty,
        notes: recipe.notes.clone(),
        lines: (0..)
            .zip(recipe.lines.clone())
            .map(|(line_no, line)| RecipeLine { line_no, ..line })
            .collect(),
        updated_at,
        updated_by: recipe.updated_by,
    }
}

async fn recipe_product<S: Store>(store: &S, name: &str, kind: ProductKind) -> Product {
    store
        .create_product(new_product(None, name, kind))
        .await
        .expect("create_product")
}

async fn put<S: Store>(store: &S, recipe: &NewRecipe) -> Recipe {
    store
        .put_recipe(recipe.clone())
        .await
        .unwrap_or_else(|error| panic!("put_recipe failed: {error}"))
}

async fn put_then_read_recipe<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let cake = recipe_product(store, "Pastel", ProductKind::FinishedGood).await;
    let flour = recipe_product(store, "Harina", ProductKind::RawMaterial).await;
    let egg = recipe_product(store, "Huevo", ProductKind::RawMaterial).await;
    let recipe = new_recipe(
        &cake,
        &owner,
        vec![
            recipe_line(&flour, 500, "kg"),
            recipe_line(&egg, 6000, "pza"),
        ],
    );

    let before = Utc::now().timestamp();
    let saved = put(store, &recipe).await;
    assert!(
        (before..=Utc::now().timestamp()).contains(&saved.updated_at.timestamp()),
        "updated_at is now"
    );
    assert_eq!(saved, stored_recipe(&recipe, saved.updated_at));
    assert_eq!(store.recipe(cake.id).await, Ok(saved));
    assert_eq!(
        store.recipe(flour.id).await,
        Err(StoreError::NotFound),
        "a product without a recipe"
    );
}

async fn put_replaces_the_lines<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let editor = add_user(store, "editor", Role::Bookkeeper).await;
    let cake = recipe_product(store, "Pastel", ProductKind::FinishedGood).await;
    let bread = recipe_product(store, "Pan", ProductKind::FinishedGood).await;
    let flour = recipe_product(store, "Harina", ProductKind::RawMaterial).await;
    let egg = recipe_product(store, "Huevo", ProductKind::RawMaterial).await;
    let milk = recipe_product(store, "Leche", ProductKind::RawMaterial).await;
    let three = vec![
        recipe_line(&flour, 500, "kg"),
        recipe_line(&egg, 6000, "pza"),
        recipe_line(&milk, 250, "L"),
    ];
    put(store, &new_recipe(&cake, &owner, three.clone())).await;
    let other = put(store, &new_recipe(&bread, &owner, three)).await;

    let changed = NewRecipe {
        yield_qty: Quantity::from_milli(1000),
        notes: String::new(),
        ..new_recipe(&cake, &editor, vec![recipe_line(&milk, 750, "L")])
    };
    let saved = put(store, &changed).await;
    assert_eq!(saved.lines.len(), 1);
    assert_eq!(saved.lines[0].line_no, 0);
    assert_eq!(saved, stored_recipe(&changed, saved.updated_at));
    assert_eq!(store.recipe(cake.id).await, Ok(saved));
    assert_eq!(
        store.recipe(bread.id).await,
        Ok(other),
        "another product's recipe is untouched"
    );
}

async fn recipe_of_unknown_product_is_invalid<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let cake = recipe_product(store, "Pastel", ProductKind::FinishedGood).await;
    let flour = recipe_product(store, "Harina", ProductKind::RawMaterial).await;
    let good = new_recipe(
        &cake,
        &owner,
        vec![recipe_line(&flour, 900, "kg"), recipe_line(&flour, 1, "kg")],
    );
    let kept = put(store, &good).await;

    let ghost = Uuid::from_u128(0x6057);
    let changed = NewRecipe {
        notes: "changed".to_owned(),
        ..good
    };
    let mut ghost_input = changed.clone();
    ghost_input.lines[1].input_product_id = ghost;
    let mut zero_input = changed.clone();
    zero_input.lines[1].quantity = Quantity::ZERO;
    let ghost_product = NewRecipe {
        product_id: ghost,
        ..changed.clone()
    };
    let ghost_user = NewRecipe {
        updated_by: ghost,
        ..changed.clone()
    };
    let zero_yield = NewRecipe {
        yield_qty: Quantity::ZERO,
        ..changed
    };
    for (what, broken) in [
        ("unknown product", ghost_product),
        ("unknown input product", ghost_input),
        ("unknown user", ghost_user),
        ("zero input quantity", zero_input),
        ("zero yield", zero_yield),
    ] {
        let outcome = store.put_recipe(broken).await;
        assert!(
            matches!(outcome, Err(StoreError::Invalid(_))),
            "{what}: {outcome:?}"
        );
        assert_eq!(
            store.list_recipes().await,
            Ok(vec![kept.clone()]),
            "{what}: nothing is written"
        );
    }
}

async fn delete_recipe_then_not_found<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let cake = recipe_product(store, "Pastel", ProductKind::FinishedGood).await;
    let bread = recipe_product(store, "Pan", ProductKind::FinishedGood).await;
    let flour = recipe_product(store, "Harina", ProductKind::RawMaterial).await;
    let lines = vec![recipe_line(&flour, 500, "kg")];
    let recipe = new_recipe(&cake, &owner, lines.clone());
    put(store, &recipe).await;
    let other = put(store, &new_recipe(&bread, &owner, lines)).await;

    assert_eq!(store.delete_recipe(cake.id).await, Ok(()));
    assert_eq!(store.recipe(cake.id).await, Err(StoreError::NotFound));
    assert_eq!(
        store.delete_recipe(cake.id).await,
        Err(StoreError::NotFound)
    );
    assert_eq!(
        store.delete_recipe(Uuid::from_u128(0x6057)).await,
        Err(StoreError::NotFound),
        "an unknown product"
    );
    assert_eq!(store.list_recipes().await, Ok(vec![other]));
    put(store, &recipe).await;
}

async fn list_recipes_by_product_name<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    assert_eq!(store.list_recipes().await, Ok(Vec::new()));
    let flour = recipe_product(store, "Harina", ProductKind::RawMaterial).await;
    let egg = recipe_product(store, "Huevo", ProductKind::RawMaterial).await;
    let mut saved = Vec::new();
    for name in ["Rosca", "bolillo", "Concha"] {
        let product = recipe_product(store, name, ProductKind::FinishedGood).await;
        let lines = vec![
            recipe_line(&egg, 1000, "pza"),
            recipe_line(&flour, 300, "kg"),
        ];
        saved.push(put(store, &new_recipe(&product, &owner, lines)).await);
    }
    saved.rotate_left(1);
    assert_eq!(
        store.list_recipes().await,
        Ok(saved),
        "bolillo, Concha, Rosca: upper/lower case does not count"
    );
}

async fn tx_reads_the_recipe<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let cake = recipe_product(store, "Pastel", ProductKind::FinishedGood).await;
    let flour = recipe_product(store, "Harina", ProductKind::RawMaterial).await;
    let first = put(
        store,
        &new_recipe(&cake, &owner, vec![recipe_line(&flour, 500, "kg")]),
    )
    .await;
    let changed = new_recipe(&cake, &owner, vec![recipe_line(&flour, 800, "kg")]);
    let (locked_tx, locked_rx) = futures::channel::oneshot::channel::<()>();

    // As in `tx_product_locks_serialize`: the writer starts once the product is locked, and must
    // wait for the holder.
    let holder = async {
        let mut tx = begin(store).await;
        tx.lock_products(&[cake.id]).await.expect("lock_products");
        assert_eq!(tx.recipe(cake.id).await, Ok(Some(first.clone())));
        assert_eq!(tx.recipe(flour.id).await, Ok(None));
        locked_tx.send(()).expect("the writer is waiting");
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        assert_eq!(
            tx.recipe(cake.id).await,
            Ok(Some(first.clone())),
            "the recipe of a locked product cannot change"
        );
        tx.commit().await.expect("commit");
    };
    let writer = async {
        locked_rx.await.expect("the holder signals");
        put(store, &changed).await
    };
    let ((), saved) = tokio::join!(holder, writer);
    let mut tx = begin(store).await;
    assert_eq!(tx.recipe(cake.id).await, Ok(Some(saved)));
}

/// Recipe writes that overlap each succeed and leave one whole recipe, also when two products
/// are inputs of each other and when an operation locks the same products.
async fn concurrent_recipe_writes_never_mix<S: Store>(store: &S) {
    let owner = init_owner(store).await;
    let cake = recipe_product(store, "Pastel", ProductKind::FinishedGood).await;
    let cream = recipe_product(store, "Crema", ProductKind::FinishedGood).await;
    let flour = recipe_product(store, "Harina", ProductKind::RawMaterial).await;
    let long = new_recipe(
        &cake,
        &owner,
        vec![
            recipe_line(&flour, 1, "kg"),
            recipe_line(&cream, 2, "kg"),
            recipe_line(&flour, 3, "kg"),
        ],
    );
    let short = new_recipe(
        &cake,
        &owner,
        vec![recipe_line(&cream, 4, "g"), recipe_line(&flour, 5, "g")],
    );
    let crossed = new_recipe(&cream, &owner, vec![recipe_line(&cake, 6, "pza")]);
    let lock = async || {
        let mut tx = begin(store).await;
        tx.lock_products(&[cake.id, cream.id, flour.id])
            .await
            .expect("lock_products");
        tx.commit().await.expect("commit");
    };

    for round in 0..10 {
        let (a, b, c, ()) = tokio::join!(
            put(store, &long),
            put(store, &short),
            put(store, &crossed),
            lock()
        );
        let stored = store.recipe(cake.id).await.expect("recipe");
        assert!(
            stored == a || stored == b,
            "round {round}: {stored:?} is a mix"
        );
        assert_eq!(store.recipe(cream.id).await, Ok(c));

        let (saved, deleted) = tokio::join!(put(store, &long), store.delete_recipe(cake.id));
        assert_eq!(deleted, Ok(()), "round {round}: delete beside a put");
        let left = store.recipe(cake.id).await;
        assert!(
            left == Ok(saved) || left == Err(StoreError::NotFound),
            "round {round}: {left:?}"
        );
    }
}

/// The file header every SQLite database starts with.
const SQLITE_HEADER: &[u8] = b"SQLite format 3\0";

/// `backup_to` either writes a non-empty SQLite database file or, for an engine that cannot copy
/// itself to a file, fails with `Unsupported("backup")` and writes nothing. It never overwrites an
/// existing file. `supports_backup` says which of the two it does.
async fn backup_to_copies_or_is_unsupported<S: Store>(store: &S) {
    init_owner(store).await;
    let dir = std::env::temp_dir().join(format!("gridflow-contract-backup-{}", Uuid::now_v7()));
    std::fs::create_dir_all(&dir).expect("create a scratch directory");
    let target = dir.join("backup.db");
    let outcome = store.backup_to(&target).await;
    let written = std::fs::read(&target).ok();
    let existing = dir.join("existing.db");
    std::fs::write(&existing, b"keep me").expect("write a file that must survive");
    let refused = store.backup_to(&existing).await;
    let kept = std::fs::read(&existing).expect("the existing file is still there");
    std::fs::remove_dir_all(&dir).ok();

    assert_eq!(
        store.supports_backup(),
        outcome.is_ok(),
        "supports_backup tells what backup_to does"
    );
    match outcome {
        Ok(()) => {
            let bytes = written.expect("a successful backup writes the target file");
            assert!(
                bytes.starts_with(SQLITE_HEADER),
                "the copy is a SQLite database"
            );
            assert!(refused.is_err(), "an existing target is refused");
        }
        Err(error) => {
            assert_eq!(error, StoreError::Unsupported("backup"));
            assert!(written.is_none(), "an unsupported backup writes nothing");
            assert_eq!(refused, Err(StoreError::Unsupported("backup")));
        }
    }
    assert_eq!(kept, b"keep me", "an existing target is never overwritten");
}
