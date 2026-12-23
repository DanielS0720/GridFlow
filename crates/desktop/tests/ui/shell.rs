use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use gridflow_api::routes::users::CreateUserRequest;
use gridflow_client::ApiClient;
use gridflow_core::CategoryLevel;
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::controller::catalogs::{
    Catalog, CategoryForm, ProductForm, create_category, create_product, kind_keys, update_category,
};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::{MemoryStore, SecretStore};
use gridflow_desktop::{
    AppWindow, Catalogs, Help, Messages, MyAccount, Settings, StartupScreen, Users,
};
use gridflow_store::{ProductKind, Role};
use i_slint_backend_testing::{AccessibleRole, ElementHandle};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle, Model};
use tempfile::TempDir;

use super::common::{
    KeptStore, WAIT, fill, find, has, on_ui_thread, press, run_until, visible_text, wait_for,
    wait_until,
};

const OWNER: (&str, &str) = ("daniel", "correct horse battery");
const BOOKKEEPER: (&str, &str) = ("maria", "another good password");
const VIEWER: (&str, &str) = ("luis", "a third good password");

const OPEN_FAILED: &str = "The folder could not be opened. Its path is above: open it by hand.";
const NOTICES_FAILED: &str =
    "The licences could not be opened. Open this file by hand: notices.html";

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
            setup_code: None,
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
fn about_opens_the_log_folder() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));
        let opened = Arc::new(Mutex::new(Vec::new()));
        let seen = opened.clone();
        controller.set_path_opener(Arc::new(move |folder| {
            let mut seen = seen.lock().unwrap();
            seen.push(folder.to_path_buf());
            if seen.len() == 1 {
                Ok(())
            } else {
                Err(std::io::ErrorKind::NotFound.into())
            }
        }));
        sign_in(&app, VIEWER);

        press(&app, "About");
        assert!(has(&app, AccessibleRole::Button, "Open the data folder"));
        app.set_has_log_file(true);
        press(&app, "Open the log folder");
        assert!(!visible_text(&app, OPEN_FAILED));
        press(&app, "Open the log folder");
        assert!(visible_text(&app, OPEN_FAILED));
        assert_eq!(
            *opened.lock().unwrap(),
            [books.paths.data_dir.clone(), books.paths.data_dir.clone()]
        );

        controller.shutdown();
    });
}

#[test]
fn about_opens_the_third_party_licences_of_a_package() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));
        let opened = Arc::new(Mutex::new(Vec::new()));
        let seen = opened.clone();
        controller.set_path_opener(Arc::new(move |file| {
            let mut seen = seen.lock().unwrap();
            seen.push(file.to_path_buf());
            if seen.len() == 1 {
                Ok(())
            } else {
                Err(std::io::ErrorKind::NotFound.into())
            }
        }));
        sign_in(&app, VIEWER);

        press(&app, "About");
        assert!(!has(&app, AccessibleRole::Button, "Third-party licences"));
        app.set_notices_file("notices.html".into());
        press(&app, "Third-party licences");
        assert!(!visible_text(&app, NOTICES_FAILED));
        press(&app, "Third-party licences");
        assert!(visible_text(&app, NOTICES_FAILED));
        let notices = PathBuf::from("notices.html");
        assert_eq!(*opened.lock().unwrap(), [notices.clone(), notices]);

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

        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
        press(&app, "New product");
        press(&app, "Save");
        wait_until(&app, |app| {
            !app.get_busy() && app.global::<Catalogs>().get_errors().unit == "required"
        });
        for label in ["Save", "Edit", "Serial numbers"] {
            in_view(&app, label);
        }
        fill(&app, "Name", "HDMI cable");
        find(&app, AccessibleRole::Checkbox, "Show inactive").invoke_accessible_default_action();
        for label in ["Save", "Edit", "Serial numbers", "Edit inactive"] {
            in_view(&app, label);
        }

        controller.shutdown();
    });
}

fn wait_rows(app: &AppWindow, rows: usize) {
    wait_until(app, move |app| {
        !app.get_busy() && app.global::<Catalogs>().get_active_rows().row_count() == rows
    });
}

fn add_product(books: &Books, controller: &Controller, name: &str, category: Option<uuid::Uuid>) {
    let client = controller.client().unwrap();
    let form = ProductForm {
        name: name.into(),
        unit: "pza".into(),
        revenue_category_id: category,
        ..ProductForm::default()
    };
    books
        .bridge
        .block_on(create_product(&client, &form))
        .unwrap();
}

#[test]
fn stale_selection_is_never_edited() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));
        sign_in(&app, OWNER);
        add_product(&books, &controller, "USB cable", None);
        add_product(&books, &controller, "HDMI cable", None);
        press(&app, "Products");
        wait_rows(&app, 2);
        let catalogs = app.global::<Catalogs>();

        catalogs.invoke_select(false, 1);
        assert!(catalogs.get_active_selected());
        press(&app, "Contacts");
        press(&app, "Products");
        wait_rows(&app, 2);
        assert!(!catalogs.get_active_selected());
        catalogs.invoke_edit_item(false);
        assert!(!catalogs.get_form_open());

        catalogs.invoke_select(false, 1);
        let epoch = catalogs.get_selection_epoch();
        press(&app, "Refresh");
        wait_until(&app, move |app| {
            !app.get_busy() && app.global::<Catalogs>().get_selection_epoch() != epoch
        });
        assert!(!catalogs.get_active_selected());
        catalogs.invoke_edit_item(false);
        assert!(!catalogs.get_form_open());

        catalogs.invoke_select(false, 0);
        catalogs.invoke_edit_item(false);
        assert!(catalogs.get_form_open());
        assert_eq!(catalogs.get_name(), "USB cable");

        controller.shutdown();
    });
}

#[test]
fn kind_drop_down_follows_the_rust_order() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));
        sign_in(&app, OWNER);
        let catalogs = app.global::<Catalogs>();
        let messages = app.global::<Messages>();
        for (label, catalog) in [
            ("Products", Catalog::Products),
            ("Categories", Catalog::Categories),
            ("Contacts", Catalog::Contacts),
            ("Money accounts", Catalog::MoneyAccounts),
        ] {
            press(&app, label);
            let shown: Vec<String> = catalogs
                .get_kind_names()
                .iter()
                .map(|name| name.to_string())
                .collect();
            let expected: Vec<String> = kind_keys(catalog)
                .into_iter()
                .map(|key| messages.invoke_label_text(key.into()).to_string())
                .collect();
            assert_eq!(shown, expected, "{label}");
        }

        press(&app, "Products");
        assert_eq!(
            catalogs
                .get_kind_names()
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>(),
            ["Resale", "Raw material", "Finished good", "Service"]
        );
        wait_rows(&app, 0);
        press(&app, "New product");
        assert_eq!(catalogs.get_unit(), "");
        find(&app, AccessibleRole::Combobox, "Kind").invoke_accessible_expand_action();
        for unit in ["kg", "pza"] {
            app.window().dispatch_event(WindowEvent::KeyPressed {
                text: Key::DownArrow.into(),
            });
            assert_eq!(catalogs.get_unit(), unit);
        }
        app.window().dispatch_event(WindowEvent::KeyPressed {
            text: Key::Return.into(),
        });
        press(&app, "Use mL as the unit");
        assert_eq!(catalogs.get_unit(), "mL");
        catalogs.invoke_kind_chosen();
        assert_eq!(catalogs.get_unit(), "mL");
        assert!(has(&app, AccessibleRole::Button, "Help: Units of measure"));
        fill(&app, "Name", "Installation");
        fill(&app, "Unit of measure", "hr");
        catalogs.set_kind_index(3);
        catalogs.invoke_kind_chosen();
        press(&app, "Save");
        wait_rows(&app, 1);
        let client = controller.client().unwrap();
        let products = books.bridge.block_on(client.products()).unwrap().products;
        assert_eq!(products[0].kind, ProductKind::Service);
        assert_eq!(products[0].unit, "hr");

        catalogs.invoke_select(false, 0);
        catalogs.invoke_edit_item(false);
        catalogs.invoke_kind_chosen();
        assert_eq!(catalogs.get_unit(), "hr");
        assert!(!has(&app, AccessibleRole::Button, "Use mL as the unit"));

        controller.shutdown();
    });
}

#[test]
fn inactive_revenue_category_is_shown_and_can_be_cleared() {
    on_ui_thread(|| {
        let books = books();
        let (app, controller) = open(&books, Arc::new(MemoryStore::new()));
        sign_in(&app, OWNER);
        let client = controller.client().unwrap();
        let category = books
            .bridge
            .block_on(create_category(
                &client,
                &CategoryForm {
                    name: "Ventas web".into(),
                    level: CategoryLevel::Revenue,
                    active: true,
                },
            ))
            .unwrap();
        add_product(&books, &controller, "USB cable", Some(category));
        let current = books
            .bridge
            .block_on(client.categories())
            .unwrap()
            .categories
            .into_iter()
            .find(|c| c.id == category)
            .unwrap();
        let mut off = CategoryForm::from_dto(&current);
        off.active = false;
        books
            .bridge
            .block_on(update_category(&client, &current, &off))
            .unwrap();

        press(&app, "Products");
        wait_rows(&app, 1);
        let catalogs = app.global::<Catalogs>();
        catalogs.invoke_select(false, 0);
        catalogs.invoke_edit_item(false);
        let names: Vec<String> = catalogs
            .get_category_names()
            .iter()
            .map(|name| name.to_string())
            .collect();
        assert_eq!(
            names.last().map(String::as_str),
            Some("Ventas web (inactive)")
        );
        assert_eq!(
            usize::try_from(catalogs.get_category_index()).unwrap(),
            names.len() - 1
        );

        press(&app, "Refresh");
        wait_until(&app, |app| !app.get_busy());
        wait_rows(&app, 1);
        assert_eq!(
            usize::try_from(catalogs.get_category_index()).unwrap(),
            names.len() - 1
        );

        catalogs.set_category_index(0);
        press(&app, "Save");
        wait_until(&app, |app| {
            !app.get_busy() && !app.global::<Catalogs>().get_form_open()
        });
        let products = books.bridge.block_on(client.products()).unwrap().products;
        assert_eq!(products[0].revenue_category_id, None);

        controller.shutdown();
    });
}

fn in_view(app: &AppWindow, label: &str) {
    let button = find(app, AccessibleRole::Button, label);
    let (at, extent) = (button.absolute_position(), button.size());
    let size = app.window().size().to_logical(app.window().scale_factor());
    assert!(
        at.x >= 0.0
            && at.y >= 0.0
            && at.x + extent.width <= size.width
            && at.y + extent.height <= size.height,
        "{label} is outside the window"
    );
}

#[test]
fn users_footer_and_my_account_panel_fit_the_smallest_window() {
    on_ui_thread(|| {
        let books = books();
        let store = Arc::new(KeptStore::default());
        let (app, controller) = open(&books, store.clone());
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
        let key = books.mode().secret_key();
        let settings = app.global::<Settings>();
        assert_eq!(settings.invoke_long_date(31, 3, 2026), "March 31, 2026");
        gridflow_desktop::set_language("es");
        assert_eq!(
            settings.invoke_long_date(31, 3, 2026),
            "31 de marzo de 2026"
        );
        gridflow_desktop::set_language("en");

        sign_in(&app, BOOKKEEPER);
        press(&app, "My account");
        wait_until(&app, |app| app.global::<MyAccount>().get_loaded());
        assert!(visible_text(
            &app,
            "Only an owner changes passwords; ask an owner if you need yours changed"
        ));
        assert!(!has(&app, AccessibleRole::Button, "Open Users"));
        assert_eq!(app.global::<MyAccount>().get_sessions().row_count(), 1);
        find(
            &app,
            AccessibleRole::Checkbox,
            "GPU acceleration (graphics card)",
        )
        .invoke_accessible_default_action();
        assert!(Prefs::load(&books.paths).gpu_renderer);
        assert!(store.get(&key).unwrap().is_some());
        in_view(&app, "Close and sign out");
        press(&app, "Close and sign out");
        wait_for(&app, StartupScreen::Login);
        assert_eq!(app.get_login_notice(), "session_ended");
        assert_eq!(store.get(&key).unwrap(), None);

        sign_in(&app, OWNER);
        press(&app, "Users");
        wait_until(&app, |app| app.global::<Users>().get_loaded());
        in_view(&app, "Add user");
        assert_eq!(app.global::<Users>().get_rows().row_count(), 3);
        find(&app, AccessibleRole::Checkbox, "Daniel Suárez is active")
            .invoke_accessible_default_action();
        assert!(app.global::<Users>().get_own_confirming());
        press(&app, "Keep it");
        wait_until(&app, |app| {
            !app.global::<Users>().get_own_confirming()
                && app
                    .global::<Users>()
                    .get_rows()
                    .row_data(0)
                    .is_some_and(|row| row.active)
        });
        assert_eq!(app.get_screen(), StartupScreen::Ready);
        press(&app, "My account");
        wait_until(&app, |app| app.global::<MyAccount>().get_loaded());
        assert!(app.global::<MyAccount>().get_show_users_link());
        assert!(has(&app, AccessibleRole::Button, "Open Users"));
        in_view(&app, "Add user");
        press(&app, "New password for Daniel Suárez");
        fill(&app, "New password", "my own new password");
        fill(&app, "New password again", "my own new password");
        press(&app, "Set password");
        assert!(app.global::<Users>().get_reset_confirming());
        press(&app, "Yes, set the password");
        wait_for(&app, StartupScreen::Login);
        assert_eq!(app.get_login_notice(), "password_changed");
        assert_eq!(store.get(&key).unwrap(), None);
        sign_in(&app, ("daniel", "my own new password"));

        controller.shutdown();
    });
}
