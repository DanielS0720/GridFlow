mod common;

use std::io::Cursor;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::IntoResponse;
use axum::routing::get;
use common::{TestServer, owner, req, spawn_api};
use gridflow_api::clock::{Clock, SystemClock};
use gridflow_client::{
    ApiClient, ClientError, Compatibility, ErrorDetails, MIN_SCHEMA_VERSION, check_compatibility,
};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use url::Url;
use uuid::Uuid;

const STAFF_PASSWORD: &str = "a good staff password";

fn text<T: serde::Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

async fn staff(
    server: &TestServer,
    owner: &ApiClient,
    username: &str,
    role: &str,
) -> (Uuid, ApiClient) {
    let created = owner
        .create_user(&req(json!({
            "username": username,
            "display_name": "Maria Lopez",
            "password": STAFF_PASSWORD,
            "role": role,
        })))
        .await
        .unwrap();
    let client = ApiClient::new(server.url.clone()).unwrap();
    client.login(username, STAFF_PASSWORD).await.unwrap();
    (created.user.id, client)
}

async fn product(client: &ApiClient, name: &str) -> Uuid {
    client
        .create_product(&req(
            json!({ "name": name, "kind": "resale", "unit": "pza" }),
        ))
        .await
        .unwrap()
        .product
        .id
}

async fn account(client: &ApiClient, name: &str) -> Uuid {
    client
        .create_money_account(&req(
            json!({ "name": name, "kind": "bank", "currency": "MXN" }),
        ))
        .await
        .unwrap()
        .money_account
        .id
}

async fn buy(client: &ApiClient, product_id: Uuid, date: &str) -> Uuid {
    client
        .purchase(Uuid::now_v7(), &req(json!({
            "date": date,
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": product_id, "quantity": "2", "unit_price": 50000, "tax": "exempt" }],
        })))
        .await
        .unwrap()
        .operation
        .header
        .id
}

fn forbidden(error: ClientError) {
    match error {
        ClientError::Api { status, code, .. } => {
            assert_eq!(status, 403);
            assert_eq!(code, "forbidden");
        }
        other => panic!("{other:?}"),
    }
}

fn png() -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([21, 101, 192, 255]));
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    bytes.into_inner()
}

fn part_files(dir: &std::path::Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".part"))
        .collect()
}

#[tokio::test]
async fn catalog_round_trip() {
    let server = spawn_api().await;
    let client = owner(&server).await;

    let category = client
        .create_category(&req(json!({ "name": "Mostrador", "level": "revenue" })))
        .await
        .unwrap()
        .category;
    let renamed = client
        .update_category(category.id, &req(json!({ "name": "Mostrador norte" })))
        .await
        .unwrap()
        .category;
    assert_eq!(renamed.name, "Mostrador norte");
    let categories = client.categories().await.unwrap().categories;
    assert!(
        categories
            .iter()
            .any(|c| c.id == category.id && c.name == "Mostrador norte")
    );

    let contact = client
        .create_contact(&req(json!({ "name": "Cliente", "kind": "customer" })))
        .await
        .unwrap()
        .contact;
    client
        .update_contact(contact.id, &req(json!({ "tax_id": "XAXX010101000" })))
        .await
        .unwrap();
    let contacts = client.contacts().await.unwrap().contacts;
    let found = contacts.iter().find(|c| c.id == contact.id).unwrap();
    assert_eq!(found.tax_id.as_deref(), Some("XAXX010101000"));

    let account_id = account(&client, "Banco").await;
    client
        .update_money_account(account_id, &req(json!({ "name": "Banco principal" })))
        .await
        .unwrap();
    let accounts = client.money_accounts().await.unwrap().money_accounts;
    assert!(
        accounts
            .iter()
            .any(|a| a.id == account_id && a.name == "Banco principal")
    );

    let product_id = product(&client, "Cable").await;
    client
        .update_product(product_id, &req(json!({ "sku": "CAB-1" })))
        .await
        .unwrap();
    let products = client.products().await.unwrap().products;
    let found = products.iter().find(|p| p.id == product_id).unwrap();
    assert_eq!(found.sku.as_deref(), Some("CAB-1"));
    let serials = client
        .serials(product_id, &req(json!({})))
        .await
        .unwrap()
        .serials;
    assert!(serials.is_empty());
}

#[tokio::test]
async fn credit_sale_then_collection() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let cable = product(&client, "Cable").await;
    let bank = account(&client, "Banco").await;
    buy(&client, cable, "2026-12-01").await;

    let sale = client
        .sale(Uuid::now_v7(), &req(json!({
            "date": "2026-12-02",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "1", "unit_price": 100000, "tax": "exempt" }],
        })))
        .await
        .unwrap();
    let sale_id = sale.operation.header.id;
    let query = req(json!({ "kind": "receivable", "open": true }));
    let open = client.open_items(&query).await.unwrap().open_items;
    let item = open
        .iter()
        .find(|item| item.operation_id == sale_id)
        .unwrap();
    assert_eq!(item.outstanding, 100000);

    let collection = client
        .collection(
            Uuid::now_v7(),
            &req(json!({
                "date": "2026-12-03",
                "money_account_id": bank,
                "amount": 100000,
                "allocations": [{ "open_item_id": item.id, "amount": 100000 }],
            })),
        )
        .await
        .unwrap();
    assert_eq!(text(&collection.operation.header.kind), json!("collection"));
    let open = client.open_items(&query).await.unwrap().open_items;
    assert!(open.iter().all(|item| item.operation_id != sale_id));
    let detail = client.operation(sale_id).await.unwrap();
    assert_eq!(detail.operation.header.id, sale_id);
}

#[tokio::test]
async fn cancel_and_list_operations_pages() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let cable = product(&client, "Cable").await;
    let mut purchases = Vec::new();
    for day in 1..=4 {
        purchases.push(buy(&client, cable, &format!("2026-12-0{day}")).await);
    }
    let cancelled = client
        .cancel_operation(
            purchases[3],
            Uuid::now_v7(),
            &req(json!({ "date": "2026-12-05" })),
        )
        .await
        .unwrap();
    assert_eq!(cancelled.operation.header.cancels_id, Some(purchases[3]));
    let original = client.operation(purchases[3]).await.unwrap();
    assert_eq!(text(&original.operation.header.status), json!("cancelled"));

    let all: Vec<Uuid> = client
        .operations(&req(json!({})))
        .await
        .unwrap()
        .operations
        .iter()
        .map(|operation| operation.id)
        .collect();
    assert_eq!(all.len(), 5);

    let mut walked = Vec::new();
    let mut sizes = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let query = req(json!({ "limit": 2, "cursor": cursor }));
        let page = client.operations(&query).await.unwrap();
        sizes.push(page.operations.len());
        walked.extend(page.operations.iter().map(|operation| operation.id));
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(sizes, [2, 2, 1]);
    assert_eq!(walked, all);
}

#[tokio::test]
async fn settings_and_logo() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let updated = client
        .update_settings(&req(json!({ "vat_rates_bp": [800, 1600, 0] })))
        .await
        .unwrap();
    assert_eq!(updated.vat_rates_bp, [800, 1600, 0]);
    assert_eq!(
        client.settings().await.unwrap().vat_rates_bp,
        [800, 1600, 0]
    );
    let profile = client.business_profile().await.unwrap();
    assert!(!profile.has_logo);

    assert_eq!(client.logo().await.unwrap(), None);
    let bytes = png();
    client.put_logo("image/png", bytes.clone()).await.unwrap();
    let logo = client.logo().await.unwrap().unwrap();
    assert_eq!(logo.media_type, "image/png");
    assert_eq!(logo.bytes, bytes);
    assert!(client.business_profile().await.unwrap().has_logo);
    client.delete_logo().await.unwrap();
    assert_eq!(client.logo().await.unwrap(), None);
}

#[tokio::test]
async fn users_and_password_reset() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let (maria, bookkeeper) = staff(&server, &client, "maria", "bookkeeper").await;
    let users = client.users().await.unwrap().users;
    assert!(users.iter().any(|user| user.id == maria));
    let updated = client
        .update_user(maria, &req(json!({ "role": "viewer" })))
        .await
        .unwrap();
    assert_eq!(text(&updated.user.role), json!("viewer"));

    client
        .set_password(maria, &req(json!({ "password": "a brand new password" })))
        .await
        .unwrap();
    assert!(matches!(
        bookkeeper.me().await.unwrap_err(),
        ClientError::Unauthenticated
    ));
    let again = ApiClient::new(server.url.clone()).unwrap();
    again.login("maria", "a brand new password").await.unwrap();
}

#[tokio::test]
async fn owner_lists_and_closes_any_session() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let (maria, bookkeeper) = staff(&server, &client, "maria", "bookkeeper").await;
    let sessions = client.all_sessions().await.unwrap().sessions;
    assert_eq!(sessions.len(), 2);
    let theirs = sessions
        .iter()
        .find(|session| session.user_id == maria)
        .unwrap();
    assert!(sessions.iter().any(|session| session.current));

    client.revoke_any_session(theirs.id).await.unwrap();
    assert!(matches!(
        bookkeeper.me().await.unwrap_err(),
        ClientError::Unauthenticated
    ));
    assert_eq!(client.all_sessions().await.unwrap().sessions.len(), 1);
}

#[tokio::test]
async fn bookkeeper_gets_forbidden_on_owner_tools() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let (_, bookkeeper) = staff(&server, &client, "maria", "bookkeeper").await;
    let own = client.sessions().await.unwrap().sessions[0].id;

    forbidden(bookkeeper.all_sessions().await.unwrap_err());
    forbidden(bookkeeper.revoke_any_session(own).await.unwrap_err());
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("copy.db");
    forbidden(bookkeeper.backup(None, &dest).await.unwrap_err());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn backup_streams_to_a_file() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("copy.db");
    let start = SystemClock.today();
    let named = |name: &str, prefix: &str| {
        [start, SystemClock.today()]
            .iter()
            .any(|day| name == format!("{prefix}-{day}.db"))
    };
    let saved = client.backup(None, &dest).await.unwrap();
    assert!(named(&saved.file_name, "gridflow-respaldo"));
    let bytes = std::fs::read(&dest).unwrap();
    assert_eq!(saved.bytes, bytes.len() as u64);
    assert!(bytes.starts_with(b"SQLite format 3\0"));
    assert!(part_files(dir.path()).is_empty());

    let english = client
        .backup(Some(gridflow_api::reports::i18n::Lang::En), &dest)
        .await
        .unwrap();
    assert!(named(&english.file_name, "gridflow-backup"));
    assert!(part_files(dir.path()).is_empty());
}

#[tokio::test]
async fn conflict_codes_reach_the_caller() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let cable = product(&client, "Cable").await;
    let error = client
        .sale(Uuid::now_v7(), &req(json!({
            "date": "2026-12-02",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "1", "unit_price": 100000, "tax": "exempt" }],
        })))
        .await
        .unwrap_err();
    match error {
        ClientError::Api { status, code, .. } => {
            assert_eq!(status, 409);
            assert_eq!(code, "insufficient_stock");
        }
        other => panic!("{other:?}"),
    }
}

async fn fake_backup(app: Router) -> ApiClient {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = ApiClient::new(Url::parse(&format!("http://{address}/")).unwrap()).unwrap();
    client.set_token(Some("token".into()));
    client
}

#[tokio::test]
async fn an_interrupted_backup_leaves_no_file() {
    let app = Router::new().route(
        "/api/v1/backup",
        get(|| async {
            let chunks: Vec<Result<Bytes, std::io::Error>> = vec![
                Ok(Bytes::from_static(b"SQLite format 3\0")),
                Err(std::io::Error::other("disk gone")),
            ];
            (
                [("content-disposition", "attachment; filename=\"x.db\"")],
                Body::from_stream(futures::stream::iter(chunks)),
            )
        }),
    );
    let client = fake_backup(app).await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("copy.db");
    std::fs::write(&dest, b"previous").unwrap();
    let error = client.backup(None, &dest).await.unwrap_err();
    assert!(
        matches!(error, ClientError::Network(_) | ClientError::Decode(_)),
        "{error:?}"
    );
    assert!(part_files(dir.path()).is_empty());
    assert_eq!(std::fs::read(&dest).unwrap(), b"previous");
}

#[tokio::test]
async fn backup_not_supported_writes_no_file() {
    let app = Router::new().route(
        "/api/v1/backup",
        get(|| async {
            (
                StatusCode::CONFLICT,
                [("content-type", "application/json")],
                r#"{"code":"backup_not_supported","message":"use pg_dump"}"#,
            )
                .into_response()
        }),
    );
    let client = fake_backup(app).await;
    let dir = tempfile::tempdir().unwrap();
    let dest = dir.path().join("copy.db");
    match client.backup(None, &dest).await.unwrap_err() {
        ClientError::Api { status, code, .. } => {
            assert_eq!(status, 409);
            assert_eq!(code, "backup_not_supported");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[tokio::test]
async fn an_oversized_logo_is_refused() {
    let limit = gridflow_api::logo::MAX_BYTES;
    let app = Router::new().route(
        "/api/v1/business-profile/logo",
        get(move || async move {
            ([("content-type", "image/png")], vec![0u8; limit + 1]).into_response()
        }),
    );
    let client = fake_backup(app).await;
    let error = client.logo().await.unwrap_err();
    assert!(matches!(error, ClientError::Decode(_)), "{error:?}");

    let streamed = Router::new().route(
        "/api/v1/business-profile/logo",
        get(move || async move {
            let chunks: Vec<Result<Bytes, std::io::Error>> = vec![
                Ok(Bytes::from(vec![0u8; limit])),
                Ok(Bytes::from_static(b"x")),
            ];
            (
                [("content-type", "image/png")],
                Body::from_stream(futures::stream::iter(chunks)),
            )
        }),
    );
    let client = fake_backup(streamed).await;
    let error = client.logo().await.unwrap_err();
    assert!(matches!(error, ClientError::Decode(_)), "{error:?}");

    let fits =
        Router::new().route(
            "/api/v1/business-profile/logo",
            get(move || async move {
                ([("content-type", "image/png")], vec![7u8; limit]).into_response()
            }),
        );
    let client = fake_backup(fits).await;
    let logo = client.logo().await.unwrap().unwrap();
    assert_eq!(logo.bytes.len(), limit);
}

#[tokio::test]
async fn details_reach_the_caller() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let cable = product(&client, "Cable").await;
    buy(&client, cable, "2026-12-01").await;
    let line = |quantity: &str| json!({ "product_id": cable, "quantity": quantity, "unit_price": 100000, "tax": "exempt" });
    let error = client
        .sale(
            Uuid::now_v7(),
            &req(json!({
                "date": "2026-12-02",
                "currency": "MXN",
                "payment": { "type": "credit" },
                "lines": [line("1"), line("5")],
            })),
        )
        .await
        .unwrap_err();
    match error {
        ClientError::Api { code, details, .. } => {
            assert_eq!(code, "insufficient_stock");
            assert_eq!(details, Some(ErrorDetails { line: 1 }));
        }
        other => panic!("{other:?}"),
    }
    let missing = client.operation(Uuid::now_v7()).await.unwrap_err();
    assert!(matches!(missing, ClientError::Api { details: None, .. }));
}

async fn typed_product(client: &ApiClient, name: &str, kind: &str, unit: &str) -> Uuid {
    client
        .create_product(&req(json!({ "name": name, "kind": kind, "unit": unit })))
        .await
        .unwrap()
        .product
        .id
}

async fn cake_and_flour(client: &ApiClient) -> (Uuid, Uuid) {
    let cake = typed_product(client, "Cake", "finished_good", "pza").await;
    let flour = typed_product(client, "Flour", "raw_material", "kg").await;
    (cake, flour)
}

fn flour_recipe(
    flour: Uuid,
    quantity: &str,
    unit: &str,
) -> gridflow_api::routes::recipes::PutRecipeRequest {
    req(json!({
        "yield_quantity": "2",
        "notes": "Bake for 40 minutes",
        "lines": [{ "product_id": flour, "quantity": quantity, "unit": unit }],
    }))
}

#[tokio::test]
async fn recipe_round_trip() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let (cake, flour) = cake_and_flour(&client).await;
    assert!(client.recipe(cake).await.unwrap().is_none());
    assert!(client.recipe(Uuid::now_v7()).await.unwrap().is_none());
    assert!(client.recipes().await.unwrap().recipes.is_empty());

    let saved = client
        .put_recipe(cake, &flour_recipe(flour, "500", "g"))
        .await
        .unwrap()
        .recipe;
    assert_eq!(saved.name, "Cake");
    assert_eq!(saved.lines.len(), 1);
    assert_eq!(saved.lines[0].stock_unit, "kg");
    assert_eq!(text(&saved.lines[0].stock_quantity), json!("0.5"));

    let read = client.recipe(cake).await.unwrap().unwrap().recipe;
    assert_eq!(text(&read), text(&saved));
    let listed = client.recipes().await.unwrap().recipes;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].product_id, cake);

    let replaced = client
        .put_recipe(cake, &flour_recipe(flour, "1", "kg"))
        .await
        .unwrap()
        .recipe;
    assert_eq!(text(&replaced.lines[0].quantity), json!("1"));
    assert_eq!(client.recipes().await.unwrap().recipes.len(), 1);

    client.delete_recipe(cake).await.unwrap();
    assert!(client.recipe(cake).await.unwrap().is_none());
    assert!(client.recipes().await.unwrap().recipes.is_empty());
    assert!(matches!(
        client.delete_recipe(cake).await.unwrap_err(),
        ClientError::Api { status: 404, .. }
    ));
}

#[tokio::test]
async fn production_posts_and_lists() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let (cake, flour) = cake_and_flour(&client).await;
    buy(&client, flour, "2026-12-01").await;
    client
        .put_recipe(cake, &flour_recipe(flour, "500", "g"))
        .await
        .unwrap();

    let posted = client
        .production(
            Uuid::now_v7(),
            &req(json!({ "date": "2026-12-02", "product_id": cake, "quantity": "4" })),
        )
        .await
        .unwrap();
    assert_eq!(text(&posted.operation.header.kind), json!("production"));
    assert!(posted.warnings.is_empty());
    let produced = posted.operation.header.id;

    let listed = client
        .operations(&req(json!({ "kind": "production" })))
        .await
        .unwrap()
        .operations;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, produced);
    let all = client.operations(&req(json!({}))).await.unwrap().operations;
    assert_eq!(all.len(), 2);
}

#[tokio::test]
async fn insufficient_stock_carries_the_line() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let (cake, flour) = cake_and_flour(&client).await;
    client
        .put_recipe(cake, &flour_recipe(flour, "500", "g"))
        .await
        .unwrap();
    let error = client
        .production(
            Uuid::now_v7(),
            &req(json!({ "date": "2026-12-02", "product_id": cake, "quantity": "4" })),
        )
        .await
        .unwrap_err();
    match error {
        ClientError::Api {
            status,
            code,
            details,
            ..
        } => {
            assert_eq!(status, 409);
            assert_eq!(code, "insufficient_stock");
            assert_eq!(details, Some(ErrorDetails { line: 0 }));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn recipes_and_production_need_a_writer_to_change() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let (cake, flour) = cake_and_flour(&client).await;
    let (_, viewer) = staff(&server, &client, "maria", "viewer").await;
    forbidden(
        viewer
            .put_recipe(cake, &flour_recipe(flour, "500", "g"))
            .await
            .unwrap_err(),
    );
    forbidden(viewer.delete_recipe(cake).await.unwrap_err());
    forbidden(
        viewer
            .production(
                Uuid::now_v7(),
                &req(json!({ "date": "2026-12-02", "product_id": cake, "quantity": "1" })),
            )
            .await
            .unwrap_err(),
    );
    assert!(viewer.recipes().await.unwrap().recipes.is_empty());
}

#[tokio::test]
async fn server_on_schema_12_needs_update() {
    let app = Router::new().route(
        "/api/v1/health",
        get(|| async {
            axum::Json(json!({
                "status": "ok",
                "initialized": true,
                "version": env!("CARGO_PKG_VERSION"),
                "schema_version": 12,
            }))
        }),
    );
    let client = fake_backup(app).await;
    let health = client.health().await.unwrap();
    assert_eq!(health.schema_version, 12);
    assert_eq!(MIN_SCHEMA_VERSION, 13);
    assert_eq!(
        check_compatibility(env!("CARGO_PKG_VERSION"), &health),
        Compatibility::UpdateServer {
            server: env!("CARGO_PKG_VERSION").into(),
            app: env!("CARGO_PKG_VERSION").into(),
        }
    );
}

#[tokio::test]
async fn every_recording_request_carries_its_key() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    let router = Router::new().fallback(move |uri: Uri, headers: HeaderMap| {
        let key = headers
            .get("Idempotency-Key")
            .map(|key| key.to_str().unwrap().to_owned());
        kept.lock().unwrap().push((uri.path().to_owned(), key));
        async { StatusCode::INTERNAL_SERVER_ERROR }
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let client = ApiClient::new(url).unwrap();

    let id = Uuid::from_u128(7);
    let on = "2026-12-05";
    let sale =
        json!({ "date": on, "currency": "MXN", "payment": { "type": "credit" }, "lines": [] });
    let discount = json!({ "date": on, "operation_id": id, "lines": [] });
    let owner = json!({ "date": on, "money_account_id": id, "amount": 1 });
    let settlement = json!({ "date": on, "money_account_id": id, "amount": 1, "allocations": [] });
    let mut sent = Vec::new();
    macro_rules! send {
        ($path:expr, $method:ident($($id:expr)?), $body:expr) => {{
            let key = Uuid::now_v7();
            let failed = client.$method($($id,)? key, &req($body.clone())).await;
            assert!(failed.is_err(), "{}", $path);
            sent.push((format!("/api/v1/{}", $path), Some(key.to_string())));
        }};
    }
    send!("purchases", purchase(), sale);
    send!("sales", sale(), sale);
    send!("expenses", expense(), sale);
    let returned = json!({ "date": on, "sale_id": id, "lines": [] });
    send!("customer-returns", customer_return(), returned);
    let returned = json!({ "date": on, "purchase_id": id, "lines": [] });
    send!("supplier-returns", supplier_return(), returned);
    send!("sale-discounts", sale_discount(), discount);
    send!("purchase-discounts", purchase_discount(), discount);
    let adjustment = json!({ "date": on, "lines": [] });
    send!("inventory-adjustments", inventory_adjustment(), adjustment);
    let asset = json!({
        "date": on, "currency": "MXN", "payment": { "type": "credit" }, "name": "Laptop",
        "category": "computer", "subtotal": 1, "tax": "exempt", "in_service_date": on,
    });
    send!("fixed-assets", fixed_asset(), asset);
    send!("collections", collection(), settlement);
    send!("payments", payment(), settlement);
    let transfer = json!({
        "date": on, "from_account_id": id, "to_account_id": id, "amount_sent": 1, "amount_received": 1,
    });
    send!("transfers", transfer(), transfer);
    send!("owner-contributions", owner_contribution(), owner);
    send!("owner-withdrawals", owner_withdrawal(), owner);
    send!("opening", opening(), json!({ "date": on }));
    let order = json!({ "date": on, "product_id": id, "quantity": "1" });
    send!("production-orders", production(), order);
    let dated = json!({ "date": on });
    send!(
        format!("operations/{id}/cancel"),
        cancel_operation(id),
        dated
    );
    send!(
        format!("fixed-assets/{id}/disposal"),
        dispose_fixed_asset(id),
        dated
    );
    assert_eq!(sent.len(), 18);
    assert_eq!(*seen.lock().unwrap(), sent);
}

#[tokio::test]
async fn a_key_records_its_operation_once() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let till = account(&client, "Caja").await;
    let key = Uuid::now_v7();
    let mut body = json!({ "date": "2026-12-05", "money_account_id": till, "amount": 50000 });
    let first = client.owner_contribution(key, &req(body.clone())).await;
    let again = client.owner_contribution(key, &req(body.clone())).await;
    let first = first.unwrap().operation.header.id;
    assert_eq!(again.unwrap().operation.header.id, first);
    body["amount"] = json!(60000);
    let other = client.owner_contribution(key, &req(body)).await;
    assert_eq!(other.unwrap_err().code(), "idempotency_key_reused");
    let recorded = client.operations(&req(json!({}))).await.unwrap().operations;
    assert_eq!(recorded.len(), 1);
}
