use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::NaiveDate;
use gridflow_api::clock::SystemClock;
use gridflow_api::migrate::BACKUP_INFIX;
use gridflow_api::reports::i18n::Lang;
use gridflow_api::routes::operations::OperationsQuery;
use gridflow_api::routes::users::CreateUserRequest;
use gridflow_api::{
    AppState, BackupLimiter, LoginLimiter, RenderLimiter, SetupGate, TrustedProxies,
};
use gridflow_client::{ApiClient, ClientError};
use gridflow_core::Currency;
use gridflow_desktop::controller::catalogs::{ProductForm, create_product};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, LineForm, PaymentForm, TaxChoice, post_document,
};
use gridflow_desktop::controller::maintenance::{
    MaintenanceView, MoveForm, backup, close_any_session, load_all_sessions, move_to_postgres,
    switch_to_remote,
};
use gridflow_desktop::controller::my_account::back_to_login;
use gridflow_desktop::controller::startup::{
    Backend, LoginNotice, Session, SetupForm, StartupState, connect, login, setup,
};
use gridflow_desktop::controller::{UiError, handle_error};
use gridflow_desktop::files::FakePicker;
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::{MemoryStore, SecretStore};
use gridflow_store::{OperationFilter, OperationKind, ProductKind, Role, Store};
use gridflow_store_postgres::PgStore;
use gridflow_store_sqlite::SqliteStore;
use sha2::{Digest, Sha256};
use sqlx::{Connection, PgConnection};
use tempfile::TempDir;

use super::pg::fresh_pg_database;

const PASSWORD: &str = "correct horse battery";
const OTHER_PASSWORD: &str = "another good password";

struct Books {
    dir: TempDir,
    backend: Option<Backend>,
    mode: Mode,
    database: PathBuf,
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

    fn paths(&self) -> AppPaths {
        let paths = AppPaths::at(&self.dir.path().join("app"));
        paths.ensure().unwrap();
        paths
    }
}

fn owner_form() -> SetupForm {
    SetupForm {
        business_name: "Ferretería López".into(),
        base_currency: "MXN".into(),
        locale: "es".into(),
        username: "daniel".into(),
        display_name: "Daniel Suárez".into(),
        password: PASSWORD.into(),
        password_again: PASSWORD.into(),
        setup_code: None,
    }
}

async fn books() -> Books {
    let dir = TempDir::new().unwrap();
    let database = dir.path().join("books.db");
    let mode = Mode::Local {
        database: database.clone(),
    };
    let (backend, client, _) = connect(&mode, &MemoryStore::new(), None).await;
    let owner = setup(&client, &owner_form()).await.unwrap();
    for (username, role) in [("maria", Role::Bookkeeper), ("luis", Role::Viewer)] {
        let request = CreateUserRequest {
            username: username.into(),
            display_name: username.into(),
            password: OTHER_PASSWORD.into(),
            role,
        };
        owner.client.create_user(&request).await.unwrap();
    }
    Books {
        dir,
        backend,
        mode,
        database,
        owner,
    }
}

async fn record_sale(client: &ApiClient) {
    let services = client
        .categories()
        .await
        .unwrap()
        .categories
        .into_iter()
        .find(|category| category.name == "Servicios")
        .unwrap()
        .id;
    let service = create_product(
        client,
        &ProductForm {
            name: "Asesoría".into(),
            kind: ProductKind::Service,
            unit: "servicio".into(),
            revenue_category_id: Some(services),
            ..ProductForm::default()
        },
    )
    .await
    .unwrap();
    let form = DocumentForm {
        kind: DocumentKind::Sale,
        date: "2026-03-10".into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: PaymentForm::Credit {
            due_date: String::new(),
        },
        lines: vec![LineForm {
            product_id: Some(service),
            quantity: "1".into(),
            unit_price: "1500.00".into(),
            tax: TaxChoice::Exempt,
            serials: Vec::new(),
        }],
    };
    let products = client.products().await.unwrap().products;
    post_document(
        client,
        DraftKey::new(),
        &form,
        Currency::parse("MXN").unwrap(),
        &products,
        &[],
    )
    .await
    .unwrap();
}

async fn sales_through(client: &ApiClient) -> usize {
    let query = OperationsQuery {
        kind: Some(OperationKind::Sale),
        from: None,
        to: None,
        status: None,
        contact_id: None,
        limit: None,
        cursor: None,
    };
    client.operations(&query).await.unwrap().operations.len()
}

fn sqlite_url(path: &Path) -> String {
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

fn today() -> NaiveDate {
    NaiveDate::from_ymd_opt(2027, 1, 31).unwrap()
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn sha256(path: &Path) -> Vec<u8> {
    Sha256::digest(std::fs::read(path).unwrap()).to_vec()
}

fn no_backup_beside(database: &Path) -> bool {
    !files_in(database.parent().unwrap())
        .iter()
        .any(|name| name.contains(BACKUP_INFIX))
}

async fn serve_postgres(url: &str) -> String {
    let store = PgStore::connect(url).await.unwrap();
    let state = AppState {
        store: Arc::new(store),
        fx: None,
        clock: Arc::new(SystemClock),
        render: RenderLimiter::default(),
        backup: BackupLimiter::default(),
        login: LoginLimiter::default(),
        trusted_proxies: TrustedProxies::default(),
        setup: SetupGate::Open,
    };
    let listener = tokio::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        gridflow_api::serve(listener, state, std::future::pending())
            .await
            .unwrap();
    });
    format!("http://{address}/")
}

#[test]
fn capturista_has_no_backup_button() {
    let local = Mode::Local {
        database: PathBuf::from("books.db"),
    };
    let remote = Mode::Remote {
        url: "https://gridflow.example.com/".into(),
    };
    let with_backup = vec!["backup".to_owned()];
    for role in [Role::Bookkeeper, Role::Viewer] {
        for mode in [&local, &remote] {
            let view = MaintenanceView::new(role, mode, &with_backup);
            assert!(!view.show_backup && !view.can_backup, "{role:?}");
            assert!(!view.show_all_sessions, "{role:?}");
            assert!(!view.show_move_to_server, "{role:?}");
        }
    }
    let owner = MaintenanceView::new(Role::Owner, &local, &with_backup);
    assert!(owner.show_backup && owner.show_all_sessions && owner.show_move_to_server);
    let owner = MaintenanceView::new(Role::Owner, &remote, &with_backup);
    assert!(owner.show_backup && owner.can_backup && owner.show_all_sessions);
    assert!(!owner.show_move_to_server);
    let owner = MaintenanceView::new(Role::Owner, &remote, &[]);
    assert!(owner.show_backup && !owner.can_backup);
}

#[test]
fn move_form_hides_the_url() {
    let form = MoveForm {
        pg_url: "postgres://gridflow:s3cr3t@db.example.com/books".into(),
        understood: true,
    };
    let debug = format!("{form:?}");
    assert!(!debug.contains("s3cr3t"), "{debug}");
    assert!(!debug.contains("db.example.com"), "{debug}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owner_downloads_backup() {
    let books = books().await;
    record_sale(&books.owner.client).await;
    let out = TempDir::new().unwrap();
    let path = out.path().join("copia.db");
    let picker = FakePicker::new(Some(path.clone()), None);

    let (saved, done) = backup(&books.owner, &picker, Lang::Es, today())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved, path);
    assert_eq!(picker.offered(), vec!["gridflow-respaldo-2027-01-31.db"]);
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"SQLite format 3\0"));
    assert_eq!(done.bytes, bytes.len() as u64);
    assert_eq!(files_in(out.path()), vec!["copia.db"]);

    let copy = SqliteStore::connect_existing(&sqlite_url(&path))
        .await
        .unwrap();
    let sales = copy
        .list_operations(OperationFilter {
            kind: Some(OperationKind::Sale),
            from: None,
            to: None,
            status: None,
            contact_id: None,
            after: None,
            limit: OperationFilter::DEFAULT_LIMIT,
        })
        .await
        .unwrap();
    assert_eq!(sales.len(), 1);
    copy.close().await;

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_backup_writes_nothing() {
    let books = books().await;
    let out = TempDir::new().unwrap();
    let picker = FakePicker::new(None, None);

    let saved = backup(&books.owner, &picker, Lang::En, today())
        .await
        .unwrap();
    assert!(saved.is_none());
    assert_eq!(picker.offered(), vec!["gridflow-backup-2027-01-31.db"]);
    assert!(files_in(out.path()).is_empty());

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backup_into_a_missing_folder_says_file() {
    let books = books().await;
    let out = TempDir::new().unwrap();
    let picker = FakePicker::new(Some(out.path().join("missing").join("copia.db")), None);

    let error = backup(&books.owner, &picker, Lang::Es, today())
        .await
        .unwrap_err();
    let UiError::Message { code, fallback } = error else {
        panic!("a message expected");
    };
    assert_eq!(code, "file");
    assert!(!fallback.is_empty());
    assert!(files_in(out.path()).is_empty());

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn owner_closes_another_users_session() {
    let books = books().await;
    let maria = books.sign_in("maria", OTHER_PASSWORD).await;

    let rows = load_all_sessions(&books.owner).await.unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].current);
    assert_eq!(rows[0].role, Some(Role::Owner));
    assert_eq!(rows[0].user.as_deref(), Some("Daniel Suárez (daniel)"));
    let theirs = rows
        .iter()
        .find(|row| row.role == Some(Role::Bookkeeper))
        .unwrap();
    assert_eq!(theirs.user.as_deref(), Some("maria (maria)"));
    assert!(!theirs.current);

    close_any_session(&books.owner, theirs).await.unwrap();
    let after = maria.client.me().await.unwrap_err();
    assert_eq!(handle_error(&after), UiError::SessionEnded);
    let rows = load_all_sessions(&books.owner).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].current);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_own_session_returns_to_login() {
    let books = books().await;
    let session = books.sign_in("daniel", PASSWORD).await;
    let secrets = MemoryStore::new();
    let key = books.mode.secret_key();
    let token = session.client.token().unwrap();
    secrets.set(&key, &token).unwrap();

    let rows = load_all_sessions(&session).await.unwrap();
    let own = rows.iter().find(|row| row.current).unwrap();
    assert_eq!(
        close_any_session(&session, own).await,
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
    assert!(books.owner.client.me().await.is_ok());

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn move_needs_the_understood_box() {
    let mut books = books().await;
    let before = books.owner.client.base_url();
    let form = MoveForm {
        pg_url: "postgres://gridflow:gridflow@127.0.0.1:1/nowhere".into(),
        understood: false,
    };

    let error = move_to_postgres(
        &mut books.backend,
        &books.owner.client,
        &books.database,
        None,
        &form,
        |_| panic!("no progress expected"),
    )
    .await
    .unwrap_err();
    assert!(matches!(error, UiError::Message { ref code, .. } if code == "move_not_understood"));
    assert_eq!(books.owner.client.base_url(), before);
    assert!(books.owner.client.me().await.is_ok());
    assert!(no_backup_beside(&books.database));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remote_postgres_backup_shows_pg_dump_message() {
    let Some(database) = fresh_pg_database().await else {
        return;
    };
    let url = serve_postgres(&database.url).await;
    let mode = Mode::Remote { url };
    let (_backend, client, state) = connect(&mode, &MemoryStore::new(), None).await;
    assert!(matches!(state, StartupState::Setup { needs_code: false }));
    let owner = setup(&client, &owner_form()).await.unwrap();
    let out = TempDir::new().unwrap();
    let picker = FakePicker::new(Some(out.path().join("copia.db")), None);

    let error = backup(&owner, &picker, Lang::Es, today())
        .await
        .unwrap_err();
    assert!(
        matches!(error, UiError::Message { ref code, .. } if code == "backup_not_supported"),
        "{error:?}"
    );
    assert!(files_in(out.path()).is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backup_button_hidden_without_capability() {
    let books = books().await;
    let view = MaintenanceView::new(Role::Owner, &books.mode, &books.owner.capabilities);
    assert_eq!(books.owner.capabilities, ["backup"]);
    assert!(view.show_backup && view.can_backup);
    books.close().await;

    let Some(database) = fresh_pg_database().await else {
        return;
    };
    let mode = Mode::Remote {
        url: serve_postgres(&database.url).await,
    };
    let (_backend, client, _) = connect(&mode, &MemoryStore::new(), None).await;
    setup(&client, &owner_form()).await.unwrap();
    let owner = login(&client, &MemoryStore::new(), &mode, "daniel", PASSWORD)
        .await
        .unwrap();
    assert!(owner.capabilities.is_empty());
    let view = MaintenanceView::new(Role::Owner, &mode, &owner.capabilities);
    assert!(view.show_backup && !view.can_backup);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn migrate_to_postgres_then_switch_to_remote() {
    let Some(database) = fresh_pg_database().await else {
        return;
    };
    let books = books().await;
    record_sale(&books.owner.client).await;
    let paths = books.paths();
    let Books {
        dir: _dir,
        backend,
        mode,
        database: file,
        owner,
    } = books;
    let mut backend = backend;
    let mut prefs = Prefs {
        mode: Some(mode.clone()),
        ..Prefs::default()
    };
    prefs.save(&paths).unwrap();
    let secrets = MemoryStore::new();
    let local_key = mode.secret_key();
    secrets
        .set(&local_key, &owner.client.token().unwrap())
        .unwrap();
    let form = MoveForm {
        pg_url: database.url.clone(),
        understood: true,
    };
    let seen = Arc::new(Mutex::new(Vec::new()));
    let stopped_file = Arc::new(Mutex::new(None));
    let progress = {
        let seen = seen.clone();
        let stopped_file = stopped_file.clone();
        let file = file.clone();
        move |step| {
            stopped_file
                .lock()
                .unwrap()
                .get_or_insert_with(|| sha256(&file));
            seen.lock().unwrap().push(step);
        }
    };

    let summary = move_to_postgres(&mut backend, &owner.client, &file, None, &form, progress)
        .await
        .unwrap();
    assert_eq!(*stopped_file.lock().unwrap(), Some(sha256(&file)));
    assert!(summary.tables.iter().map(|(_, rows)| rows).sum::<u64>() > 0);
    assert!(summary.source_backup.exists());
    assert!(!summary.target.contains("gridflow:gridflow@"));
    assert!(!seen.lock().unwrap().is_empty());
    assert!(matches!(backend, Some(Backend::Local(_))));
    assert_eq!(sales_through(&owner.client).await, 1);

    let server = serve_postgres(&database.url).await;
    let local_url = owner.client.base_url();
    let switched = switch_to_remote(
        &server,
        &mut prefs,
        &paths,
        &secrets,
        owner,
        backend.unwrap(),
    )
    .await
    .unwrap();
    assert!(matches!(switched.state, StartupState::Login { .. }));
    let remote = Mode::Remote {
        url: server.clone(),
    };
    assert_eq!(prefs.mode, Some(remote.clone()));
    assert_eq!(Prefs::load(&paths).mode, Some(remote.clone()));
    assert_eq!(secrets.get(&local_key).unwrap(), None);
    assert!(ApiClient::new(local_url).unwrap().health().await.is_err());

    let session = login(&switched.client, &secrets, &remote, "daniel", PASSWORD)
        .await
        .unwrap();
    assert_eq!(sales_through(&session.client).await, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn switch_to_remote_refuses_an_unreachable_server() {
    let books = books().await;
    let paths = books.paths();
    let Books {
        dir: _dir,
        backend,
        mode,
        database: _,
        owner,
    } = books;
    let mut prefs = Prefs {
        mode: Some(mode.clone()),
        ..Prefs::default()
    };
    prefs.save(&paths).unwrap();
    let secrets = MemoryStore::new();

    let refused = switch_to_remote(
        "http://gridflow.example.com/",
        &mut prefs,
        &paths,
        &secrets,
        owner,
        backend.unwrap(),
    )
    .await
    .unwrap_err();
    assert!(matches!(refused.error, UiError::Message { ref code, .. } if code == "insecure_url"));
    let refused = switch_to_remote(
        "http://127.0.0.1:1/",
        &mut prefs,
        &paths,
        &secrets,
        refused.session,
        refused.backend,
    )
    .await
    .unwrap_err();
    assert!(matches!(refused.error, UiError::Message { ref code, .. } if code == "network"));
    assert_eq!(prefs.mode, Some(mode.clone()));
    assert_eq!(Prefs::load(&paths).mode, Some(mode));
    assert!(refused.session.client.me().await.is_ok());

    if let Backend::Local(api) = refused.backend {
        api.stop().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn move_refuses_a_non_empty_target() {
    let Some(database) = fresh_pg_database().await else {
        return;
    };
    let mut admin = PgConnection::connect(&database.url).await.unwrap();
    sqlx::raw_sql("CREATE TABLE stray (id integer)")
        .execute(&mut admin)
        .await
        .unwrap();
    admin.close().await.unwrap();
    let mut books = books().await;
    let paths = books.paths();
    let prefs = Prefs {
        mode: Some(books.mode.clone()),
        ..Prefs::default()
    };
    prefs.save(&paths).unwrap();
    let form = MoveForm {
        pg_url: database.url.clone(),
        understood: true,
    };

    let error = move_to_postgres(
        &mut books.backend,
        &books.owner.client,
        &books.database,
        None,
        &form,
        |_| {},
    )
    .await
    .unwrap_err();
    let UiError::Message { code, fallback } = error else {
        panic!("a message expected");
    };
    assert_eq!(code, "target_not_empty");
    assert!(!fallback.contains("gridflow:gridflow"));
    assert!(matches!(books.backend, Some(Backend::Local(_))));
    assert!(books.owner.client.me().await.is_ok());
    assert_eq!(Prefs::load(&paths).mode, Some(books.mode.clone()));
    assert!(no_backup_beside(&books.database));

    books.close().await;
}
