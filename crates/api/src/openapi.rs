//! The OpenAPI document and the interactive documentation page.

use std::sync::Arc;

use axum::routing::get;
use axum::{Json, Router};
use tower_http::compression::CompressionLayer;
use utoipa::openapi::OpenApi as OpenApiDocument;
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_swagger_ui::{Config, SwaggerUi};

use crate::AppState;

/// The static part of the OpenAPI document; routes add their own paths and schemas.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "GridFlow API",
        description = "REST API of GridFlow, an open-source accounting tool for small businesses.\n\nEvery error is a JSON `{\"code\", \"message\"}`; a stock, serial number, recipe input or production input error about one line of the request adds `\"details\": {\"line\"}`, the 0-based index of that line. The `409` codes of operations are `period_closed`, `insufficient_stock`, `insufficient_stock_at_date`, `serial_taken`, `serial_unavailable`, `serial_unavailable_at_date`, `layer_consumed`, `has_dependents`, `already_cancelled`, `not_cancellable`, `asset_not_active`, `opening_exists`, `no_opening` and `idempotency_key_reused`. A return, discount, collection or payment dated before its document is `422 before_source_date`. Every request that records one operation takes an optional `Idempotency-Key` header, a UUID chosen by the client: sent again with the same key, method, path and body it answers with the operation already recorded and `Idempotency-Replayed: true`, and never records a second one. Exchange-rate suggestions add `409 fx_source_disabled` (no source is configured) and `502 fx_source_error` (the source failed)."
    ),
    tags(
        (name = "health", description = "Server liveness and compatibility"),
        (name = "setup", description = "First-run setup of the business and its owner"),
        (name = "auth", description = "Login, logout and the caller's sessions"),
        (name = "sessions", description = "Every user's active sessions, for owners only"),
        (name = "users", description = "User accounts and roles, for owners only"),
        (name = "settings", description = "Business-wide settings: any signed-in user reads, owners change"),
        (name = "business-profile", description = "The business identity printed on reports: legal name, contact details, brand colours and logo. Any signed-in user reads, owners change"),
        (name = "categories", description = "Income statement categories: any signed-in user reads, owners and bookkeepers write"),
        (name = "contacts", description = "Customers and suppliers: any signed-in user reads, owners and bookkeepers write"),
        (name = "money-accounts", description = "Cash, bank and card accounts: any signed-in user reads, owners and bookkeepers write"),
        (name = "products", description = "Products and services: any signed-in user reads, owners and bookkeepers write"),
        (name = "recipes", description = "What a finished good is made of, and how many units one batch yields"),
        (name = "production", description = "Turning raw materials into finished goods"),
        (name = "purchases", description = "Purchases of goods for stock, on credit or for cash: owners and bookkeepers"),
        (name = "sales", description = "Sales of goods and services, on credit or for cash, costed by FIFO or serial number: owners and bookkeepers"),
        (name = "customer-returns", description = "Goods customers return from sales, reducing the receivable or refunding: owners and bookkeepers"),
        (name = "supplier-returns", description = "Goods sent back to suppliers from purchases, reducing the payable or refunded: owners and bookkeepers"),
        (name = "sale-discounts", description = "Discounts (credit notes) on sales without goods moving, reducing the receivable or refunding: owners and bookkeepers"),
        (name = "purchase-discounts", description = "Discounts (credit notes) on purchases without goods moving, lowering stock cost or cost of sales: owners and bookkeepers"),
        (name = "expenses", description = "Costs, fees and taxes posted to expense categories, on credit or for cash: owners and bookkeepers"),
        (name = "fixed-assets", description = "Fixed assets with monthly straight-line depreciation, sold or written off: any signed-in user reads, owners and bookkeepers write"),
        (name = "inventory-adjustments", description = "Shrinkage and physical-count shortages and surpluses, in the base currency: owners and bookkeepers"),
        (name = "collections", description = "Collections of receivables with realized exchange differences and cash-basis VAT: owners and bookkeepers"),
        (name = "payments", description = "Payments of payables with realized exchange differences and cash-basis VAT: owners and bookkeepers"),
        (name = "transfers", description = "Transfers between money accounts, outside the income statement: owners and bookkeepers"),
        (name = "owner-contributions", description = "Money the owner puts into a money account, posted to owner equity: owners and bookkeepers"),
        (name = "owner-withdrawals", description = "Money the owner takes out of a money account, posted to owner equity: owners and bookkeepers"),
        (name = "operations", description = "Every recorded operation with its lines, settlements, money movements and journal entry: any signed-in user reads"),
        (name = "open-items", description = "Receivables and payables: any signed-in user reads"),
        (name = "periods", description = "Closing accounting periods, posting the depreciation due: owners only"),
        (name = "opening", description = "The opening balance of money, stock, receivables, payables and fixed assets, recorded before any other operation, and corrections of the cost of what is left of its stock: owners only"),
        (name = "exchange-rates", description = "Exchange rates suggested by Banxico's FIX series, only a suggestion: any signed-in user reads"),
        (name = "reports", description = "Reports computed on request from the ledger, in Spanish or English, with comparatives: any signed-in user reads"),
        (name = "backup", description = "A full copy of a SQLite database, for owners only"),
    ),
    modifiers(&BearerAuth)
)]
pub struct ApiDoc;

/// The name of the security scheme that protected routes list under `security`.
pub const BEARER_SCHEME: &str = "bearer";

/// Registers the `bearer` HTTP security scheme: the opaque token `POST /auth/login` returns.
struct BearerAuth;

impl Modify for BearerAuth {
    fn modify(&self, openapi: &mut OpenApiDocument) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            BEARER_SCHEME,
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("opaque")
                    .description(Some(
                        "The `token` returned by `POST /api/v1/auth/login`, sent as `Authorization: Bearer <token>`.",
                    ))
                    .build(),
            ),
        );
    }
}

/// Where the OpenAPI document is served.
pub const OPENAPI_PATH: &str = "/api/v1/openapi.json";
/// Where the interactive documentation page is served.
pub const DOCS_PATH: &str = "/docs";

/// Serves `document` as JSON at [`OPENAPI_PATH`] and as a Swagger UI page at [`DOCS_PATH`].
///
/// Swagger UI's files are compiled into the binary, so the page loads with no internet access,
/// and its online validator badge is turned off. `GET /docs` redirects to `/docs/`.
///
/// Those files are gzipped for a client that accepts it: they are over 1 MiB. Nothing under
/// `/api/v1` is, the document included: compressing an answer that mixes secrets with what the
/// caller sent would let its size give the secrets away (BREACH).
pub fn docs_router(document: OpenApiDocument) -> Router<AppState> {
    let page: Router<AppState> = SwaggerUi::new(DOCS_PATH)
        .config(Config::new([OPENAPI_PATH]).validator_url("none"))
        .into();
    let document = Arc::new(document);
    page.layer(CompressionLayer::new())
        .route(OPENAPI_PATH, get(move || async move { Json(document) }))
}
