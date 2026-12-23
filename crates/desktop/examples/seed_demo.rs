//! A year of a hardware store, for the memory measurement of Task 33 (D9).
//!
//! `cargo run -p gridflow-desktop --release --example seed_demo -- <dir>` creates
//! `<dir>/gridflow.db` through the embedded API: 12 product categories, 50 products, 300
//! purchases, 2 000 sales and 200 expenses over the 365 days that end today, with the owner
//! `demo` and a random password, which it prints. It also writes `<dir>/prefs.json` in local
//! mode, so `GRIDFLOW_DATA_DIR=<dir> gridflow` opens straight at the sign-in.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::ExitCode;

use chrono::{Days, NaiveDate};
use gridflow_api::routes::products::ProductDto;
use gridflow_client::ApiClient;
use gridflow_core::{CategoryLevel, Currency};
use gridflow_desktop::controller::catalogs::{
    CategoryForm, ProductForm, create_category, create_product,
};
use gridflow_desktop::controller::documents::{
    DocumentForm, DocumentKind, DraftKey, ExpenseForm, ExpenseLineForm, LineForm, PaymentForm,
    TaxChoice, post_document, post_expense,
};
use gridflow_desktop::controller::startup::{Backend, SetupForm, connect, setup};
use gridflow_desktop::paths::AppPaths;
use gridflow_desktop::prefs::{Mode, Prefs};
use gridflow_desktop::secrets::MemoryStore;
use gridflow_store::ProductKind;
use uuid::Uuid;

const CATEGORIES: [&str; 12] = [
    "Herramientas manuales",
    "Herramientas eléctricas",
    "Tornillería",
    "Plomería",
    "Electricidad",
    "Pintura",
    "Jardinería",
    "Cerrajería",
    "Adhesivos y selladores",
    "Seguridad industrial",
    "Iluminación",
    "Construcción",
];
const PRODUCTS: usize = 50;
const PURCHASES: usize = 300;
const SALES: usize = 2_000;
const EXPENSES: usize = 200;
const DAYS: u64 = 365;
const OPENING_STOCK: u32 = 60;
const VAT: TaxChoice = TaxChoice::Rate(1600);

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

struct Product {
    id: Uuid,
    cost_cents: u64,
    stock: u32,
}

enum Event {
    Purchase { product: usize, quantity: u32 },
    Restock { quantity: u32 },
    Sale { lines: Vec<(usize, u32)> },
    Expense { category: usize, cents: u64 },
}

fn cents(value: u64) -> String {
    format!("{}.{:02}", value / 100, value % 100)
}

fn credit() -> PaymentForm {
    PaymentForm::Credit {
        due_date: String::new(),
    }
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> ExitCode {
    let Some(dir) = std::env::args_os().nth(1).map(PathBuf::from) else {
        eprintln!("usage: seed_demo <dir>");
        return ExitCode::from(2);
    };
    match seed(dir).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("seed_demo: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn seed(dir: PathBuf) -> Result<(), String> {
    std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let dir = std::path::absolute(&dir).map_err(|error| error.to_string())?;
    let paths = AppPaths::at(&dir);
    let database = paths.default_database();
    if database.exists() {
        return Err(format!("{} already exists", database.display()));
    }
    let mode = Mode::Local {
        database: database.clone(),
    };
    let (backend, client, _) = connect(&mode, &MemoryStore::new(), None).await;
    let password = Uuid::now_v7().simple().to_string();
    let form = SetupForm {
        business_name: "Ferretería Demo".into(),
        base_currency: "MXN".into(),
        locale: "es".into(),
        username: "demo".into(),
        display_name: "Demo".into(),
        password: password.clone(),
        password_again: password.clone(),
        setup_code: None,
    };
    let client = setup(&client, &form)
        .await
        .map_err(|errors| format!("setup: {errors:?}"))?
        .client;
    let started = std::time::Instant::now();
    let result = fill(&client).await;
    if let Some(Backend::Local(api)) = backend {
        api.stop().await.map_err(|error| error.to_string())?;
    }
    result?;
    let prefs = Prefs {
        mode: Some(mode),
        language: Some("es".into()),
        last_username: Some("demo".into()),
        ..Prefs::default()
    };
    prefs.save(&paths).map_err(|error| error.to_string())?;
    println!("database={}", database.display());
    println!("username=demo");
    println!("password={password}");
    println!("seconds={}", started.elapsed().as_secs());
    Ok(())
}

async fn fill(client: &ApiClient) -> Result<(), String> {
    let mxn = Currency::parse("MXN").map_err(|error| format!("{error:?}"))?;
    let mut rng = Lcg(0x5EED_D3E0);
    let mut categories = Vec::new();
    for name in CATEGORIES {
        let form = CategoryForm {
            name: name.into(),
            level: CategoryLevel::Revenue,
            active: true,
        };
        let id = create_category(client, &form)
            .await
            .map_err(|error| format!("category: {error:?}"))?;
        categories.push(id);
    }
    let mut products = Vec::new();
    for index in 0..PRODUCTS {
        let form = ProductForm {
            sku: format!("FER-{:03}", index + 1),
            name: format!(
                "{} {}",
                CATEGORIES[index % CATEGORIES.len()],
                index / 12 + 1
            ),
            kind: ProductKind::Resale,
            unit: "pieza".into(),
            revenue_category_id: Some(categories[index % categories.len()]),
            ..ProductForm::default()
        };
        let id = create_product(client, &form)
            .await
            .map_err(|error| format!("product: {error:?}"))?;
        products.push(Product {
            id,
            cost_cents: 1_500 + rng.below(150_000),
            stock: 0,
        });
    }
    let dtos = client
        .products()
        .await
        .map_err(|error| error.to_string())?
        .products;
    let expense_categories: Vec<Uuid> = client
        .categories()
        .await
        .map_err(|error| error.to_string())?
        .categories
        .into_iter()
        .filter(|category| category.level == CategoryLevel::OperatingExpenses)
        .map(|category| category.id)
        .collect();

    let first = chrono::Local::now()
        .date_naive()
        .checked_sub_days(Days::new(DAYS - 1))
        .ok_or("date out of range")?;
    let mut events: BTreeMap<u64, Vec<Event>> = BTreeMap::new();
    for product in 0..PRODUCTS {
        events.entry(0).or_default().push(Event::Purchase {
            product,
            quantity: OPENING_STOCK,
        });
    }
    for _ in PRODUCTS..PURCHASES {
        let quantity = 40 + rng.below(41) as u32;
        events
            .entry(1 + rng.below(DAYS - 1))
            .or_default()
            .push(Event::Restock { quantity });
    }
    for _ in 0..SALES {
        let lines = (0..1 + rng.below(3))
            .map(|_| (rng.below(PRODUCTS as u64) as usize, 1 + rng.below(3) as u32))
            .collect();
        events
            .entry(1 + rng.below(DAYS - 1))
            .or_default()
            .push(Event::Sale { lines });
    }
    for _ in 0..EXPENSES {
        let category = rng.below(expense_categories.len() as u64) as usize;
        let cents = 20_000 + rng.below(1_500_000);
        events
            .entry(rng.below(DAYS))
            .or_default()
            .push(Event::Expense { category, cents });
    }

    let mut counts = [0usize; 3];
    for (offset, day_events) in events {
        let date = first
            .checked_add_days(Days::new(offset))
            .map(|date: NaiveDate| date.format("%Y-%m-%d").to_string())
            .ok_or("date out of range")?;
        for event in day_events {
            match event {
                Event::Purchase { product, quantity } => {
                    purchase(client, &dtos, mxn, &mut products, &date, product, quantity).await?;
                    counts[0] += 1;
                }
                Event::Restock { quantity } => {
                    let product = (0..PRODUCTS)
                        .min_by_key(|&index| products[index].stock)
                        .unwrap_or(0);
                    purchase(client, &dtos, mxn, &mut products, &date, product, quantity).await?;
                    counts[0] += 1;
                }
                Event::Sale { lines } => {
                    let mut taken: Vec<(usize, u32)> = Vec::new();
                    for (start, quantity) in lines {
                        let found =
                            (0..PRODUCTS)
                                .map(|step| (start + step) % PRODUCTS)
                                .find(|&index| {
                                    products[index].stock >= quantity
                                        && !taken.iter().any(|(used, _)| *used == index)
                                });
                        if let Some(index) = found {
                            products[index].stock -= quantity;
                            taken.push((index, quantity));
                        }
                    }
                    if taken.is_empty() {
                        continue;
                    }
                    let form = DocumentForm {
                        kind: DocumentKind::Sale,
                        date: date.clone(),
                        contact_id: None,
                        currency: "MXN".into(),
                        rate: String::new(),
                        memo: String::new(),
                        payment: credit(),
                        lines: taken
                            .iter()
                            .map(|&(index, quantity)| LineForm {
                                product_id: Some(products[index].id),
                                quantity: quantity.to_string(),
                                unit_price: cents(products[index].cost_cents * 145 / 100),
                                tax: VAT,
                                serials: Vec::new(),
                            })
                            .collect(),
                    };
                    post_document(client, DraftKey::new(), &form, mxn, &dtos, &[])
                        .await
                        .map_err(|error| format!("sale {date}: {error:?}"))?;
                    counts[1] += 1;
                }
                Event::Expense {
                    category,
                    cents: amount,
                } => {
                    let form = ExpenseForm {
                        date: date.clone(),
                        contact_id: None,
                        currency: "MXN".into(),
                        rate: String::new(),
                        memo: String::new(),
                        payment: credit(),
                        lines: vec![ExpenseLineForm {
                            category_id: Some(expense_categories[category]),
                            description: "Gasto del mes".into(),
                            subtotal: cents(amount),
                            tax: VAT,
                        }],
                    };
                    post_expense(client, DraftKey::new(), &form, mxn, &[])
                        .await
                        .map_err(|error| format!("expense {date}: {error:?}"))?;
                    counts[2] += 1;
                }
            }
        }
    }
    println!(
        "purchases={} sales={} expenses={}",
        counts[0], counts[1], counts[2]
    );
    Ok(())
}

async fn purchase(
    client: &ApiClient,
    dtos: &[ProductDto],
    mxn: Currency,
    products: &mut [Product],
    date: &str,
    product: usize,
    quantity: u32,
) -> Result<(), String> {
    let form = DocumentForm {
        kind: DocumentKind::Purchase,
        date: date.into(),
        contact_id: None,
        currency: "MXN".into(),
        rate: String::new(),
        memo: String::new(),
        payment: credit(),
        lines: vec![LineForm {
            product_id: Some(products[product].id),
            quantity: quantity.to_string(),
            unit_price: cents(products[product].cost_cents),
            tax: VAT,
            serials: Vec::new(),
        }],
    };
    post_document(client, DraftKey::new(), &form, mxn, dtos, &[])
        .await
        .map_err(|error| format!("purchase {date}: {error:?}"))?;
    products[product].stock += quantity;
    Ok(())
}
