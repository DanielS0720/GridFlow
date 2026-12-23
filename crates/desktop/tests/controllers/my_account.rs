use gridflow_api::routes::users::CreateUserRequest;
use gridflow_client::{ApiClient, ClientError};
use gridflow_desktop::controller::my_account::{
    MyAccountView, back_to_login, change_mode, close_own_session, load_my_account,
    load_own_sessions,
};
use gridflow_desktop::controller::startup::{
    Backend, LoginNotice, Session, SetupForm, StartupState, connect, login, setup,
};
use gridflow_desktop::controller::{Screen, UiError, screens_for};
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs, initial_language, os_locale};
use gridflow_desktop::secrets::{MemoryStore, SecretStore};
use gridflow_store::Role;
use tempfile::TempDir;

struct Books {
    dir: TempDir,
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

    async fn sign_in(&self, username: &str, password: &str) -> Session {
        let client = ApiClient::new(self.owner.client.base_url()).unwrap();
        login(&client, &MemoryStore::new(), &self.mode, username, password)
            .await
            .unwrap()
    }
}

async fn books() -> Books {
    let dir = TempDir::new().unwrap();
    let mode = Mode::Local {
        database: dir.path().join("books.db"),
    };
    let (backend, client, _) = connect(&mode, &MemoryStore::new(), None).await;
    let form = SetupForm {
        business_name: "Ferretería López".into(),
        base_currency: "MXN".into(),
        locale: "es".into(),
        username: "daniel".into(),
        display_name: "Daniel Suárez".into(),
        password: "correct horse battery".into(),
        password_again: "correct horse battery".into(),
        setup_code: None,
    };
    let owner = setup(&client, &form).await.unwrap();
    for (username, role) in [("maria", Role::Bookkeeper), ("luis", Role::Viewer)] {
        let request = CreateUserRequest {
            username: username.into(),
            display_name: username.into(),
            password: "another good password".into(),
            role,
        };
        owner.client.create_user(&request).await.unwrap();
    }
    Books {
        dir,
        backend,
        mode,
        owner,
    }
}

#[test]
fn non_owner_has_no_password_option() {
    let prefs = Prefs::default();
    for role in [Role::Bookkeeper, Role::Viewer] {
        assert!(!screens_for(role).contains(&Screen::Users), "{role:?}");
        let view = MyAccountView::new(role, Vec::new(), &prefs);
        assert!(view.show_password_note, "{role:?}");
        assert!(!view.show_users_link, "{role:?}");
    }
    assert!(screens_for(Role::Owner).contains(&Screen::Users));
    let owner = MyAccountView::new(Role::Owner, Vec::new(), &prefs);
    assert!(owner.show_password_note);
    assert!(owner.show_users_link);

    assert_eq!(owner.language, initial_language(os_locale().as_deref()));
    assert!(!owner.gpu_renderer);
    let chosen = Prefs {
        language: Some("en".into()),
        gpu_renderer: true,
        ..Prefs::default()
    };
    let view = MyAccountView::new(Role::Viewer, Vec::new(), &chosen);
    assert_eq!(view.language, "en");
    assert!(view.gpu_renderer);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bookkeeper_sees_own_sessions_in_my_account() {
    let books = books().await;
    let first = books.sign_in("maria", "another good password").await;
    let second = books.sign_in("maria", "another good password").await;

    let from_first = load_own_sessions(&first).await.unwrap();
    let rows = load_own_sessions(&second).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows.iter().filter(|row| row.current).count(), 1);
    for row in &rows {
        assert_eq!(row.user, None);
        assert_eq!(row.role, None);
        assert_eq!(row.created_at.len(), "2027-01-31 09:30".len());
        assert_eq!(row.last_seen_at.len(), "2027-01-31 09:30".len());
        assert_eq!(row.expires_at.len(), "2027-01-31 09:30".len());
    }
    let current = |rows: &[gridflow_desktop::controller::my_account::SessionRow]| {
        rows.iter().find(|row| row.current).unwrap().id
    };
    assert_ne!(current(&rows), current(&from_first));
    let owner_rows = load_own_sessions(&books.owner).await.unwrap();
    assert_eq!(owner_rows.len(), 1);
    assert!(!rows.iter().any(|row| row.id == owner_rows[0].id));

    let view = load_my_account(&second, &Prefs::default()).await.unwrap();
    assert_eq!(view.sessions.len(), rows.len());
    for (seen, row) in view.sessions.iter().zip(&rows) {
        let mut expected = row.clone();
        if row.current {
            assert!(seen.last_seen_at >= row.last_seen_at);
            expected.last_seen_at.clone_from(&seen.last_seen_at);
        }
        assert_eq!(seen, &expected);
    }
    assert!(!view.show_users_link);

    let other = rows.iter().find(|row| !row.current).unwrap();
    close_own_session(&second, other).await.unwrap();
    assert!(matches!(
        first.client.me().await,
        Err(ClientError::Unauthenticated)
    ));
    assert_eq!(load_own_sessions(&second).await.unwrap().len(), 1);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_own_current_session_from_my_account_returns_to_login() {
    let books = books().await;
    let session = books.sign_in("luis", "another good password").await;
    let secrets = MemoryStore::new();
    let key = books.mode.secret_key();
    let token = session.client.token().unwrap();
    secrets.set(&key, &token).unwrap();

    let rows = load_own_sessions(&session).await.unwrap();
    let current = rows.iter().find(|row| row.current).unwrap();
    assert_eq!(
        close_own_session(&session, current).await,
        Err(UiError::SessionEnded)
    );
    let state = back_to_login(
        &secrets,
        &books.mode,
        Some(&token),
        LoginNotice::SessionEnded,
    );
    assert!(matches!(
        state,
        StartupState::Login {
            notice: Some(LoginNotice::SessionEnded)
        }
    ));
    assert_eq!(secrets.get(&key).unwrap(), None);
    let probe = ApiClient::new(books.owner.client.base_url()).unwrap();
    probe.set_token(Some(token));
    assert!(matches!(
        probe.me().await,
        Err(ClientError::Unauthenticated)
    ));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn change_mode_logs_out_and_clears_the_mode() {
    let books = books().await;
    let session = books.sign_in("maria", "another good password").await;
    let paths = AppPaths::at(&books.dir.path().join("app"));
    paths.ensure().unwrap();
    let mut prefs = Prefs {
        mode: Some(books.mode.clone()),
        language: Some("es".into()),
        ..Prefs::default()
    };
    prefs.save(&paths).unwrap();
    let secrets = MemoryStore::new();
    let key = books.mode.secret_key();
    let token = session.client.token().unwrap();
    secrets.set(&key, &token).unwrap();

    let state = change_mode(session, &mut prefs, &paths, &secrets)
        .await
        .unwrap();
    assert!(matches!(state, StartupState::ChooseMode));
    assert_eq!(secrets.get(&key).unwrap(), None);
    assert_eq!(prefs.mode, None);
    let saved = Prefs::load(&paths);
    assert_eq!(saved.mode, None);
    assert_eq!(saved.language.as_deref(), Some("es"));
    let probe = ApiClient::new(books.owner.client.base_url()).unwrap();
    probe.set_token(Some(token));
    assert!(matches!(
        probe.me().await,
        Err(ClientError::Unauthenticated)
    ));

    books.close().await;
}
