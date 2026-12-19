use std::sync::Arc;

use gridflow_core::Currency;
use gridflow_desktop::bridge::Bridge;
use gridflow_desktop::controller::Controller;
use gridflow_desktop::controller::catalogs::{ProductForm, create_product};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, LineForm, PaymentForm, TaxChoice, post_document,
};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_desktop::{AppWindow, Dashboard, NodeItem, StartupScreen};
use gridflow_store::ProductKind;
use i_slint_backend_testing::{AccessibleRole, ElementQuery};
use slint::platform::WindowEvent;
use slint::{Color, ComponentHandle, LogicalPosition, Model};
use tempfile::TempDir;

use super::common::{WAIT, fill, on_ui_thread, press, run_until, wait_for};

const GREEN: Color = Color::from_rgb_u8(0x2E, 0x7D, 0x32);

pub(super) fn books() -> (TempDir, AppPaths, Arc<Bridge>) {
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
            username: "daniel".into(),
            display_name: "Daniel Suárez".into(),
            password: "correct horse battery".into(),
            password_again: "correct horse battery".into(),
        };
        let client = setup(&client, &form).await.unwrap().client;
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
            &client,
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
        let sale = DocumentForm {
            kind: DocumentKind::Sale,
            date: chrono::Local::now().date_naive().to_string(),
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
                unit_price: "1,000.00".into(),
                tax: TaxChoice::Exempt,
                serials: Vec::new(),
            }],
        };
        let products = client.products().await.unwrap().products;
        let mxn = Currency::parse("MXN").unwrap();
        post_document(&client, &sale, mxn, &products, &[])
            .await
            .unwrap();
        if let Some(Backend::Local(api)) = backend {
            api.stop().await.unwrap();
        }
    });
    (dir, paths, bridge)
}

pub(super) fn wait_until(app: &AppWindow, test: impl Fn(&AppWindow) -> bool + 'static) {
    let weak = app.as_weak();
    run_until(move || weak.upgrade().is_some_and(|app| test(&app)), WAIT);
}

#[test]
fn dashboard_shows_kpis_and_hover_tooltip() {
    on_ui_thread(|| {
        let (_dir, paths, bridge) = books();
        let app = AppWindow::new().unwrap();
        app.show().unwrap();
        app.window()
            .set_size(slint::LogicalSize::new(1280.0, 720.0));
        let prefs = Prefs {
            mode: Some(Mode::Local {
                database: paths.default_database(),
            }),
            ..Prefs::default()
        };
        let controller = Controller::install(
            &app,
            bridge,
            paths,
            prefs,
            Some(Arc::new(MemoryStore::new())),
        );
        wait_for(&app, StartupScreen::Login);
        fill(&app, "User name", "daniel");
        fill(&app, "Password", "correct horse battery");
        press(&app, "Sign in");
        wait_for(&app, StartupScreen::Ready);

        wait_until(&app, |app| {
            let dashboard = app.global::<Dashboard>();
            dashboard.get_kpis().row_count() == 4
        });
        let view = ElementQuery::from_root(&app)
            .match_accessible_role(AccessibleRole::Image)
            .match_accessible_label("Flow diagram")
            .find_first()
            .unwrap();
        wait_until(&app, |app| {
            app.global::<Dashboard>().get_bands().row_count() > 0
        });
        let dashboard = app.global::<Dashboard>();
        let revenue = dashboard.get_kpis().row_data(0).unwrap();
        assert_eq!(revenue.label, "Revenue");
        assert_eq!(revenue.amount, "$1,000.00");
        assert_eq!(dashboard.get_message(), "");
        assert!(!dashboard.get_tooltip_visible());

        let net: NodeItem = dashboard
            .get_nodes()
            .iter()
            .filter(|node| node.color == GREEN)
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap();
        let origin = view.absolute_position();
        let position = LogicalPosition::new(
            origin.x + net.x + net.w / 2.0,
            origin.y + net.y + net.h / 2.0,
        );
        app.window()
            .dispatch_event(WindowEvent::PointerMoved { position });
        wait_until(&app, |app| app.global::<Dashboard>().get_tooltip_visible());
        assert_eq!(dashboard.get_tooltip_title(), "Net profit");
        assert_eq!(dashboard.get_tooltip_amount(), "$1,000.00");
        assert_eq!(dashboard.get_tooltip_share(), "100.0%");

        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(origin.x + 2.0, origin.y + 2.0),
        });
        wait_until(&app, |app| !app.global::<Dashboard>().get_tooltip_visible());

        press(&app, "Español");
        wait_until(&app, |app| {
            app.global::<Dashboard>()
                .get_kpis()
                .row_data(0)
                .is_some_and(|kpi| kpi.label == "Ingresos")
        });
        assert_eq!(dashboard.get_kpis().row_count(), 4);

        drop(app);
        controller.shutdown();
    });
}
