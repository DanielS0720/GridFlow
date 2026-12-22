//! The HTTP routes, all mounted under `/api/v1`.

use axum::extract::DefaultBodyLimit;
use utoipa_axum::router::{OpenApiRouter, UtoipaMethodRouterExt};
use utoipa_axum::routes;

use crate::AppState;

pub mod auth;
pub mod backup;
pub mod business_profile;
pub mod categories;
pub mod contacts;
pub mod cost_corrections;
pub mod discounts;
pub mod exchange_rates;
pub mod expenses;
pub mod fixed_assets;
pub mod health;
pub mod inventory_adjustments;
pub mod money_accounts;
pub mod money_movements;
pub mod open_items;
pub mod opening;
pub mod operations;
pub mod periods;
pub mod production;
pub mod products;
pub mod purchases;
pub mod recipes;
pub mod reports;
pub mod returns;
pub mod sales;
pub mod sessions;
pub mod settings;
pub mod settlements;
pub mod setup;
pub mod users;

/// The routes of the v1 API, with paths relative to `/api/v1`.
pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(health::health))
        .routes(routes!(setup::setup))
        .routes(routes!(auth::login))
        .routes(routes!(auth::logout))
        .routes(routes!(auth::me))
        .routes(routes!(auth::list_sessions))
        .routes(routes!(auth::revoke_session))
        .routes(routes!(sessions::list_all_sessions))
        .routes(routes!(sessions::revoke_any_session))
        .routes(routes!(users::list_users, users::create_user))
        .routes(routes!(users::update_user))
        .routes(routes!(users::set_password))
        .routes(routes!(settings::get_settings, settings::update_settings))
        .routes(routes!(
            business_profile::get_business_profile,
            business_profile::update_business_profile
        ))
        .routes(routes!(
            business_profile::get_logo,
            business_profile::delete_logo
        ))
        .routes(
            routes!(business_profile::put_logo)
                .layer(DefaultBodyLimit::max(crate::logo::MAX_BYTES)),
        )
        .routes(routes!(
            categories::list_categories,
            categories::create_category
        ))
        .routes(routes!(categories::update_category))
        .routes(routes!(contacts::list_contacts, contacts::create_contact))
        .routes(routes!(contacts::update_contact))
        .routes(routes!(
            money_accounts::list_money_accounts,
            money_accounts::create_money_account
        ))
        .routes(routes!(money_accounts::update_money_account))
        .routes(routes!(products::list_products, products::create_product))
        .routes(routes!(products::update_product))
        .routes(routes!(products::list_serials))
        .routes(routes!(recipes::list_recipes))
        .routes(routes!(
            recipes::get_recipe,
            recipes::put_recipe,
            recipes::delete_recipe
        ))
        .routes(routes!(production::create_production_order))
        .routes(routes!(purchases::create_purchase))
        .routes(routes!(sales::create_sale))
        .routes(routes!(returns::create_customer_return))
        .routes(routes!(returns::create_supplier_return))
        .routes(routes!(discounts::create_sale_discount))
        .routes(routes!(discounts::create_purchase_discount))
        .routes(routes!(expenses::create_expense))
        .routes(routes!(inventory_adjustments::create_inventory_adjustment))
        .routes(routes!(
            fixed_assets::list_fixed_assets,
            fixed_assets::create_fixed_asset
        ))
        .routes(routes!(fixed_assets::dispose_fixed_asset))
        .routes(routes!(settlements::create_collection))
        .routes(routes!(settlements::create_payment))
        .routes(routes!(money_movements::create_transfer))
        .routes(routes!(money_movements::create_owner_contribution))
        .routes(routes!(money_movements::create_owner_withdrawal))
        .routes(routes!(operations::list_operations))
        .routes(routes!(operations::get_operation))
        .routes(routes!(operations::cancel_operation))
        .routes(routes!(open_items::list_open_items))
        .routes(routes!(periods::close_period))
        .routes(routes!(opening::create_opening))
        .routes(routes!(cost_corrections::create_cost_correction))
        .routes(routes!(exchange_rates::suggested_exchange_rate))
        .routes(routes!(reports::income_statement))
        .routes(routes!(reports::income_statement_sankey_svg))
        .routes(routes!(reports::income_statement_sankey_png))
        .routes(routes!(reports::income_statement_pdf))
        .routes(routes!(reports::expenses))
        .routes(routes!(reports::sales))
        .routes(routes!(reports::vat))
        .routes(routes!(reports::inventory))
        .routes(routes!(reports::receivables))
        .routes(routes!(reports::payables))
        .routes(routes!(reports::money_accounts))
        .routes(routes!(reports::fixed_assets))
        .routes(routes!(reports::expenses_pdf))
        .routes(routes!(reports::sales_pdf))
        .routes(routes!(reports::inventory_pdf))
        .routes(routes!(reports::vat_pdf))
        .routes(routes!(reports::receivables_pdf))
        .routes(routes!(reports::payables_pdf))
        .routes(routes!(reports::money_accounts_pdf))
        .routes(routes!(reports::fixed_assets_pdf))
        .routes(routes!(reports::package_pdf))
        .routes(routes!(backup::download_backup))
}
