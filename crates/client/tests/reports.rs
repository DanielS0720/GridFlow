mod common;

use std::time::Duration;

use common::{owner, req, spawn_api, spawn_api_with};
use gridflow_api::RenderLimiter;
use gridflow_api::reports::i18n::Lang;
use gridflow_api::reports::query::{PeriodKind, ReportQuery};
use gridflow_client::{ApiClient, ClientError, ReportFile};
use serde_json::json;
use uuid::Uuid;

fn march(lang: Option<Lang>) -> ReportQuery {
    ReportQuery {
        period: Some(PeriodKind::Month),
        year: Some(2026),
        month: Some(3),
        lang,
        ..ReportQuery::default()
    }
}

async fn seed_march(client: &ApiClient) {
    let cable = client
        .create_product(&req(
            json!({ "name": "Cable", "kind": "resale", "unit": "pza" }),
        ))
        .await
        .unwrap()
        .product
        .id;
    client
        .purchase(Uuid::now_v7(), &req(json!({
            "date": "2026-03-02",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "2", "unit_price": 50000, "tax": "exempt" }],
        })))
        .await
        .unwrap();
    client
        .sale(Uuid::now_v7(), &req(json!({
            "date": "2026-03-10",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "product_id": cable, "quantity": "1", "unit_price": 100000, "tax": "exempt" }],
        })))
        .await
        .unwrap();
    let rent = client
        .create_category(&req(
            json!({ "name": "Mantenimiento de equipo", "level": "operating_expenses" }),
        ))
        .await
        .unwrap()
        .category
        .id;
    client
        .expense(Uuid::now_v7(), &req(json!({
            "date": "2026-03-12",
            "currency": "MXN",
            "payment": { "type": "credit" },
            "lines": [{ "category_id": rent, "description": "Servicio", "subtotal": 30000, "tax": "exempt" }],
        })))
        .await
        .unwrap();
}

#[tokio::test]
async fn every_json_report_decodes() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    seed_march(&client).await;
    let query = march(None);

    let income = client.income_statement(&query).await.unwrap();
    assert_eq!(income.statement.revenue.total, 100_000);
    let expenses = client.expenses_report(&query).await.unwrap();
    assert_eq!(expenses.total, 80_000);
    let operating = expenses
        .levels
        .iter()
        .find(|level| level.key == "operating_expenses")
        .unwrap();
    assert_eq!(operating.total, 30_000);
    let sales = client.sales_report(&query).await.unwrap();
    assert_eq!(sales.totals.revenue, 100_000);
    client.vat_report(&query).await.unwrap();
    let inventory = client.inventory_report(&query).await.unwrap();
    assert_eq!(inventory.currency, "MXN");
    let receivables = client.receivables_report(&query).await.unwrap();
    assert_eq!(receivables.total, 100_000);
    assert_eq!(receivables.rows.len(), 1);
    let payables = client.payables_report(&query).await.unwrap();
    assert!(payables.total > 0);
    client.money_accounts_report(&query).await.unwrap();
    let assets = client.fixed_assets_report(&query).await.unwrap();
    assert_eq!(assets.currency, "MXN");
}

#[tokio::test]
async fn an_invalid_period_is_a_validation_error() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    let query = ReportQuery {
        period: Some(PeriodKind::Month),
        year: Some(2026),
        ..ReportQuery::default()
    };
    match client.income_statement(&query).await.unwrap_err() {
        ClientError::Api { status, code, .. } => {
            assert_eq!(status, 422);
            assert_eq!(code, "validation_error");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_report_without_a_token_is_unauthenticated() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    client.set_token(None);
    assert!(matches!(
        client.income_statement(&march(None)).await.unwrap_err(),
        ClientError::Unauthenticated
    ));
    assert!(matches!(
        client
            .download_pdf(ReportFile::Package, &march(None))
            .await
            .unwrap_err(),
        ClientError::Unauthenticated
    ));
}

#[tokio::test]
async fn pdf_download_has_name_and_magic() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    seed_march(&client).await;

    let spanish = client
        .download_pdf(ReportFile::IncomeStatement, &march(Some(Lang::Es)))
        .await
        .unwrap();
    assert_eq!(spanish.file_name, "estado-de-resultados-2026-03.pdf");
    assert_eq!(spanish.media_type, "application/pdf");
    assert!(spanish.bytes.starts_with(b"%PDF"));

    let english = client
        .download_pdf(ReportFile::Receivables, &march(Some(Lang::En)))
        .await
        .unwrap();
    assert_eq!(english.file_name, "receivables-2026-03.pdf");
    assert!(english.bytes.starts_with(b"%PDF"));
}

#[tokio::test]
async fn png_download() {
    let server = spawn_api().await;
    let client = owner(&server).await;
    seed_march(&client).await;

    let png = client.sankey_png(&march(None), 1).await.unwrap();
    assert_eq!(png.file_name, "sankey.png");
    assert_eq!(png.media_type, "image/png");
    assert!(png.bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
    let size = image::load_from_memory(&png.bytes).unwrap();
    assert_eq!((size.width(), size.height()), (1200, 600));

    match client.sankey_png(&march(None), 9).await.unwrap_err() {
        ClientError::Api { status, code, .. } => {
            assert_eq!(status, 422);
            assert_eq!(code, "validation_error");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn busy_maps_to_retry_after() {
    let limiter = RenderLimiter::new(1, Duration::ZERO);
    let _held = limiter.try_hold().unwrap();
    let server = spawn_api_with(limiter).await;
    let client = owner(&server).await;

    assert_eq!(
        client
            .download_pdf(ReportFile::Package, &march(None))
            .await
            .unwrap_err(),
        ClientError::Busy {
            retry_after: Some(5)
        }
    );
    assert_eq!(
        client.sankey_png(&march(None), 2).await.unwrap_err(),
        ClientError::Busy {
            retry_after: Some(5)
        }
    );
    client.income_statement(&march(None)).await.unwrap();
}
