use chrono::NaiveDate;
use gridflow_api::reports::i18n::Lang;
use gridflow_api::reports::svg::cut;
use gridflow_client::ApiClient;
use gridflow_core::sankey::LayoutOptions;
use gridflow_core::{CategoryLevel, Currency};
use gridflow_desktop::controller::catalogs::{
    CategoryForm, ProductForm, create_category, create_product,
};
use gridflow_desktop::controller::dashboard::{DashboardView, dashboard};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, ExpenseForm, ExpenseLineForm, LineForm, PaymentForm,
    TaxChoice, post_document, post_expense,
};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::prefs::Mode;
use gridflow_desktop::sankey_view::{NodeItem, SankeyScene};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::ProductKind;
use slint::Color;
use tempfile::TempDir;
use uuid::Uuid;

const MARCH: &str = "2026-03-10";
const FEBRUARY: &str = "2026-02-10";
const RED: Color = Color::from_rgb_u8(0xC6, 0x28, 0x28);
const GREEN: Color = Color::from_rgb_u8(0x2E, 0x7D, 0x32);

struct Books {
    _dir: TempDir,
    backend: Option<Backend>,
    client: ApiClient,
    service: Uuid,
    services: Uuid,
}

impl Books {
    async fn close(self) {
        if let Some(Backend::Local(api)) = self.backend {
            api.stop().await.unwrap();
        }
    }

    async fn category(&self, name: &str) -> Uuid {
        self.client
            .categories()
            .await
            .unwrap()
            .categories
            .into_iter()
            .find(|category| category.name == name)
            .unwrap()
            .id
    }

    async fn new_expense_category(&self, name: &str) -> Uuid {
        let form = CategoryForm {
            name: name.into(),
            level: CategoryLevel::OperatingExpenses,
            active: true,
        };
        create_category(&self.client, &form).await.unwrap()
    }

    async fn sale(&self, date: &str, amount: &str) {
        let form = DocumentForm {
            kind: DocumentKind::Sale,
            date: date.into(),
            contact_id: None,
            currency: "MXN".into(),
            rate: String::new(),
            memo: String::new(),
            payment: credit(),
            lines: vec![LineForm {
                product_id: Some(self.service),
                quantity: "1".into(),
                unit_price: amount.into(),
                tax: TaxChoice::Exempt,
                serials: Vec::new(),
            }],
        };
        let products = self.client.products().await.unwrap().products;
        post_document(&self.client, DraftKey::new(), &form, mxn(), &products, &[])
            .await
            .unwrap();
    }

    async fn expense(&self, date: &str, lines: &[(Uuid, &str)]) {
        let form = ExpenseForm {
            date: date.into(),
            contact_id: None,
            currency: "MXN".into(),
            rate: String::new(),
            memo: String::new(),
            payment: credit(),
            lines: lines
                .iter()
                .map(|(category, amount)| ExpenseLineForm {
                    category_id: Some(*category),
                    description: "Gasto".into(),
                    subtotal: (*amount).into(),
                    tax: TaxChoice::Exempt,
                })
                .collect(),
        };
        post_expense(&self.client, DraftKey::new(), &form, mxn(), &[])
            .await
            .unwrap();
    }

    async fn view(&self, today: &str) -> DashboardView {
        dashboard(&self.client, day(today), Lang::En).await.unwrap()
    }

    async fn svg(&self, query: &str) -> String {
        let url = self
            .client
            .base_url()
            .join(&format!(
                "api/v1/reports/income-statement/sankey.svg?{query}"
            ))
            .unwrap();
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(url)
            .bearer_auth(self.client.token().unwrap())
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .text()
            .await
            .unwrap()
    }
}

async fn books() -> Books {
    let dir = TempDir::new().unwrap();
    let mode = Mode::Local {
        database: dir.path().join("books.db"),
    };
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
        setup_code: None,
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
    Books {
        _dir: dir,
        backend,
        client,
        service,
        services,
    }
}

fn credit() -> PaymentForm {
    PaymentForm::Credit {
        due_date: String::new(),
    }
}

fn mxn() -> Currency {
    Currency::parse("MXN").unwrap()
}

fn day(text: &str) -> NaiveDate {
    NaiveDate::parse_from_str(text, "%Y-%m-%d").unwrap()
}

fn index(view: &DashboardView, id: &str) -> usize {
    view.scene_report
        .sankey
        .nodes
        .iter()
        .position(|node| node.id == id)
        .unwrap_or_else(|| panic!("no node {id}"))
}

fn centre(node: &NodeItem) -> (f32, f32) {
    (node.x + node.w / 2.0, node.y + node.h / 2.0)
}

fn hex(color: Color) -> String {
    format!(
        "#{:02X}{:02X}{:02X}",
        color.red(),
        color.green(),
        color.blue()
    )
}

fn attribute<'a>(line: &'a str, name: &str) -> &'a str {
    line.split(&format!(" {name}=\""))
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
}

async fn march(books: &Books) {
    let rent = books.category("Renta").await;
    let ads = books.category("Publicidad").await;
    let paper = books.category("Papelería y oficina").await;
    let fees = books.category("Comisiones bancarias").await;
    books.sale(MARCH, "100,000.00").await;
    books
        .expense(
            MARCH,
            &[
                (rent, "30,000.00"),
                (ads, "5,000.00"),
                (paper, "300.00"),
                (fees, "200.00"),
            ],
        )
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scene_paths_equal_the_api_svg() {
    let books = books().await;
    march(&books).await;
    let view = books.view("2026-03-20").await;
    let scene = SankeyScene::build(&view.scene_report, 1200, 600).unwrap();
    let svg = books
        .svg("period=month&year=2026&month=3&lang=en&width=1200&height=600")
        .await;

    let paths: Vec<&str> = svg
        .lines()
        .filter(|line| line.starts_with("<path "))
        .map(|line| attribute(line, "d"))
        .collect();
    let bands: Vec<&str> = scene.bands.iter().map(|band| band.path.as_str()).collect();
    assert!(bands.len() >= 5, "{bands:?}");
    assert_eq!(bands, paths);
    let fills: Vec<&str> = svg
        .lines()
        .filter(|line| line.starts_with("<path "))
        .map(|line| attribute(line, "fill"))
        .collect();
    let colours: Vec<String> = scene.bands.iter().map(|band| hex(band.color)).collect();
    assert_eq!(colours, fills);
    assert!(scene.bands.iter().all(|band| band.opacity == 0.35));

    let rects: Vec<&str> = svg
        .lines()
        .filter(|line| line.starts_with("<rect "))
        .skip(1)
        .collect();
    assert_eq!(rects.len(), scene.nodes.len());
    for (rect, node) in rects.iter().zip(&scene.nodes) {
        assert_eq!(attribute(rect, "x"), format!("{:.2}", node.x));
        assert_eq!(attribute(rect, "y"), format!("{:.2}", node.y));
        assert_eq!(attribute(rect, "width"), format!("{:.2}", node.w));
        assert_eq!(attribute(rect, "height"), format!("{:.2}", node.h));
        assert_eq!(attribute(rect, "fill"), hex(node.color));
    }
    let visible = scene.labels.iter().filter(|label| label.visible).count();
    assert_eq!(svg.matches("<text ").count(), 2 * visible);
    for label in scene.labels.iter().filter(|label| label.visible) {
        assert!(
            svg.contains(&format!(">{}</text>", label.name)),
            "{}",
            label.name
        );
        assert!(
            svg.contains(&format!(">{}</text>", label.amount)),
            "{}",
            label.amount
        );
    }
    assert_eq!((scene.width, scene.height), (1200.0, 600.0));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hover_names_node_and_band() {
    let books = books().await;
    march(&books).await;
    let view = books.view("2026-03-20").await;
    let scene = SankeyScene::build(&view.scene_report, 1200, 600).unwrap();

    let revenue = &scene.nodes[index(&view, "revenue")];
    let (x, y) = centre(revenue);
    let tooltip = scene.hover(x, y).unwrap();
    assert_eq!(tooltip.title, "Revenue");
    assert_eq!(tooltip.amount, "$100,000.00");
    assert_eq!(tooltip.share_of_revenue.as_deref(), Some("100.0%"));
    assert!(tooltip.members.is_empty());

    let rent_id = format!("opex_category:{}", books.category("Renta").await);
    let (x, y) = centre(&scene.nodes[index(&view, &rent_id)]);
    let rent = scene.hover(x, y).unwrap();
    assert_eq!(rent.title, "Renta");
    assert_eq!(rent.amount, "$30,000.00");
    assert_eq!(rent.share_of_revenue.as_deref(), Some("30.0%"));

    let services = &scene.nodes[index(&view, &format!("revenue_category:{}", books.services))];
    let x = (services.x + services.w + revenue.x) / 2.0;
    let y = (centre(services).1 + centre(revenue).1) / 2.0;
    let band = scene.hover(x, y).unwrap();
    assert_eq!(band.title, "Servicios → Revenue");
    assert_eq!(band.amount, "$100,000.00");
    assert_eq!(band.share_of_revenue.as_deref(), Some("100.0%"));

    assert_eq!(scene.hover(1.0, 1.0), None);
    assert_eq!(scene.hover(-5.0, 300.0), None);
    assert_eq!(scene.hover(f32::NAN, 300.0), None);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hover_on_others_lists_members() {
    let books = books().await;
    march(&books).await;
    let view = books.view("2026-03-20").await;
    let scene = SankeyScene::build(&view.scene_report, 1200, 600).unwrap();

    let others = index(&view, "opex_category:others");
    let label = &scene.labels[others];
    assert_eq!(label.name, "Others (2)");
    assert_eq!(label.amount, "$500.00");
    let (x, y) = centre(&scene.nodes[others]);
    let tooltip = scene.hover(x, y).unwrap();
    assert_eq!(tooltip.title, "Others (2)");
    assert_eq!(tooltip.amount, "$500.00");
    assert_eq!(tooltip.share_of_revenue.as_deref(), Some("0.5%"));
    assert_eq!(
        tooltip.members,
        vec![
            ("Papelería y oficina".to_owned(), "$300.00".to_owned()),
            ("Comisiones bancarias".to_owned(), "$200.00".to_owned()),
        ]
    );

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn loss_month_has_a_red_net_loss_node() {
    let books = books().await;
    let rent = books.category("Renta").await;
    books.sale(MARCH, "10,000.00").await;
    books.expense(MARCH, &[(rent, "30,000.00")]).await;
    let view = books.view("2026-03-20").await;
    assert_eq!(view.sankey_message(), None);
    let scene = SankeyScene::build(&view.scene_report, 1200, 600).unwrap();

    let loss = index(&view, "net_loss");
    assert_eq!(scene.nodes[loss].color, RED);
    assert_eq!(scene.labels[loss].name, "Net loss");
    assert_eq!(scene.labels[loss].amount, "$20,000.00");
    let (x, y) = centre(&scene.nodes[loss]);
    assert_eq!(scene.hover(x, y).unwrap().title, "Net loss");
    assert_eq!(scene.nodes[index(&view, "revenue")].color.red(), 0x54);

    let net = view
        .kpis
        .iter()
        .find(|kpi| kpi.key == "net_profit")
        .unwrap();
    assert_eq!(net.amount, "-$20,000.00");
    assert!(net.negative);
    assert_eq!(net.margin.as_deref(), Some("-200.0%"));
    assert_eq!((net.change.as_str(), net.trend), ("—", ""));

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn empty_month_has_no_bands_and_a_message() {
    let books = books().await;
    let view = books.view("2026-03-20").await;
    assert_eq!(view.sankey_message(), Some("no_data"));
    let scene = SankeyScene::build(&view.scene_report, 1200, 600).unwrap();
    assert!(scene.bands.is_empty() && scene.nodes.is_empty() && scene.labels.is_empty());
    assert_eq!(scene.hover(600.0, 300.0), None);
    assert_eq!(view.kpis.len(), 4);
    for kpi in &view.kpis {
        assert_eq!(kpi.amount, "$0.00");
        assert_eq!(kpi.margin, None);
        assert_eq!(
            (kpi.change.as_str(), kpi.trend, kpi.tone),
            ("—", "", "flat")
        );
    }
    assert!(view.notes.is_empty());

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn kpis_compare_with_the_previous_month() {
    let books = books().await;
    let rent = books.category("Renta").await;
    books.sale(FEBRUARY, "50,000.00").await;
    march(&books).await;
    let view = books.view("2026-03-20").await;
    let revenue = &view.kpis[0];
    assert_eq!(revenue.key, "revenue");
    assert_eq!(revenue.label, "Revenue");
    assert_eq!(revenue.amount, "$100,000.00");
    assert_eq!(revenue.margin, None);
    assert_eq!(
        (revenue.change.as_str(), revenue.trend, revenue.tone),
        ("+100.0%", "▲", "good")
    );
    let net = &view.kpis[3];
    assert_eq!(net.amount, "$64,500.00");
    assert_eq!(net.margin.as_deref(), Some("64.5%"));
    assert_eq!((net.change.as_str(), net.tone), ("+29.0%", "good"));

    books.expense("2026-04-02", &[(rent, "1,000.00")]).await;
    let april = books.view("2026-04-20").await;
    let revenue = &april.kpis[0];
    assert_eq!(
        (revenue.change.as_str(), revenue.trend, revenue.tone),
        ("-100.0%", "▼", "bad")
    );
    let net = &april.kpis[3];
    assert_eq!(net.amount, "-$1,000.00");
    assert_eq!((net.trend, net.tone), ("▼", "bad"));
    assert!(view.kpis.iter().skip(1).all(|kpi| kpi.topic.is_some()));
    assert_eq!(view.kpis[0].topic, None);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn crowded_month_labels_do_not_overlap() {
    let books = books().await;
    books.sale(MARCH, "100,000.00").await;
    let mut lines = Vec::new();
    for index in 0..15 {
        let id = books
            .new_expense_category(&format!("Gasto número {index:02}"))
            .await;
        let amount = if index < 10 { "4,000.00" } else { "150.00" };
        lines.push((id, amount));
    }
    books.expense(MARCH, &lines).await;
    let view = books.view("2026-03-20").await;
    let label_height = LayoutOptions::default().label_height;
    let centi = |px: f32| (px * 100.0).round() as i64;
    for (width, height) in [(1200, 600), (1000, 420), (800, 300)] {
        let scene = SankeyScene::build(&view.scene_report, width, height).unwrap();
        assert_eq!(scene.labels.len(), scene.nodes.len());
        let visible: Vec<_> = scene.labels.iter().filter(|label| label.visible).collect();
        for (i, a) in visible.iter().enumerate() {
            assert!(centi(a.y) - label_height / 2 >= 0, "{a:?}");
            assert!(
                centi(a.y) + label_height / 2 <= centi(scene.height),
                "{a:?}"
            );
            for b in &visible[i + 1..] {
                if a.x == b.x && a.end_anchor == b.end_anchor {
                    assert!(
                        (centi(a.y) - centi(b.y)).abs() >= label_height,
                        "{a:?} {b:?}"
                    );
                }
            }
        }
        let others = index(&view, "opex_category:others");
        let (x, y) = centre(&scene.nodes[others]);
        let tooltip = scene.hover(x, y).unwrap();
        assert_eq!(tooltip.members.len(), 8, "{tooltip:?}");
        assert!(
            tooltip
                .members
                .iter()
                .any(|(name, _)| name == "Gasto número 14")
        );
    }
    let crowded = SankeyScene::build(&view.scene_report, 800, 300).unwrap();
    assert!(crowded.labels.iter().any(|label| !label.visible));
    assert!(SankeyScene::build(&view.scene_report, 400, 40).is_err());

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn long_names_are_cut() {
    let books = books().await;
    let mut long = String::from("Gastos de importación 🚀 ");
    while long.chars().count() < 200 {
        long.push('ñ');
    }
    let category = books.new_expense_category(&long).await;
    books.sale(MARCH, "100,000.00").await;
    books.expense(MARCH, &[(category, "20,000.00")]).await;
    let view = books.view("2026-03-20").await;
    let scene = SankeyScene::build(&view.scene_report, 1200, 600).unwrap();

    let node = index(&view, &format!("opex_category:{category}"));
    let label = &scene.labels[node];
    assert_eq!(label.name.chars().count(), 40);
    assert!(label.name.ends_with('…'));
    assert!(label.name.contains('🚀'));
    assert_eq!(label.name, cut(&long));
    assert_eq!(scene.nodes[node].color, RED);
    let (x, y) = centre(&scene.nodes[node]);
    assert_eq!(scene.hover(x, y).unwrap().title, long);
    let net = index(&view, "net_profit");
    assert_eq!(scene.nodes[net].color, GREEN);

    books.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn app_and_svg_hide_the_same_labels() {
    let books = books().await;
    let wide = books
        .new_expense_category("Mantenimiento de maquinaria y equipo")
        .await;
    let short = books.category("Renta").await;
    books.sale(MARCH, "100,000.00").await;
    books
        .expense(MARCH, &[(wide, "20,000.00"), (short, "30,000.00")])
        .await;
    let view = books.view("2026-03-20").await;
    for (width, wide_visible) in [(1200, false), (2400, true)] {
        let scene = SankeyScene::build(&view.scene_report, width, 600).unwrap();
        let svg = books
            .svg(&format!(
                "period=month&year=2026&month=3&lang=en&width={width}&height=600"
            ))
            .await;
        let in_app: Vec<bool> = scene.labels.iter().map(|label| label.visible).collect();
        let in_svg: Vec<bool> = scene
            .labels
            .iter()
            .map(|label| svg.contains(&format!(">{}</text>", label.name)))
            .collect();
        assert_eq!(in_app, in_svg, "{width}");
        let wide = index(&view, &format!("opex_category:{wide}"));
        let short = index(&view, &format!("opex_category:{short}"));
        assert_eq!((in_app[wide], in_app[short]), (wide_visible, true));
    }

    books.close().await;
}
