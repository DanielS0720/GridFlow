use std::sync::Arc;

use gridflow_api::routes::operations::OperationsQuery;
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::files::FakePicker;
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::Prefs;
use gridflow_desktop::secrets::SecretStore;
use gridflow_desktop::{
    Adjustments, AppWindow, Catalogs, Dashboard, Documents, Maintenance, Messages, Operations,
    Reports, Settlements, StartupScreen, set_language,
};
use gridflow_store::{OperationKind, OperationStatus};
use i_slint_backend_testing::{AccessibleRole, ElementQuery};
use slint::platform::WindowEvent;
use slint::{ComponentHandle, LogicalPosition, Model, SharedString};
use tempfile::TempDir;

use super::common::{KeptStore, fill, has, on_ui_thread, press, visible_text, wait_for};
use super::dashboard::wait_until;

const BUSINESS: &str = "Ferretería López";
const PASSWORD: &str = "correct horse battery";

fn start(
    bridge: &Arc<Bridge>,
    paths: &AppPaths,
    prefs: Prefs,
    store: &Arc<KeptStore>,
) -> (AppWindow, Controller) {
    let app = AppWindow::new().unwrap();
    app.show().unwrap();
    app.window()
        .set_size(slint::LogicalSize::new(1280.0, 1400.0));
    let controller = Controller::install(
        &app,
        bridge.clone(),
        paths.clone(),
        prefs,
        Some(store.clone() as Arc<dyn SecretStore>),
    );
    (app, controller)
}

fn index_of(names: slint::ModelRc<SharedString>, name: &str) -> i32 {
    let position = names
        .iter()
        .position(|item| item == name || item.starts_with(&format!("{name} (")))
        .unwrap_or_else(|| panic!("no {name:?} in {:?}", names.iter().collect::<Vec<_>>()));
    i32::try_from(position).unwrap()
}

fn add_item(app: &AppWindow, new: &str, rows: usize, fields: impl FnOnce(&Catalogs)) {
    press(app, new);
    fields(&app.global::<Catalogs>());
    app.global::<Catalogs>().invoke_save();
    wait_until(app, move |app| {
        !app.get_busy() && app.global::<Catalogs>().get_active_rows().row_count() == rows
    });
}

fn document_line(app: &AppWindow, product: &str, quantity: &str, price: &str) {
    let documents = app.global::<Documents>();
    let index = index_of(documents.get_product_names(), product);
    documents.invoke_choose_line(0, "product".into(), index);
    documents.invoke_edit_line(0, "quantity".into(), quantity.into());
    documents.invoke_edit_line(0, "unit_price".into(), price.into());
}

fn post_document(app: &AppWindow, label: &str, recent: usize) {
    press(app, label);
    wait_until(app, move |app| {
        !app.get_busy() && app.global::<Documents>().get_recent_rows().row_count() == recent
    });
    assert_eq!(app.global::<Documents>().get_errors().form, "");
}

fn shrink_one(app: &AppWindow, post: &str) {
    let adjustments = app.global::<Adjustments>();
    let recent = adjustments.get_recent_rows().row_count() + 1;
    let index = index_of(adjustments.get_product_names(), "Taladro");
    adjustments.invoke_choose_product(0, index);
    adjustments.invoke_edit_line(0, "quantity".into(), "1".into());
    press(app, post);
    wait_until(app, move |app| {
        !app.get_busy() && app.global::<Adjustments>().get_recent_rows().row_count() == recent
    });
    assert_eq!(adjustments.get_posted_cost(), "900.00");
}

fn kpi_amounts(app: &AppWindow) -> Vec<String> {
    app.global::<Dashboard>()
        .get_kpis()
        .iter()
        .map(|kpi| kpi.amount.to_string())
        .collect()
}

fn hover_net(app: &AppWindow, diagram: &str) -> (String, String) {
    let view = ElementQuery::from_root(app)
        .match_accessible_role(AccessibleRole::Image)
        .match_accessible_label(diagram)
        .find_first()
        .unwrap();
    let width = view.size().width;
    wait_until(app, move |app| {
        let dashboard = app.global::<Dashboard>();
        dashboard.get_bands().row_count() > 0 && (dashboard.get_scene_width() - width).abs() < 1.0
    });
    let origin = view.absolute_position();
    let dashboard = app.global::<Dashboard>();
    for node in dashboard.get_nodes().iter() {
        dashboard.set_tooltip_visible(false);
        dashboard.set_tooltip_title("".into());
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(
                origin.x + node.x + node.w / 2.0,
                origin.y + node.y + node.h / 2.0,
            ),
        });
        wait_until(app, |app| {
            let dashboard = app.global::<Dashboard>();
            dashboard.get_tooltip_visible() && !dashboard.get_tooltip_title().is_empty()
        });
        let title = dashboard.get_tooltip_title().to_string();
        if title == "Utilidad neta" || title == "Pérdida neta" {
            return (title, dashboard.get_tooltip_amount().to_string());
        }
    }
    panic!("no net profit or net loss node");
}

fn count(bridge: &Bridge, controller: &Controller, status: OperationStatus) -> usize {
    let query = OperationsQuery {
        kind: Some(OperationKind::InventoryAdjustment),
        from: None,
        to: None,
        status: Some(status),
        contact_id: None,
        limit: None,
        cursor: None,
    };
    let client = controller.client().unwrap();
    bridge
        .block_on(client.operations(&query))
        .unwrap()
        .operations
        .len()
}

#[test]
fn first_start_to_backup_and_back() {
    on_ui_thread(|| {
        let dir = TempDir::new().unwrap();
        let saved = TempDir::new().unwrap();
        let pdf = saved.path().join("estado.pdf");
        let backup = saved.path().join("respaldo.db");
        let paths = AppPaths::at(dir.path());
        let bridge = Arc::new(Bridge::new().unwrap());
        let store = Arc::new(KeptStore::default());
        let prefs = Prefs {
            language: Some("es".into()),
            ..Prefs::default()
        };
        let (app, controller) = start(&bridge, &paths, prefs, &store);
        set_language("es");
        app.set_language("es".into());
        controller.set_file_picker(Arc::new(FakePicker::new(Some(pdf.clone()), None)));

        wait_for(&app, StartupScreen::Mode);
        press(&app, "Usar esta computadora");
        wait_for(&app, StartupScreen::Setup);
        assert_eq!(app.get_setup_base_currency(), "MXN");
        assert_eq!(app.get_setup_locale_index(), 0);
        fill(&app, "Nombre del negocio", BUSINESS);
        fill(&app, "Tu nombre de usuario", "daniel");
        fill(&app, "Tu nombre", "Daniel Suárez");
        fill(&app, "Contraseña", PASSWORD);
        fill(&app, "Repite la contraseña", PASSWORD);
        press(&app, "Crear negocio");
        wait_for(&app, StartupScreen::Ready);
        press(&app, "Cerrar sesión");
        wait_for(&app, StartupScreen::Login);
        fill(&app, "Contraseña", PASSWORD);
        press(&app, "Iniciar sesión");
        wait_for(&app, StartupScreen::Ready);
        assert!(visible_text(&app, BUSINESS));

        press(&app, "Productos");
        wait_until(&app, |app| !app.get_busy());
        add_item(&app, "Nuevo producto", 1, |form| {
            form.set_name("Taladro".into());
            form.set_unit("pza".into());
        });
        add_item(&app, "Nuevo producto", 2, |form| {
            form.set_name("Generador".into());
            form.set_unit("pza".into());
            form.set_serial_tracked(true);
        });
        let client = controller.client().unwrap();
        let products = bridge.block_on(client.products()).unwrap().products;
        let tracked: Vec<bool> = products.iter().map(|p| p.serial_tracked).collect();
        assert_eq!(tracked.iter().filter(|t| **t).count(), 1);
        press(&app, "Contactos");
        wait_until(&app, |app| !app.get_busy());
        add_item(&app, "Nuevo contacto", 1, |form| {
            form.set_name("Constructora Ruiz".into());
            form.set_kind_index(0);
        });
        add_item(&app, "Nuevo contacto", 2, |form| {
            form.set_name("Importadora Norte".into());
            form.set_kind_index(1);
        });
        press(&app, "Cuentas de dinero");
        wait_until(&app, |app| !app.get_busy());
        add_item(&app, "Nueva cuenta de dinero", 1, |form| {
            form.set_name("Banco".into());
            form.set_kind_index(1);
            form.set_currency("MXN".into());
        });

        let documents = app.global::<Documents>();
        press(&app, "Compras");
        wait_until(&app, |app| {
            let documents = app.global::<Documents>();
            documents.get_product_names().row_count() == 3
                && documents.get_contact_names().row_count() == 2
        });
        fill(&app, "Moneda", "USD");
        assert!(documents.get_foreign());
        fill(&app, "Tipo de cambio a MXN", "18.00");
        documents.set_contact_index(1);
        documents.invoke_header_edited("contact".into());
        documents.set_payment_index(1);
        documents.invoke_header_edited("payment".into());
        document_line(&app, "Taladro", "10", "50.00");
        assert_eq!(documents.get_subtotal_text(), "500.00");
        post_document(&app, "Registrar compra", 1);

        press(&app, "Ventas");
        wait_until(&app, |app| {
            let documents = app.global::<Documents>();
            documents.get_product_names().row_count() == 3
                && documents.get_account_names().row_count() == 1
        });
        assert!(!documents.get_foreign());
        document_line(&app, "Taladro", "1", "1,500.00");
        let cash = documents.get_subtotal_text();
        post_document(&app, "Registrar venta", 1);
        documents.set_contact_index(1);
        documents.invoke_header_edited("contact".into());
        documents.set_payment_index(1);
        documents.invoke_header_edited("payment".into());
        document_line(&app, "Taladro", "1", "2,000.00");
        let credit = documents.get_subtotal_text();
        assert_eq!((cash.as_str(), credit.as_str()), ("1,500.00", "2,000.00"));
        post_document(&app, "Registrar venta", 2);

        press(&app, "Cobros y pagos");
        wait_until(&app, |app| {
            app.global::<Settlements>().get_items().row_count() == 1
        });
        let settlements = app.global::<Settlements>();
        settlements.invoke_edit_item(0, "1,000.00".into());
        press(&app, "Registrar cobro");
        wait_until(&app, |app| {
            !app.get_busy() && app.global::<Settlements>().get_recent_rows().row_count() == 1
        });
        assert_eq!(settlements.get_errors().form, "");

        press(&app, "Ajustes de inventario");
        wait_until(&app, |app| {
            app.global::<Adjustments>().get_product_names().row_count() == 3
        });
        shrink_one(&app, "Registrar ajuste");

        press(&app, "Gastos");
        wait_until(&app, |app| {
            app.global::<Documents>().get_category_names().row_count() > 1
        });
        let rent = index_of(documents.get_category_names(), "Renta");
        documents.invoke_choose_line(0, "category".into(), rent);
        fill(&app, "Descripción, línea 1", "Renta de diciembre");
        fill(&app, "Monto, línea 1", "500.00");
        post_document(&app, "Registrar gasto", 1);

        press(&app, "Tablero");
        wait_until(&app, |app| {
            let dashboard = app.global::<Dashboard>();
            dashboard.get_bands().row_count() > 0
                && dashboard
                    .get_kpis()
                    .row_data(0)
                    .is_some_and(|kpi| kpi.amount == "$3,500.00")
        });
        let dashboard = app.global::<Dashboard>();
        let kpis = kpi_amounts(&app);
        assert_eq!(dashboard.get_kpis().row_data(0).unwrap().key, "revenue");
        let net = dashboard.get_kpis().row_data(3).unwrap();
        assert_eq!(net.key, "net_profit");
        let (title, amount) = hover_net(&app, "Diagrama de flujo");
        assert_eq!(title, "Utilidad neta");
        assert_eq!(amount, net.amount.as_str());
        assert_eq!(amount, "$300.00");

        press(&app, "Reportes");
        wait_until(&app, |app| app.global::<Reports>().get_loaded());
        let reports = app.global::<Reports>();
        assert_eq!(reports.get_title(), "Estado de resultados");
        let totals: Vec<String> = reports
            .get_kpis()
            .iter()
            .map(|kpi| kpi.amount.to_string())
            .collect();
        assert_eq!(totals, kpis);
        press(&app, "Descargar PDF");
        wait_until(&app, |app| app.global::<Reports>().get_saved_path() != "");
        assert!(std::fs::read(&pdf).unwrap().starts_with(b"%PDF"));

        press(&app, "English");
        assert!(has(&app, AccessibleRole::Button, "Sales"));
        assert!(!has(&app, AccessibleRole::Button, "Ventas"));
        press(&app, "Dashboard");
        wait_until(&app, |app| {
            app.global::<Dashboard>()
                .get_kpis()
                .row_data(0)
                .is_some_and(|kpi| kpi.label == "Revenue")
        });
        assert_eq!(kpi_amounts(&app), kpis);

        press(&app, "Operations");
        let adjustment = app
            .global::<Messages>()
            .invoke_kind_text("inventory_adjustment".into());
        wait_until(&app, |app| {
            app.global::<Operations>().get_rows().row_count() == 6
        });
        let operations = app.global::<Operations>();
        let rows = operations.get_rows();
        let row = (0..rows.row_count())
            .find(|row| {
                rows.row_data(*row)
                    .and_then(|cells| cells.row_data(1))
                    .is_some_and(|cell| cell.text == adjustment)
            })
            .unwrap();
        operations.invoke_select_row(i32::try_from(row).unwrap());
        wait_until(&app, |app| {
            let operations = app.global::<Operations>();
            operations.get_has_detail() && operations.get_kind() == "inventory_adjustment"
        });
        assert!(!operations.get_can_correct());
        press(&app, "Cancel operation");
        press(&app, "Yes, cancel it");
        wait_until(&app, |app| app.global::<Operations>().get_result() != "");
        press(&app, "Inventory adjustments");
        wait_until(&app, |app| {
            app.global::<Adjustments>().get_product_names().row_count() == 3
        });
        shrink_one(&app, "Post adjustment");
        assert_eq!(count(&bridge, &controller, OperationStatus::Active), 1);
        assert_eq!(count(&bridge, &controller, OperationStatus::Cancelled), 1);

        controller.set_file_picker(Arc::new(FakePicker::new(Some(backup.clone()), None)));
        press(&app, "Settings");
        press(&app, "Backup and sessions");
        wait_until(&app, |app| {
            app.global::<Maintenance>().get_sessions_loaded()
        });
        press(&app, "Make a backup…");
        wait_until(&app, |app| {
            app.global::<Maintenance>().get_backup_status() == "saved"
        });
        assert!(
            std::fs::read(&backup)
                .unwrap()
                .starts_with(b"SQLite format 3\0")
        );

        drop(app);
        controller.shutdown();
        let (app, controller) = start(&bridge, &paths, Prefs::load(&paths), &store);
        wait_for(&app, StartupScreen::Ready);
        assert!(visible_text(&app, BUSINESS));
        press(&app, "Sign out");
        wait_for(&app, StartupScreen::Login);
        drop(app);
        controller.shutdown();

        let (app, controller) = start(&bridge, &paths, Prefs::load(&paths), &store);
        wait_for(&app, StartupScreen::Login);
        assert!(!visible_text(&app, BUSINESS));
        drop(app);
        controller.shutdown();
    });
}
