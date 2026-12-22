//! The opening balance (spec §7.7): one `opening` operation that loads what an existing business
//! already has when it starts using GridFlow — money, stock (FIFO layers and serial units),
//! receivables, payables and fixed assets — balanced against OpeningBalanceEquity.
//!
//! There is at most one active opening, and it must come before every other operation: it is
//! refused (`409 opening_exists`) while an opening is active or while any active operation other
//! than an opening or a cancellation exists. It can be cancelled like any operation, after which
//! a new one is allowed again only while nothing else has been recorded. Every later operation
//! must be dated on or after it ([`PostingContext::check_date`]).
//!
//! **Concurrency.** The opening takes the settings locked for change
//! ([`PostingContext::begin_locked`]), not shared: on PostgreSQL two openings then run one after
//! the other, and an opening and any other posting (which holds the settings shared) too, so the
//! one that runs second sees what the first committed and is refused. SQLite serializes every
//! write transaction anyway.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use chrono::{Datelike, Months, NaiveDate};
use gridflow_core::{
    AccountRef, AssetCategory, EntryBuilder, Money, Quantity, SystemAccount, TaxTreatment, convert,
};
use gridflow_store::{
    AssetStatus, Direction, FixedAsset, InventoryLayer, MoneyAccount, MoneyMovement, OpenItem,
    OpenItemKind, OperationKind, OperationLine, Product, ProductKind, SerialItem, SerialMovement,
    SerialStatus, Store,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::asset::annual_rate;
use crate::ops::document::{check_active, check_serials, invalid, parse_currency};
use crate::ops::money::base_value;
use crate::ops::stock::{check_free, read_units};
use crate::ops::{Actor, Posted, PostingContext, checked_sum, referenced};
use crate::validate;

/// The most entries each list of an opening may hold.
pub const MAX_ENTRIES: usize = 5_000;

/// What a business already has and owes on the day it starts using GridFlow.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningRequest {
    /// The day the balances are taken: after the last closed period. Every later operation must
    /// be dated on or after it.
    pub date: NaiveDate,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// Money account balances. Each list may be empty or left out, but not all of them.
    #[serde(default)]
    pub money: Vec<OpeningMoney>,
    /// Goods in stock.
    #[serde(default)]
    pub inventory: Vec<OpeningStock>,
    /// What customers owe.
    #[serde(default)]
    pub receivables: Vec<OpeningOpenItem>,
    /// What the business owes suppliers.
    #[serde(default)]
    pub payables: Vec<OpeningOpenItem>,
    /// Fixed assets already in use.
    #[serde(default)]
    pub assets: Vec<OpeningAsset>,
}

/// The balance of one money account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningMoney {
    /// An active money account.
    pub money_account_id: Uuid,
    /// In minor units of the account's currency; greater than zero.
    #[schema(example = 1_500_000)]
    pub amount: i64,
    /// The exchange rate of the account's currency to the base currency, a decimal string with
    /// up to 6 decimals. Required when the account is in a foreign currency, refused when it is in
    /// the base currency.
    #[schema(example = "17.500000")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
}

/// Goods of one product in stock.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningStock {
    /// An active product that is not a service.
    pub product_id: Uuid,
    /// A positive decimal string with up to 3 decimals; for a serial-tracked product, whole and
    /// equal to the number of `serials`.
    #[schema(value_type = String, example = "10")]
    pub quantity: Quantity,
    /// What the goods cost, in minor units of the base currency; zero or more. It becomes one FIFO
    /// layer, or for a serial-tracked product it must equal the sum of the serials' `cost_base`.
    #[schema(example = 250_000)]
    pub cost_base: i64,
    /// Required for a serial-tracked product, refused for others: one new serial number per unit.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serials: Option<Vec<OpeningSerial>>,
}

/// One unit of a serial-tracked product in stock.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningSerial {
    /// Trimmed, 1 to 64 characters, not yet used for the product and not repeated.
    #[schema(example = "SN-001")]
    pub serial: String,
    /// What the unit cost, in minor units of the base currency; zero or more.
    #[schema(example = 1_200_000)]
    pub cost_base: i64,
}

/// One receivable or payable still open.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningOpenItem {
    /// The customer or supplier: an active contact.
    pub contact_id: Uuid,
    /// The ISO 4217 code of `amount`.
    #[schema(example = "MXN")]
    pub currency: String,
    /// What is owed, in minor units of `currency`; greater than zero.
    #[schema(example = 116_000)]
    pub amount: i64,
    /// The exchange rate of `currency` to the base currency, a decimal string with up to 6
    /// decimals. Required for a foreign currency, refused for the base currency. The open item is
    /// carried at `amount` converted with it.
    #[schema(example = "17.500000")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// The VAT in the amount still pending collection or payment, in minor units of the base
    /// currency: from zero to the amount's base-currency value.
    #[schema(example = 16_000)]
    pub vat_pending_base: i64,
    /// When it falls due: any date, also before the opening date for a balance already overdue,
    /// so that its aging is right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub due_date: Option<NaiveDate>,
}

/// One fixed asset already in use.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningAsset {
    /// 1 to 200 characters after trimming.
    #[schema(example = "Delivery van")]
    pub name: String,
    /// `computer`, `furniture`, `machinery`, `vehicle` or `other`.
    #[schema(value_type = String, example = "vehicle")]
    pub category: AssetCategory,
    /// What it cost before tax, in minor units of the base currency; greater than zero.
    #[schema(example = 30_000_000)]
    pub cost_base: i64,
    /// The straight-line annual depreciation rate in basis points, from 1 to 10000 (100 %).
    /// Defaults to the category's LISR art. 34 rate, as for an asset purchase.
    #[schema(example = 2500)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annual_rate_bp: Option<u32>,
    /// When it started being used: on or before the opening date.
    pub in_service_date: NaiveDate,
    /// The depreciation already accumulated through the opening date's month, in minor units of
    /// the base currency: from zero to `cost_base`. Depreciation continues from the month after.
    #[schema(example = 7_500_000)]
    pub accumulated_base: i64,
}

/// A stock line after the checks that need no stored data.
struct StockLine {
    product_id: Uuid,
    quantity: Quantity,
    cost_base: i64,
    /// Trimmed serial numbers with their costs; empty for a line without serials.
    serials: Vec<(String, i64)>,
}

/// The last day of the month `date` falls in: how far an opening's assets are depreciated.
pub(crate) fn month_end(date: NaiveDate) -> Result<NaiveDate, ApiError> {
    date.with_day(1)
        .and_then(|first| first.checked_add_months(Months::new(1)))
        .and_then(|next| next.pred_opt())
        .ok_or_else(|| ApiError::Validation("date is out of range".into()))
}

fn too_many(len: usize, field: &str) -> Result<(), ApiError> {
    if len > MAX_ENTRIES {
        return invalid(&format!("{field} takes at most {MAX_ENTRIES} entries"));
    }
    Ok(())
}

/// The checks that need no stored data. Returns the trimmed memo, the stock lines and the
/// trimmed asset names.
fn check_request(
    request: &OpeningRequest,
) -> Result<(String, Vec<StockLine>, Vec<String>), ApiError> {
    let memo = validate::memo(request.memo.as_deref())?;
    if request.money.is_empty()
        && request.inventory.is_empty()
        && request.receivables.is_empty()
        && request.payables.is_empty()
        && request.assets.is_empty()
    {
        return invalid("an opening needs at least one balance");
    }
    too_many(request.money.len(), "money")?;
    too_many(request.inventory.len(), "inventory")?;
    too_many(request.receivables.len(), "receivables")?;
    too_many(request.payables.len(), "payables")?;
    too_many(request.assets.len(), "assets")?;

    for line in &request.money {
        if line.amount <= 0 {
            return invalid("money.amount must be greater than zero");
        }
    }

    let mut seen: HashSet<(Uuid, String)> = HashSet::new();
    let mut stock = Vec::with_capacity(request.inventory.len());
    for (index, line) in request.inventory.iter().enumerate() {
        if !line.quantity.is_positive() {
            return invalid("inventory.quantity must be positive");
        }
        if line.cost_base < 0 {
            return invalid("inventory.cost_base must not be negative");
        }
        let mut serials = Vec::new();
        for unit in line.serials.iter().flatten() {
            let serial = validate::serial(&unit.serial).map_err(|error| error.at_line(index))?;
            if !seen.insert((line.product_id, serial.clone())) {
                return Err(
                    ApiError::Validation("a serial number is repeated".into()).at_line(index)
                );
            }
            if unit.cost_base < 0 {
                return invalid("inventory.serials.cost_base must not be negative");
            }
            serials.push((serial, unit.cost_base));
        }
        if !serials.is_empty()
            && checked_sum(serials.iter().map(|(_, cost)| *cost))? != line.cost_base
        {
            return invalid("inventory.cost_base must equal the sum of its serials' cost_base");
        }
        stock.push(StockLine {
            product_id: line.product_id,
            quantity: line.quantity,
            cost_base: line.cost_base,
            serials,
        });
    }

    for (field, items) in [
        ("receivables", &request.receivables),
        ("payables", &request.payables),
    ] {
        for item in items {
            if item.amount <= 0 {
                return invalid(&format!("{field}.amount must be greater than zero"));
            }
            if item.vat_pending_base < 0 {
                return invalid(&format!("{field}.vat_pending_base must not be negative"));
            }
        }
    }

    let mut names = Vec::with_capacity(request.assets.len());
    for asset in &request.assets {
        names.push(validate::name(&asset.name)?);
        if asset.cost_base <= 0 {
            return invalid("assets.cost_base must be greater than zero");
        }
        if asset.accumulated_base < 0 || asset.accumulated_base > asset.cost_base {
            return invalid("assets.accumulated_base must be from zero to cost_base");
        }
        annual_rate(asset.category, asset.annual_rate_bp)?;
        if asset.in_service_date > request.date {
            return invalid("assets.in_service_date must not be after the date");
        }
    }
    Ok((memo, stock, names))
}

/// A receivable or payable read against the store: its currency, rate and base value.
struct PlannedItem {
    contact_id: Uuid,
    currency: gridflow_core::Currency,
    amount: i64,
    amount_base: i64,
    vat_pending_base: i64,
    due_date: Option<NaiveDate>,
}

async fn plan_items(
    ctx: &mut PostingContext,
    field: &str,
    items: &[OpeningOpenItem],
) -> Result<Vec<PlannedItem>, ApiError> {
    let mut planned = Vec::with_capacity(items.len());
    for item in items {
        let currency = parse_currency(&item.currency)?;
        let rate = ctx.doc_currency(currency, item.rate.as_deref())?;
        let amount_base = match rate {
            None => item.amount,
            Some(rate) => convert(Money::new(item.amount, currency), rate, ctx.base())?.minor,
        };
        if amount_base <= 0 {
            return invalid(&format!(
                "{field}.amount is worth less than one minor unit of the base currency"
            ));
        }
        if item.vat_pending_base > amount_base {
            return invalid(&format!(
                "{field}.vat_pending_base must not exceed the amount's base-currency value"
            ));
        }
        let contact = referenced(
            ctx.tx.contact(item.contact_id).await,
            &format!("{field}.contact_id"),
        )?;
        if !contact.active {
            return invalid(&format!("{field}.contact_id must be an active contact"));
        }
        planned.push(PlannedItem {
            contact_id: item.contact_id,
            currency,
            amount: item.amount,
            amount_base,
            vat_pending_base: item.vat_pending_base,
            due_date: item.due_date,
        });
    }
    Ok(planned)
}

fn open_item(op_id: Uuid, kind: OpenItemKind, item: &PlannedItem) -> OpenItem {
    OpenItem {
        id: Uuid::now_v7(),
        operation_id: op_id,
        kind,
        contact_id: Some(item.contact_id),
        currency: item.currency,
        due_date: item.due_date,
        original: item.amount,
        outstanding: item.amount,
        outstanding_base: item.amount_base,
        vat_pending_base: item.vat_pending_base,
        active: true,
    }
}

/// A base-currency line of the opening: no tax, worth `value`.
fn base_line(op_id: Uuid, line_no: usize, description: String, value: i64) -> OperationLine {
    OperationLine {
        operation_id: op_id,
        line_no: i32::try_from(line_no).expect("at most 2 * MAX_ENTRIES lines"),
        product_id: None,
        category_id: None,
        fixed_asset_id: None,
        description,
        quantity: None,
        unit_price: None,
        subtotal: value,
        treatment: TaxTreatment::Exempt,
        tax: 0,
        total: value,
        subtotal_base: value,
        tax_base: 0,
        cost_base: 0,
        source: None,
        adjustment_kind: None,
        production_role: None,
    }
}

/// Records the opening balance: validate → begin with the settings locked for change → refuse if
/// an opening is active or any other operation exists → check the date → read the money
/// accounts and contacts → lock the products → check that no serial number exists → compute →
/// record → layers, serial units, open items, money movements and fixed assets → commit.
///
/// The entry debits each money account with its base-currency value, Inventory with the stock's
/// cost, Accounts receivable with the receivables' base value, pending input VAT with the
/// payables' pending VAT and FixedAssets with the assets' cost; it credits pending output VAT with
/// the receivables' pending VAT, Accounts payable with the payables' base value and Accumulated
/// depreciation with what the assets have accumulated. OpeningBalanceEquity takes the difference,
/// on whichever side it falls. The operation has one line per stock entry (in request order,
/// numbered from 0) followed by one per asset.
pub async fn opening(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: OpeningRequest,
) -> Result<Posted, ApiError> {
    let (memo, stock, names) = check_request(&request)?;

    let mut ctx = PostingContext::begin_locked(store, actor).await?;
    if ctx.opening_date().is_some() {
        return Err(ApiError::OpeningExists("an opening balance already exists"));
    }
    if ctx
        .tx
        .active_operations_exist(&[OperationKind::Opening, OperationKind::Cancellation])
        .await?
    {
        return Err(ApiError::OpeningExists(
            "the opening must come before any other operation",
        ));
    }
    ctx.check_date(request.date)?;
    let base = ctx.base();

    let mut money: Vec<(MoneyAccount, i64, i64)> = Vec::with_capacity(request.money.len());
    for line in &request.money {
        let account = referenced(
            ctx.tx.money_account(line.money_account_id).await,
            "money.money_account_id",
        )?;
        if !account.active {
            return invalid("money.money_account_id must be an active money account");
        }
        let rate = line
            .rate
            .as_deref()
            .map(crate::ops::parse_rate)
            .transpose()?;
        let value = base_value(base, account.currency, line.amount, rate)?;
        money.push((account, line.amount, value));
    }
    let receivables = plan_items(&mut ctx, "receivables", &request.receivables).await?;
    let payables = plan_items(&mut ctx, "payables", &request.payables).await?;

    let product_ids: Vec<Uuid> = stock.iter().map(|line| line.product_id).collect();
    let products: HashMap<Uuid, Product> = if product_ids.is_empty() {
        HashMap::new()
    } else {
        referenced(
            ctx.tx.lock_products(&product_ids).await,
            "inventory.product_id",
        )?
        .into_iter()
        .map(|product| (product.id, product))
        .collect()
    };
    let mut serials_by_product: BTreeMap<Uuid, Vec<String>> = BTreeMap::new();
    for (index, line) in stock.iter().enumerate() {
        let product = &products[&line.product_id];
        check_active(product)?;
        if product.kind == ProductKind::Service {
            return invalid("services cannot be held in stock");
        }
        let serials: Vec<String> = line
            .serials
            .iter()
            .map(|(serial, _)| serial.clone())
            .collect();
        check_serials(product, line.quantity, &serials).map_err(|error| error.at_line(index))?;
        serials_by_product
            .entry(line.product_id)
            .or_default()
            .extend(serials);
    }
    let units = read_units(&mut ctx, &serials_by_product).await?;
    // Defensive: a live serial item belongs to an active operation, which already made this
    // request `409 opening_exists`, so this cannot be reached through the API.
    for (index, line) in stock.iter().enumerate() {
        let serials = line.serials.iter().map(|(serial, _)| serial);
        check_free(&units, line.product_id, serials).map_err(|error| error.at_line(index))?;
    }
    let depreciated_through = month_end(request.date)?;

    let mut op = ctx.new_operation(
        OperationKind::Opening,
        request.date,
        None,
        base,
        None,
        memo.clone(),
    );
    let inventory = checked_sum(stock.iter().map(|line| line.cost_base))?;
    let receivable_base = checked_sum(receivables.iter().map(|item| item.amount_base))?;
    let vat_output = checked_sum(receivables.iter().map(|item| item.vat_pending_base))?;
    let payable_base = checked_sum(payables.iter().map(|item| item.amount_base))?;
    let vat_input = checked_sum(payables.iter().map(|item| item.vat_pending_base))?;
    let fixed = checked_sum(request.assets.iter().map(|asset| asset.cost_base))?;
    let accumulated = checked_sum(request.assets.iter().map(|asset| asset.accumulated_base))?;

    let mut signed: Vec<(AccountRef, i64)> = money
        .iter()
        .map(|(account, _, value)| (AccountRef::Money(account.id), *value))
        .collect();
    signed.extend([
        (AccountRef::System(SystemAccount::Inventory), inventory),
        (
            AccountRef::System(SystemAccount::AccountsReceivable),
            receivable_base,
        ),
        (
            AccountRef::System(SystemAccount::VatOutputPending),
            -vat_output,
        ),
        (
            AccountRef::System(SystemAccount::VatInputPending),
            vat_input,
        ),
        (
            AccountRef::System(SystemAccount::AccountsPayable),
            -payable_base,
        ),
        (AccountRef::System(SystemAccount::FixedAssets), fixed),
        (
            AccountRef::System(SystemAccount::AccumulatedDepreciation),
            -accumulated,
        ),
    ]);
    if signed.iter().all(|(_, amount)| *amount == 0) {
        return invalid("an opening needs at least one balance that is not zero");
    }
    let net = checked_sum(signed.iter().map(|(_, amount)| *amount))?;
    let mut entry = EntryBuilder::new(request.date, memo);
    for (account, amount) in signed {
        entry.add(account, None, amount);
    }
    entry.add(
        AccountRef::System(SystemAccount::OpeningBalanceEquity),
        None,
        net.checked_neg()
            .ok_or_else(|| ApiError::from(gridflow_core::CoreError::Overflow))?,
    );

    let mut lines = Vec::with_capacity(stock.len() + request.assets.len());
    for (line_no, line) in stock.iter().enumerate() {
        let product = &products[&line.product_id];
        let mut row = base_line(op.id, line_no, product.name.clone(), line.cost_base);
        row.product_id = Some(product.id);
        row.quantity = Some(line.quantity);
        lines.push(row);
    }
    let mut assets = Vec::with_capacity(request.assets.len());
    for (asset, name) in request.assets.iter().zip(names) {
        let fixed_asset = FixedAsset {
            id: Uuid::now_v7(),
            operation_id: op.id,
            name: name.clone(),
            category: asset.category,
            cost_base: asset.cost_base,
            annual_rate_bp: annual_rate(asset.category, asset.annual_rate_bp)?,
            in_service_date: asset.in_service_date,
            depreciated_through: Some(depreciated_through),
            accumulated_base: asset.accumulated_base,
            status: AssetStatus::Active,
            disposal_operation_id: None,
        };
        let mut row = base_line(op.id, lines.len(), name, asset.cost_base);
        row.fixed_asset_id = Some(fixed_asset.id);
        lines.push(row);
        assets.push(fixed_asset);
    }

    ctx.record(&mut op, &lines, entry).await?;
    let mut movements = Vec::new();
    for (line, row) in stock.iter().zip(&lines) {
        if line.serials.is_empty() {
            ctx.tx
                .insert_layer(&InventoryLayer {
                    id: Uuid::now_v7(),
                    product_id: line.product_id,
                    operation_id: op.id,
                    line_no: row.line_no,
                    date: op.date,
                    qty_in: line.quantity,
                    cost_in: line.cost_base,
                    qty_remaining: line.quantity,
                    cost_remaining: line.cost_base,
                    active: true,
                })
                .await?;
            continue;
        }
        for (serial, cost) in &line.serials {
            let unit = SerialItem {
                id: Uuid::now_v7(),
                product_id: line.product_id,
                serial: serial.clone(),
                cost: *cost,
                status: SerialStatus::InStock,
            };
            ctx.tx.insert_serial_item(&unit).await?;
            movements.push(SerialMovement {
                serial_item_id: unit.id,
                operation_id: op.id,
                line_no: row.line_no,
                direction: Direction::In,
                cost: *cost,
            });
        }
    }
    if !movements.is_empty() {
        ctx.tx.insert_serial_movements(&movements).await?;
    }
    for item in &receivables {
        ctx.tx
            .insert_open_item(&open_item(op.id, OpenItemKind::Receivable, item))
            .await?;
    }
    for item in &payables {
        ctx.tx
            .insert_open_item(&open_item(op.id, OpenItemKind::Payable, item))
            .await?;
    }
    let money_rows: Vec<MoneyMovement> = money
        .iter()
        .map(|(account, amount, value)| MoneyMovement {
            id: Uuid::now_v7(),
            operation_id: op.id,
            account_id: account.id,
            amount: *amount,
            amount_base: *value,
        })
        .collect();
    if !money_rows.is_empty() {
        ctx.write_money_movements(&money_rows).await?;
    }
    for asset in &assets {
        ctx.tx.insert_fixed_asset(asset).await?;
    }
    ctx.finish(op.id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[test]
    fn assets_are_depreciated_through_the_opening_month() {
        assert_eq!(month_end(day(2023, 3, 1)).unwrap(), day(2023, 3, 31));
        assert_eq!(month_end(day(2023, 3, 31)).unwrap(), day(2023, 3, 31));
        assert_eq!(month_end(day(2024, 2, 10)).unwrap(), day(2024, 2, 29));
        assert_eq!(month_end(day(2023, 12, 15)).unwrap(), day(2023, 12, 31));
        assert!(month_end(NaiveDate::MAX).is_err());
    }
}
