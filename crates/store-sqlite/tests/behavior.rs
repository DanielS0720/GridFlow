use chrono::{DateTime, Duration, NaiveDate, Utc};
use gridflow_core::{AccountRef, Currency, JournalEntry, JournalLine, SystemAccount};
use gridflow_store::{BusinessSettings, NewUser, Role, Store, StoreError, User};
use gridflow_store_sqlite::SqliteStore;
use uuid::Uuid;

async fn store_with_owner() -> (SqliteStore, User) {
    let store = SqliteStore::in_memory().await.unwrap();
    let owner = store
        .initialize(
            BusinessSettings {
                business_name: "Acme".to_owned(),
                base_currency: Currency::parse("MXN").unwrap(),
            },
            NewUser {
                username: "boss".to_owned(),
                display_name: "Boss".to_owned(),
                password_hash: "hash".to_owned(),
                role: Role::Owner,
            },
        )
        .await
        .unwrap();
    (store, owner)
}

fn at(year: i32) -> DateTime<Utc> {
    NaiveDate::from_ymd_opt(year, 6, 1)
        .unwrap()
        .and_hms_micro_opt(12, 30, 15, 123_456)
        .unwrap()
        .and_utc()
}

#[tokio::test]
async fn session_for_an_unknown_user_is_not_found() {
    let (store, _) = store_with_owner().await;
    let result = store
        .create_session(Uuid::from_u128(1), [1; 32], at(2030), None)
        .await;
    assert_eq!(result, Err(StoreError::NotFound));
}

#[tokio::test]
async fn revoking_twice_is_harmless() {
    let (store, owner) = store_with_owner().await;
    let session = store
        .create_session(owner.id, [1; 32], at(2030), None)
        .await
        .unwrap();
    assert_eq!(store.revoke_session(owner.id, session.id).await, Ok(()));
    assert_eq!(store.revoke_session(owner.id, session.id).await, Ok(()));
    assert_eq!(
        store.session_by_token_hash([1; 32], at(2026)).await,
        Ok(None)
    );
}

#[tokio::test]
async fn session_timestamps_keep_microseconds() {
    let (store, owner) = store_with_owner().await;
    let created = store
        .create_session(owner.id, [1; 32], at(2030), Some("agent".to_owned()))
        .await
        .unwrap();
    assert_eq!(created.expires_at, at(2030));
    let listed = store.list_sessions(owner.id, at(2026)).await.unwrap();
    assert_eq!(listed, vec![created.clone()]);

    let seen_at = at(2027);
    let (hit, _) = store
        .session_by_token_hash([1; 32], seen_at)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(hit.last_seen_at, seen_at);
    let listed = store.list_sessions(owner.id, at(2026)).await.unwrap();
    assert_eq!(listed[0].last_seen_at, seen_at);
}

#[tokio::test]
async fn expiry_is_exclusive() {
    let (store, owner) = store_with_owner().await;
    store
        .create_session(owner.id, [1; 32], at(2030), None)
        .await
        .unwrap();
    let just_before = at(2030) - Duration::microseconds(1);
    assert!(
        store
            .session_by_token_hash([1; 32], just_before)
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(
        store.session_by_token_hash([1; 32], at(2030)).await,
        Ok(None)
    );
}

#[tokio::test]
async fn years_that_break_text_ordering_are_rejected() {
    let (store, owner) = store_with_owner().await;
    let far_future = store
        .create_session(owner.id, [1; 32], at(10_000), None)
        .await;
    assert!(matches!(far_future, Err(StoreError::Backend(_))));

    let cash = AccountRef::Money(Uuid::from_u128(1));
    let revenue = AccountRef::System(SystemAccount::Revenue);
    let line = |account: &AccountRef, debit, credit| JournalLine {
        account: account.clone(),
        debit,
        credit,
        category_id: None,
    };
    let entry = JournalEntry::new(
        NaiveDate::from_ymd_opt(10_000, 1, 1).unwrap(),
        String::new(),
        vec![line(&cash, 5, 0), line(&revenue, 0, 5)],
    )
    .unwrap();
    assert!(matches!(
        store.post_journal_entry(&entry).await,
        Err(StoreError::Backend(_))
    ));
    assert_eq!(
        store.journal_entry(entry.id).await,
        Err(StoreError::NotFound)
    );
}
