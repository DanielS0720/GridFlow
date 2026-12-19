use std::sync::Arc;

use gridflow_api::routes::users::CreateUserRequest;
use gridflow_client::ApiClient;
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::{MemoryStore, SecretStore};
use gridflow_desktop::{AppWindow, Catalogs, Help, StartupScreen};
use gridflow_store::Role;
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::{ComponentHandle, Model};
use tempfile::TempDir;

use super::common::{
    KeptStore, WAIT, fill, find, has, on_ui_thread, press, run_until, visible_text, wait_for,
};

const OWNER: (&str, &str) = ("daniel", "correct horse battery");
const BOOKKEEPER: (&str, &str) = ("maria", "another good password");
const VIEWER: (&str, &str) = ("luis", "a third good password");

const WRITE_SCREENS: [&str; 8] = [
    "Sales",
    "Purchases",
    "Expenses",
    "Collections and payments",
    "Inventory adjustments",
    "Opening balances",
    "Settings",
    "Users",
];

struct Books {
    _dir: TempDir,
    paths: AppPaths,
    bridge: Arc<Bridge>,
}

impl Books {
    fn mode(&self) -> Mode {
        Mode::Local {
            database: self.paths.default_database(),
        }
    }
}

fn books() -> Books {
    let dir = TempDir::new().unwrap();
    let paths = AppPaths::at(dir.path());
    let bridge = Arc::new(Bridge::new().unwrap());
    let mode = Mode::Local {
        database: paths.default_database(),
    };
    bridge.block_on(async {
        let store = MemoryStore::new();
        let (backend, client, _) = connect(&mode, &store, None).await;
        let form = SetupForm {
            business_name: "Ferretería López".into(),
            base_currency: "MXN".into(),
            locale: "es".into(),
            username: OWNER.0.into(),
            display_name: "Daniel Suárez".into(),
            password: OWNER.1.into(),
            password_again: OWNER.1.into(),
        };
        setup(&client, &form).await.unwrap();
        for ((username, password), role) in [(BOOKKEEPER, Role::Bookkeeper), (VIEWER, Role::Viewer)]
        {
            let request = CreateUserRequest {
                username: username.into(),
                display_name: username.into(),
                password: password.into(),
                role,
            };
            client.create_user(&request).await.unwrap();
        }
        if let Some(Backend::Local(api)) = backend {
            api.stop().await.unwrap();
        }
    });
    Books {
        _dir: dir,
        paths,
        bridge,
    }
}

fn open(books: &Books, secrets: Arc<dyn SecretStore>) -> (AppWindow, Controller) {
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    let prefs = Prefs {
        mode: Some(books.mode()),
        ..Prefs::default()
    };
    let controller = Controller::install(
        &app,
        books.bridge.clone(),
        books.paths.clone(),
        prefs,
        Some(secrets),
    );
    (app, controller)
}

fn sign_in(app: &AppWindow, (username, password): (&str, &str)) {
    wait_for(app, StartupScreen::Login);
    fill(app, "User name", username);
    fill(app, "Password", password);
    press(app, "Sign in");
    wait_for(app, StartupScreen::Ready);
}

fn sign_out(app: &AppWindow) {
    press(app, "Sign out");
    wait_for(app, StartupScreen::Login);
}

fn selected(app: &AppWindow, label: &str) -> Option<bool> {
    find(app, AccessibleRole::Button, label).accessible_item_selected()
}

fn my_account_expanded(app: &AppWindow) -> Option<bool> {
    find(app, AccessibleRole::Button, "My account").accessible_expanded()
}

fn my_account_panels(app: &AppWindow) -> usize {
    ElementHandle::find_by_element_id(app, "Shell::my-account-panel").count()
}

#[test]
fn viewer_sees_no_write_actions() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));

        sign_in(&app, OWNER);
        for label in WRITE_SCREENS {
            assert!(has(&app, AccessibleRole::Button, label), "{label}");
        }
        assert_eq!(selected(&app, "Dashboard"), Some(true));
        assert_eq!(selected(&app, "Sales"), Some(false));
        press(&app, "Sales");
        assert_eq!(app.get_current_screen(), "sales");
        assert_eq!(selected(&app, "Sales"), Some(true));
        assert_eq!(selected(&app, "Dashboard"), Some(false));
        press(&app, "Reports");
        assert_eq!(selected(&app, "Reports"), Some(true));
        assert_eq!(selected(&app, "Sales"), Some(false));
        press(&app, "Reports");
        assert_eq!(selected(&app, "Reports"), Some(true));
        sign_out(&app);

        sign_in(&app, VIEWER);
        assert!(visible_text(&app, "Viewer"));
        assert_eq!(selected(&app, "Dashboard"), Some(true));
        assert_eq!(selected(&app, "Reports"), Some(false));
        for label in ["Dashboard", "Operations", "Reports", "Products"] {
            assert!(has(&app, AccessibleRole::Button, label), "{label}");
        }
        for label in WRITE_SCREENS {
            assert!(!has(&app, AccessibleRole::Button, label), "{label}");
        }
        assert!(!app.get_can_write());

        controller.shutdown();
    });
}

#[test]
fn every_role_has_my_account_entry() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));

        for user in [OWNER, BOOKKEEPER, VIEWER] {
            sign_in(&app, user);
            assert!(!app.get_my_account_open());
            assert_eq!(my_account_expanded(&app), Some(false));
            assert_eq!(my_account_panels(&app), 0);
            press(&app, "My account");
            assert!(app.get_my_account_open());
            assert_eq!(my_account_expanded(&app), Some(true));
            assert_eq!(my_account_panels(&app), 1);
            press(&app, "My account");
            assert!(!app.get_my_account_open());
            assert_eq!(my_account_expanded(&app), Some(false));
            assert_eq!(my_account_panels(&app), 0);
            press(&app, "My account");
            assert_eq!(my_account_panels(&app), 1);
            sign_out(&app);
            assert!(!app.get_my_account_open());
        }

        controller.shutdown();
    });
}

#[test]
fn switch_language_at_runtime() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));
        sign_in(&app, OWNER);
        assert!(has(&app, AccessibleRole::Button, "Sales"));

        press(&app, "Español");
        assert!(has(&app, AccessibleRole::Button, "Ventas"));
        assert!(!has(&app, AccessibleRole::Button, "Sales"));
        assert_eq!(Prefs::load(&books.paths).language.as_deref(), Some("es"));

        press(&app, "English");
        assert!(has(&app, AccessibleRole::Button, "Sales"));
        assert!(!has(&app, AccessibleRole::Button, "Ventas"));
        assert_eq!(Prefs::load(&books.paths).language.as_deref(), Some("en"));

        controller.shutdown();
    });
}

#[test]
fn about_is_reachable_from_the_header() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));
        sign_in(&app, VIEWER);

        press(&app, "About");
        assert_eq!(
            ElementHandle::find_by_element_type_name(&app, "AboutSlint").count(),
            1
        );
        assert!(visible_text(&app, env!("CARGO_PKG_VERSION")));
        assert!(visible_text(
            &app,
            &books.paths.data_dir.display().to_string()
        ));
        press(&app, "Close");
        assert_eq!(
            ElementHandle::find_by_element_type_name(&app, "AboutSlint").count(),
            0
        );

        controller.shutdown();
    });
}

#[test]
fn expired_session_returns_to_login() {
    on_ui_thread(|| {
        let books = books();
        let store = Arc::new(KeptStore::default());
        let (app, controller) = open(&books, store.clone());
        sign_in(&app, OWNER);
        let key = books.mode().secret_key();
        let client = controller.client().unwrap();
        let token = client.token().unwrap();
        assert_eq!(store.get(&key).unwrap(), Some(token.clone()));
        press(&app, "Help: Roles");
        assert_eq!(app.global::<Help>().get_open_topic(), "roles");

        let other = ApiClient::new(client.base_url()).unwrap();
        other.set_token(Some(token));
        books.bridge.block_on(other.logout()).unwrap();

        press(&app, "Refresh");
        wait_for(&app, StartupScreen::Login);
        assert!(visible_text(&app, "Your session has ended. Sign in again."));
        assert_eq!(store.get(&key).unwrap(), None);
        assert!(!visible_text(&app, "Ferretería López"));
        assert_eq!(app.global::<Help>().get_open_topic(), "");

        controller.shutdown();
    });
}

#[test]
fn viewer_has_no_catalog_write_actions() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));

        sign_in(&app, OWNER);
        press(&app, "Products");
        assert_eq!(app.get_current_screen(), "products");
        assert!(has(&app, AccessibleRole::Button, "New product"));
        assert!(has(&app, AccessibleRole::Button, "Edit"));
        press(&app, "Contacts");
        assert!(has(&app, AccessibleRole::Button, "New contact"));
        assert!(!has(&app, AccessibleRole::Button, "New product"));
        sign_out(&app);

        sign_in(&app, VIEWER);
        press(&app, "Products");
        assert_eq!(app.get_current_screen(), "products");
        assert!(has(&app, AccessibleRole::Button, "Serial numbers"));
        assert!(!has(&app, AccessibleRole::Button, "New product"));
        assert!(!has(&app, AccessibleRole::Button, "Edit"));
        press(&app, "Money accounts");
        assert!(!has(&app, AccessibleRole::Button, "New money account"));

        controller.shutdown();
    });
}

#[test]
fn owner_adds_a_product_once_from_the_catalog_screen() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));
        sign_in(&app, OWNER);
        press(&app, "Products");
        press(&app, "New product");
        fill(&app, "Name", "USB cable");
        fill(&app, "Unit of measure", "pza");
        press(&app, "Save");
        press(&app, "Save");
        let weak = app.as_weak();
        run_until(
            move || {
                weak.upgrade().is_some_and(|app| {
                    !app.get_busy() && app.global::<Catalogs>().get_active_rows().row_count() == 1
                })
            },
            WAIT,
        );
        let catalogs = app.global::<Catalogs>();
        assert!(!catalogs.get_form_open());
        assert_eq!(catalogs.get_errors().name, "");
        let client = controller.client().unwrap();
        let products = books.bridge.block_on(client.products()).unwrap().products;
        assert_eq!(products.len(), 1);
        assert_eq!(products[0].name, "USB cable");

        controller.shutdown();
    });
}
