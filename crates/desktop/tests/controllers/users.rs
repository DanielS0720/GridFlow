use std::path::PathBuf;

use gridflow_client::{ApiClient, ClientError};
use gridflow_desktop::controller::settings::SaveError;
use gridflow_desktop::controller::startup::{
    Backend, LoginNotice, Session, SetupForm, StartupState, connect, login, setup,
};
use gridflow_desktop::controller::users::{
    PasswordResetForm, UserForm, UserUpdate, change_role, create_user, load_users, reset_password,
    set_active, update_user,
};
use gridflow_desktop::controller::{UiError, handle_error};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::secrets::{MemoryStore, SecretStore};
use gridflow_store::Role;
use tempfile::TempDir;

const OWNER_PASSWORD: &str = "correct horse battery";

struct Books {
    _dir: TempDir,
    backend: Option<Backend>,
    mode: Mode,
    owner: Session,
}

impl Books {
    async fn close(self) {
        if let Some(Backend::Local(api)) = self.backend {
            api.stop().await.unwrap();
        }
    }

    async fn sign_in(&self, username: &str, password: &str, secrets: &dyn SecretStore) -> Session {
        let client = ApiClient::new(self.owner.client.base_url()).unwrap();
        login(&client, secrets, &self.mode, username, password)
            .await
            .unwrap()
    }
}

async fn books() -> Books {
    let dir = TempDir::new().unwrap();
    let database: PathBuf = dir.path().join("books.db");
    let mode = Mode::Local { database };
    let (backend, client, _) = connect(&mode, &MemoryStore::new(), None).await;
    let form = SetupForm {
        business_name: "Ferretería López".into(),
        base_currency: "MXN".into(),
        locale: "es".into(),
        username: "daniel".into(),
        display_name: "Daniel Suárez".into(),
        password: OWNER_PASSWORD.into(),
        password_again: OWNER_PASSWORD.into(),
        setup_code: None,
    };
    let owner = setup(&client, &form).await.unwrap();
    Books {
        _dir: dir,
        backend,
        mode,
        owner,
    }
}

fn user_form(username: &str, role: Role) -> UserForm {
    UserForm {
        username: username.into(),
        display_name: format!("{username} López"),
        password: "another good password".into(),
        password_again: "another good password".into(),
        role,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn create_user_and_change_role() {
    let books = books().await;
    let client = &books.owner.client;

    let mut form = user_form("maria", Role::Bookkeeper);
    form.username = " ".into();
    form.display_name = "".into();
    form.password = "short".into();
    form.password_again = "other".into();
    let errors = form.to_request().unwrap_err();
    assert_eq!(errors.get("username"), Some("required"));
    assert_eq!(errors.get("display_name"), Some("required"));
    assert_eq!(errors.get("password"), Some("too_short"));
    assert_eq!(errors.get("password_again"), Some("mismatch"));
    let Err(SaveError::Invalid(_)) = create_user(client, &form).await else {
        panic!("a form with errors sends nothing");
    };
    let mut long = user_form("maria", Role::Bookkeeper);
    long.password = "x".repeat(129);
    long.password_again = long.password.clone();
    assert_eq!(
        long.to_request().unwrap_err().get("password"),
        Some("too_long")
    );
    assert_eq!(load_users(client).await.unwrap().len(), 1);

    let maria = create_user(client, &user_form(" maria ", Role::Bookkeeper))
        .await
        .unwrap();
    assert_eq!(maria.username, "maria");
    assert_eq!(maria.role, Role::Bookkeeper);
    assert!(maria.active);
    let Err(SaveError::Invalid(errors)) =
        create_user(client, &user_form("maria", Role::Viewer)).await
    else {
        panic!("the user name is taken");
    };
    assert_eq!(errors.get("form"), Some("username_taken"));

    let secrets = MemoryStore::new();
    let session = books
        .sign_in("maria", "another good password", &secrets)
        .await;
    let changed = change_role(client, maria.id, Role::Viewer).await.unwrap();
    assert_eq!(changed.role, Role::Viewer);
    assert!(matches!(
        session.client.me().await,
        Err(ClientError::Unauthenticated)
    ));
    let off = set_active(client, maria.id, false).await.unwrap();
    assert!(!off.active);
    let users = load_users(client).await.unwrap();
    assert_eq!(users.len(), 2);
    assert_eq!(users[1].role, Role::Viewer);
    assert!(!users[1].active);
    assert!(set_active(client, maria.id, true).await.unwrap().active);

    let viewer = books
        .sign_in("maria", "another good password", &secrets)
        .await;
    let refused = load_users(&viewer.client).await.unwrap_err();
    assert_eq!(refused.code(), "forbidden");

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn last_owner_is_explained() {
    let books = books().await;
    let client = &books.owner.client;
    let me = books.owner.user.id;

    for result in [
        change_role(client, me, Role::Bookkeeper).await,
        set_active(client, me, false).await,
    ] {
        let error = result.unwrap_err();
        assert!(matches!(
            handle_error(&error),
            UiError::Message { ref code, .. } if code == "last_owner"
        ));
    }
    let users = load_users(client).await.unwrap();
    assert_eq!(users[0].role, Role::Owner);
    assert!(users[0].active);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owner_resets_another_owners_password() {
    let books = books().await;
    let client = &books.owner.client;
    let ana = create_user(client, &user_form("ana", Role::Owner))
        .await
        .unwrap();
    let secrets = MemoryStore::new();
    let other = books
        .sign_in("ana", "another good password", &secrets)
        .await;

    let mismatch = PasswordResetForm {
        user_id: ana.id,
        password: "a brand new password".into(),
        password_again: "a brand new pasword".into(),
    };
    let Err(SaveError::Invalid(errors)) = reset_password(
        &books.owner.client,
        books.owner.user.id,
        &mismatch,
        &secrets,
        &books.mode,
    )
    .await
    else {
        panic!("the passwords differ");
    };
    assert_eq!(errors.get("password_again"), Some("mismatch"));
    assert!(other.client.me().await.is_ok());

    let form = PasswordResetForm {
        user_id: ana.id,
        password: "a brand new password".into(),
        password_again: "a brand new password".into(),
    };
    let state = reset_password(
        &books.owner.client,
        books.owner.user.id,
        &form,
        &secrets,
        &books.mode,
    )
    .await
    .unwrap();
    assert!(state.is_none());
    assert!(matches!(
        other.client.me().await,
        Err(ClientError::Unauthenticated)
    ));
    assert!(books.owner.client.me().await.is_ok());
    books.sign_in("ana", "a brand new password", &secrets).await;

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resetting_own_password_returns_to_login() {
    let books = books().await;
    let secrets = MemoryStore::new();
    let key = books.mode.secret_key();
    let used = books.owner.client.token().unwrap();
    secrets.set(&key, &used).unwrap();
    let old = ApiClient::new(books.owner.client.base_url()).unwrap();
    old.set_token(Some(used));

    let form = PasswordResetForm {
        user_id: books.owner.user.id,
        password: "my own new password".into(),
        password_again: "my own new password".into(),
    };
    let state = reset_password(
        &books.owner.client,
        books.owner.user.id,
        &form,
        &secrets,
        &books.mode,
    )
    .await
    .unwrap();
    assert!(matches!(
        state,
        Some(StartupState::Login {
            notice: Some(LoginNotice::PasswordChanged)
        })
    ));
    assert_eq!(secrets.get(&key).unwrap(), None);
    assert_eq!(books.owner.client.token(), None);
    assert!(matches!(old.me().await, Err(ClientError::Unauthenticated)));
    books
        .sign_in("daniel", "my own new password", &secrets)
        .await;

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owner_changing_own_row_is_signed_out() {
    let books = books().await;
    let client = &books.owner.client;
    let me = books.owner.user.id;
    let ana = create_user(client, &user_form("ana", Role::Owner))
        .await
        .unwrap();
    let secrets = MemoryStore::new();
    let other = books
        .sign_in("ana", "another good password", &secrets)
        .await;
    let key = books.mode.secret_key();

    let unchanged = update_user(
        client,
        me,
        ana.id,
        UserUpdate::Role(Role::Viewer),
        &secrets,
        &books.mode,
    )
    .await
    .unwrap();
    assert!(unchanged.is_none());
    update_user(
        client,
        me,
        ana.id,
        UserUpdate::Role(Role::Owner),
        &secrets,
        &books.mode,
    )
    .await
    .unwrap();

    let used = client.token().unwrap();
    secrets.set(&key, &used).unwrap();
    let state = update_user(
        client,
        me,
        me,
        UserUpdate::Role(Role::Bookkeeper),
        &secrets,
        &books.mode,
    )
    .await
    .unwrap();
    assert!(matches!(
        state,
        Some(StartupState::Login {
            notice: Some(LoginNotice::AccessChanged)
        })
    ));
    assert_eq!(secrets.get(&key).unwrap(), None);
    assert_eq!(client.token(), None);
    let old = ApiClient::new(client.base_url()).unwrap();
    old.set_token(Some(used));
    assert!(matches!(old.me().await, Err(ClientError::Unauthenticated)));
    let ana_session = books
        .sign_in("ana", "another good password", &secrets)
        .await;
    let users = load_users(&ana_session.client).await.unwrap();
    assert_eq!(users[0].role, Role::Bookkeeper);
    drop(other);

    let again = books
        .sign_in("ana", "another good password", &secrets)
        .await;
    let refused = update_user(
        &again.client,
        ana.id,
        ana.id,
        UserUpdate::Active(false),
        &secrets,
        &books.mode,
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code(), "last_owner");
    assert!(again.client.me().await.is_ok());

    books.close().await;
}
