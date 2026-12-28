//! `/api/v1/operations`: every recorded business event, with what it wrote.

use axum::Json;
use axum::extract::State;
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use gridflow_core::{AccountRef, ExchangeRate, JournalEntry, Quantity, TaxTreatment};
use gridflow_store::{
    ListedOperation, MoneyMovement, Operation, OperationDetail, OperationFilter, OperationKind,
    OperationLine, OperationStatus, Produced, ProductionRole, SettlementRow, StockLeft,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::AppState;
use crate::auth::extract::{AuthUser, Writer};
use crate::error::{ApiError, ErrorBody};
use crate::extract::{ApiPath, ApiQuery, IdempotencyHeader, Recording};
use crate::ops::Actor;
use crate::ops::cancel::{CancelRequest, cancel};
use crate::routes::purchases::{PostedOperationResponse, RecordedResponse, recorded};

/// An exchange rate as the API shows it: a decimal string with exactly 6 decimals.
pub(crate) fn rate_text(rate: ExchangeRate) -> String {
    format!("{}.{:06}", rate.micro / 1_000_000, rate.micro % 1_000_000)
}

/// The header of an operation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct OperationDto {
    pub id: Uuid,
    /// What the operation is, such as `purchase`, `sale` or `production`.
    #[schema(value_type = String, example = "purchase")]
    pub kind: OperationKind,
    pub date: NaiveDate,
    pub contact_id: Option<Uuid>,
    /// The document currency every amount of its lines is in. For a transfer, which has no
    /// lines, it is the sending money account's currency and informational only.
    #[schema(value_type = String, example = "MXN")]
    pub currency: String,
    /// The exchange rate to the base currency, as a decimal string, or `null` in the base
    /// currency. For a transfer, which has no lines, it is informational: it is what the request
    /// stated, and `null` when either money account is in the base currency (a transfer from a
    /// foreign account into a base-currency account has `rate: null`). The base values of a
    /// transfer come from `movements` and `entry`, never from `amount × rate`.
    #[schema(example = "17.500000")]
    pub rate: Option<String>,
    pub memo: String,
    /// `active` or `cancelled`.
    #[schema(value_type = String, example = "active")]
    pub status: OperationStatus,
    /// The operation this one belongs to, such as the sale a return is about.
    pub related_id: Option<Uuid>,
    /// The operation this one cancels.
    pub cancels_id: Option<Uuid>,
    pub journal_entry_id: Uuid,
    /// The user who recorded it.
    pub created_by: Uuid,
    pub created_at: DateTime<Utc>,
    /// What a production order made. Only in the list of operations (`GET /operations`), and left
    /// out for every other kind; the `output` line of one operation says the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub produced: Option<ProducedDto>,
}

/// What a production order made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct ProducedDto {
    pub product_id: Uuid,
    /// The product's name when the order was recorded.
    #[schema(example = "Pastel de vainilla")]
    pub name: String,
    /// In the product's own unit, a decimal string with up to 3 decimals.
    #[schema(value_type = String, example = "10")]
    pub quantity: Quantity,
    /// The product's own unit.
    #[schema(example = "pza")]
    pub unit: String,
    /// What the goods were worth when the order put them into stock, which is what its inputs
    /// cost. In minor units of the base currency.
    #[schema(example = 49_700)]
    pub cost_base: i64,
}

impl From<Produced> for ProducedDto {
    fn from(made: Produced) -> Self {
        ProducedDto {
            product_id: made.product_id,
            name: made.name,
            quantity: made.quantity,
            unit: made.unit,
            cost_base: made.cost_base,
        }
    }
}

impl From<Operation> for OperationDto {
    fn from(op: Operation) -> Self {
        OperationDto {
            id: op.id,
            kind: op.kind,
            date: op.date,
            contact_id: op.contact_id,
            currency: op.currency.code().to_owned(),
            rate: op.rate.map(rate_text),
            memo: op.memo,
            status: op.status,
            related_id: op.related_id,
            cancels_id: op.cancels_id,
            journal_entry_id: op.journal_entry_id,
            created_by: op.created_by,
            created_at: op.created_at,
            produced: None,
        }
    }
}

impl From<ListedOperation> for OperationDto {
    fn from(row: ListedOperation) -> Self {
        OperationDto {
            produced: row.produced.map(Into::into),
            ..row.operation.into()
        }
    }
}

/// One line of an operation. Amounts are minor units of the operation's currency, except the
/// `*_base` ones, which are in the base currency.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct OperationLineDto {
    pub line_no: i32,
    pub product_id: Option<Uuid>,
    pub category_id: Option<Uuid>,
    pub fixed_asset_id: Option<Uuid>,
    pub description: String,
    /// A decimal string with up to 3 decimals.
    #[schema(value_type = Option<String>, example = "2")]
    pub quantity: Option<Quantity>,
    pub unit_price: Option<i64>,
    pub subtotal: i64,
    /// `{"rate":{"basis_points":1600}}` or `"exempt"`.
    #[schema(value_type = Object)]
    pub treatment: TaxTreatment,
    pub tax: i64,
    pub total: i64,
    pub subtotal_base: i64,
    pub tax_base: i64,
    /// The inventory cost the line took out of stock, in the base currency. On the `output` line
    /// of a production order, what the goods it put into stock are worth. On a line of a cost
    /// correction, what is left of the goods costs since.
    pub cost_base: i64,
    /// The operation and line this line reduces or reverses.
    pub source_operation_id: Option<Uuid>,
    pub source_line_no: Option<i32>,
    /// Which side of a production order the line is on, `input` or `output`. Left out on the
    /// lines of every other operation.
    #[schema(value_type = Option<String>, example = "input")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub production_role: Option<ProductionRole>,
}

impl From<OperationLine> for OperationLineDto {
    fn from(line: OperationLine) -> Self {
        OperationLineDto {
            line_no: line.line_no,
            product_id: line.product_id,
            category_id: line.category_id,
            fixed_asset_id: line.fixed_asset_id,
            description: line.description,
            quantity: line.quantity,
            unit_price: line.unit_price,
            subtotal: line.subtotal,
            treatment: line.treatment,
            tax: line.tax,
            total: line.total,
            subtotal_base: line.subtotal_base,
            tax_base: line.tax_base,
            cost_base: line.cost_base,
            source_operation_id: line.source.map(|(id, _)| id),
            source_line_no: line.source.map(|(_, line_no)| line_no),
            production_role: line.production_role,
        }
    }
}

/// One payment or collection applied to an open item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct SettlementDto {
    pub id: Uuid,
    pub open_item_id: Uuid,
    /// In minor units of the open item's currency.
    pub amount: i64,
    /// The base value the paid part was carried at.
    pub carrying_base: i64,
    /// The base value actually paid; the difference to `carrying_base` is an exchange gain or
    /// loss.
    pub paid_base: i64,
    /// The VAT moved from pending to collected or paid, in the base currency.
    pub vat_base: i64,
}

impl From<SettlementRow> for SettlementDto {
    fn from(row: SettlementRow) -> Self {
        SettlementDto {
            id: row.id,
            open_item_id: row.open_item_id,
            amount: row.amount,
            carrying_base: row.carrying_base,
            paid_base: row.paid_base,
            vat_base: row.vat_base,
        }
    }
}

/// Money entering (positive) or leaving (negative) a money account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct MoneyMovementDto {
    pub id: Uuid,
    pub money_account_id: Uuid,
    /// In minor units of the account's currency.
    pub amount: i64,
    pub amount_base: i64,
}

impl From<MoneyMovement> for MoneyMovementDto {
    fn from(row: MoneyMovement) -> Self {
        MoneyMovementDto {
            id: row.id,
            money_account_id: row.account_id,
            amount: row.amount,
            amount_base: row.amount_base,
        }
    }
}

/// One line of a journal entry, in minor units of the base currency.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct JournalLineDto {
    /// A system account such as `inventory` or `accounts_payable`, or `money` for a money
    /// account.
    #[schema(example = "inventory")]
    pub account: String,
    /// The money account, when `account` is `money`.
    pub money_account_id: Option<Uuid>,
    pub debit: i64,
    pub credit: i64,
    pub category_id: Option<Uuid>,
}

/// The balanced journal entry an operation posted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct JournalEntryDto {
    pub id: Uuid,
    pub date: NaiveDate,
    pub memo: String,
    /// The entry this one reverses.
    pub reverses: Option<Uuid>,
    pub lines: Vec<JournalLineDto>,
}

impl From<JournalEntry> for JournalEntryDto {
    fn from(entry: JournalEntry) -> Self {
        JournalEntryDto {
            id: entry.id,
            date: entry.date,
            memo: entry.memo,
            reverses: entry.reverses,
            lines: entry
                .lines
                .into_iter()
                .map(|line| {
                    let (account, money_account_id) = match line.account {
                        AccountRef::System(account) => (account.key().to_owned(), None),
                        AccountRef::Money(id) => ("money".to_owned(), Some(id)),
                    };
                    JournalLineDto {
                        account,
                        money_account_id,
                        debit: line.debit,
                        credit: line.credit,
                        category_id: line.category_id,
                    }
                })
                .collect(),
        }
    }
}

/// What is left of the goods of one line of the active opening, or one of its serial units still
/// in stock.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct StockLeftDto {
    /// The `line_no` of the line of the opening.
    pub line_no: i32,
    /// The unit, for a serial-tracked product; left out for others.
    #[schema(example = "SN-001")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// How much is left, a decimal string with up to 3 decimals.
    #[schema(value_type = String, example = "6")]
    pub quantity: Quantity,
    /// What the whole line, or the unit, cost as it was loaded, before any cost correction. In
    /// minor units of the base currency, as `cost_base`.
    pub loaded_base: i64,
    /// What `quantity` costs now.
    pub cost_base: i64,
}

impl From<StockLeft> for StockLeftDto {
    fn from(left: StockLeft) -> Self {
        StockLeftDto {
            line_no: left.line_no,
            serial: left.serial,
            quantity: left.quantity,
            loaded_base: left.loaded_base,
            cost_base: left.cost_base,
        }
    }
}

/// An operation with everything it wrote.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct OperationDetailDto {
    #[serde(flatten)]
    pub header: OperationDto,
    pub lines: Vec<OperationLineDto>,
    pub settlements: Vec<SettlementDto>,
    pub movements: Vec<MoneyMovementDto>,
    pub entry: JournalEntryDto,
    /// Only when `GET /operations/{id}` reads the active opening: what is left now of its goods.
    /// A line with a product and nothing here is used up. Left out when it is empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stock_left: Vec<StockLeftDto>,
}

impl From<OperationDetail> for OperationDetailDto {
    fn from(detail: OperationDetail) -> Self {
        OperationDetailDto {
            header: detail.operation.into(),
            lines: detail.lines.into_iter().map(Into::into).collect(),
            settlements: detail.settlements.into_iter().map(Into::into).collect(),
            movements: detail.movements.into_iter().map(Into::into).collect(),
            entry: detail.entry.into(),
            stock_left: Vec::new(),
        }
    }
}

/// One operation.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OperationResponse {
    pub operation: OperationDetailDto,
}

/// One page of operations, newest first.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OperationsResponse {
    pub operations: Vec<OperationDto>,
    /// Pass it as `cursor` to read the next page, or `null` on the last page. The text is
    /// opaque: use it as it is.
    #[schema(example = "2027-01-11_0192f5a0-0000-7000-8000-000000000001")]
    pub next_cursor: Option<String>,
}

/// The most operations a page holds, and how many it holds when `limit` is left out.
const MAX_PAGE: u32 = 500;

/// The cursor that continues the list after `operation`: `<YYYY-MM-DD>_<uuid>`.
fn encode_cursor(operation: &Operation) -> String {
    format!("{}_{}", operation.date, operation.id)
}

/// The `(date, id)` a cursor stands for. Only the text [`encode_cursor`] writes is accepted:
/// the lowercase hyphenated id, and a date of four digits.
fn decode_cursor(text: &str) -> Result<(NaiveDate, Uuid), ApiError> {
    let malformed = || ApiError::Validation("cursor is not valid".to_owned());
    let (date_text, id_text) = text.split_once('_').ok_or_else(malformed)?;
    let date = NaiveDate::parse_from_str(date_text, "%Y-%m-%d").map_err(|_| malformed())?;
    let id = Uuid::parse_str(id_text).map_err(|_| malformed())?;
    let canonical = (0..=9999).contains(&date.year())
        && date.to_string() == date_text
        && id.to_string() == id_text;
    if canonical {
        Ok((date, id))
    } else {
        Err(malformed())
    }
}

/// Narrows the list of operations. Every parameter left out matches everything.
#[derive(Debug, Clone, Serialize, Deserialize, IntoParams)]
#[serde(deny_unknown_fields)]
#[into_params(parameter_in = Query)]
pub struct OperationsQuery {
    /// Only operations of this kind, such as `purchase` or `production`.
    #[param(value_type = Option<String>, example = "purchase")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<OperationKind>,
    /// Only operations dated on or after this day.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<NaiveDate>,
    /// Only operations dated on or before this day.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<NaiveDate>,
    /// `active` or `cancelled`.
    #[param(value_type = Option<String>, example = "active")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<OperationStatus>,
    /// Only operations with this contact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<Uuid>,
    /// How many operations to return, from 1 to 500. Defaults to 500.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page: the list continues after it. Keep the other
    /// parameters the same from page to page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// Lists operations, newest first (by date, then id), a page at a time: at most `limit` (500 by
/// default) come back with a `next_cursor` to pass as `cursor` for the next page, or `null` when
/// there are no more. A production order says what it made in `produced`. Any signed-in user can
/// read them.
#[utoipa::path(
    get,
    path = "/operations",
    tag = "operations",
    security(("bearer" = [])),
    params(OperationsQuery),
    responses(
        (status = 200, description = "The matching operations", body = OperationsResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "A parameter is invalid or unknown, `limit` is outside 1 to 500 or `cursor` is not one this API gave (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn list_operations(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiQuery(query): ApiQuery<OperationsQuery>,
) -> Result<Json<OperationsResponse>, ApiError> {
    let limit = match query.limit {
        None => MAX_PAGE,
        Some(limit) if (1..=MAX_PAGE).contains(&limit) => limit,
        Some(_) => {
            return Err(ApiError::Validation(format!(
                "limit must be between 1 and {MAX_PAGE}"
            )));
        }
    };
    let after = query.cursor.as_deref().map(decode_cursor).transpose()?;
    let mut operations = state
        .store
        .list_operations(OperationFilter {
            kind: query.kind,
            from: query.from,
            to: query.to,
            status: query.status,
            contact_id: query.contact_id,
            after,
            limit: limit + 1,
        })
        .await?;
    let has_more = operations.len() > limit as usize;
    operations.truncate(limit as usize);
    let next_cursor = if has_more {
        operations.last().map(|row| encode_cursor(&row.operation))
    } else {
        None
    };
    Ok(Json(OperationsResponse {
        operations: operations.into_iter().map(Into::into).collect(),
        next_cursor,
    }))
}

/// Reads one operation with its lines, settlements, money movements and journal entry, and for the
/// active opening what is left of its goods. Any signed-in user can read it.
#[utoipa::path(
    get,
    path = "/operations/{id}",
    tag = "operations",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the operation")),
    responses(
        (status = 200, description = "The operation", body = OperationResponse),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 404, description = "There is no such operation (`not_found`)", body = ErrorBody),
        (status = 409, description = "The business has not been set up yet (`not_initialized`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn get_operation(
    State(state): State<AppState>,
    _user: AuthUser,
    ApiPath(id): ApiPath<Uuid>,
) -> Result<Json<OperationResponse>, ApiError> {
    let detail = state.store.operation_detail(id).await?;
    let mut operation = OperationDetailDto::from(detail);
    if operation.header.kind == OperationKind::Opening
        && operation.header.status == OperationStatus::Active
    {
        let left = state.store.opening_stock_left(id).await?;
        operation.stock_left = left.into_iter().map(Into::into).collect();
    }
    Ok(Json(OperationResponse { operation }))
}

/// Cancels an operation. Owners and bookkeepers only.
///
/// Records are never edited or deleted (§7.7): the cancellation is its own operation of kind
/// `cancellation`, with `cancels_id` set to the cancelled one, whose entry reverses the original
/// entry line by line. It posts on the original's date while that date is open; when it is in a
/// closed period it posts on `date`, which must be open. The original's status becomes
/// `cancelled`, and its effects are undone: layers it created become inactive and serial units
/// it brought in become `cancelled` (a customer return's go back to `sold`), which needs them
/// untouched and in stock; goods it took out go back on their layers or back in stock, except
/// that a unit returned to the supplier or written off stays out (`409 serial_taken`) when its
/// serial number belongs to another unit in stock or sold by then; cost a
/// purchase discount took off a layer or serial units is added back, which needs them untouched
/// and in stock; its own open items stop counting; what it settled of other open items is owed
/// again, base value and pending VAT included; and its money movements are reversed by negated
/// copies under the cancellation. An asset purchase makes its asset `cancelled`; an asset
/// disposal makes its asset `active` again, keeping the depreciation posted before it. A
/// production order cancels like the rest: its inputs go back on their layers and the layer of the
/// goods it made must be untouched, so once any of them was sold, written off or used by another
/// order it is `409 layer_consumed`. Goods brought back by a cancellation are in stock again only
/// from its date, so an operation whose goods came back that way, or a discount on them, cannot be
/// cancelled on an earlier one (`409 insufficient_stock_at_date`, `409 serial_unavailable_at_date`). A cost correction
/// gives the goods their earlier cost back, while they are exactly as it left them; otherwise it
/// is `409 layer_consumed`.
/// Operations that depend on it (returns, discounts, cost corrections, payments and collections of its open items,
/// and an asset's depreciation and disposal) must be cancelled first; depreciation cannot be
/// cancelled, so an asset purchase can only be cancelled before any depreciation was posted.
/// `warnings` holds a `negative_balance` warning for each money account the reversed movements
/// leave below zero.
#[utoipa::path(
    post,
    path = "/operations/{id}/cancel",
    tag = "operations",
    security(("bearer" = [])),
    params(("id" = Uuid, Path, description = "The id of the operation to cancel"), IdempotencyHeader),
    request_body = CancelRequest,
    responses(
        (status = 201, description = "The cancellation was recorded", body = PostedOperationResponse, headers(("Idempotency-Replayed" = bool, description = "`true` when this `Idempotency-Key` had already recorded the operation, which is the one in the body; absent otherwise"))),
        (status = 401, description = "The token is missing or not valid (`unauthenticated`)", body = ErrorBody),
        (status = 403, description = "The caller is a viewer (`forbidden`)", body = ErrorBody),
        (status = 404, description = "There is no such operation (`not_found`)", body = ErrorBody),
        (status = 409, description = "The operation is already cancelled (`already_cancelled`); it is a cancellation or a depreciation (`not_cancellable`); other active operations depend on it, including an asset's depreciation and disposal (`has_dependents`); stock it brought in was already used, its serial units left stock or changed cost, or the goods of a cost correction are not as it left them (`layer_consumed`); it would take goods out of stock, or undo their cost, before the date on which they last came back or changed cost (`insufficient_stock_at_date`, `serial_unavailable_at_date`); cancelling a supplier return or a write-off would bring back a unit whose serial number belongs to another unit in stock or sold since (`serial_taken`); the reversal's date is in a closed period, or cancelling an asset disposal would leave its asset owing depreciation for a closed month (`period_closed`); or the business has not been set up yet (`not_initialized`). The `Idempotency-Key` may also have recorded another request (`idempotency_key_reused`)", body = ErrorBody),
        (status = 422, description = "The id is not a UUID, the memo is too long, the date is before the opening balance, or the body is not the expected JSON (`validation_error`)", body = ErrorBody),
        (status = 500, description = "The storage backend failed", body = ErrorBody),
    )
)]
pub async fn cancel_operation(
    State(state): State<AppState>,
    Writer(user): Writer,
    ApiPath(id): ApiPath<Uuid>,
    Recording { key, request }: Recording<CancelRequest>,
) -> Result<RecordedResponse, ApiError> {
    let actor = Actor {
        user_id: user.user.id,
        key,
    };
    let result = cancel(&state.store, actor, id, request).await;
    recorded(&state.store, result).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_show_six_decimals() {
        let rate = |text| rate_text(ExchangeRate::parse(text).unwrap());
        assert_eq!(rate("17.5"), "17.500000");
        assert_eq!(rate("0.000001"), "0.000001");
        assert_eq!(rate("20"), "20.000000");
    }

    #[test]
    fn a_cursor_names_a_date_and_an_id() {
        let id = Uuid::from_u128(0x0192_f5a0_0000_7000_8000_0000_0000_0001);
        let date = NaiveDate::from_ymd_opt(2027, 1, 11).unwrap();
        let text = "2027-01-11_0192f5a0-0000-7000-8000-000000000001";
        assert_eq!(decode_cursor(text).unwrap(), (date, id));
        assert_eq!(format!("{date}_{id}"), text);
    }

    #[test]
    fn only_the_cursor_text_the_api_writes_is_accepted() {
        let id = "0192f5a0-0000-7000-8000-000000000001";
        for text in [
            String::new(),
            "_".to_owned(),
            format!("2027-01-11{id}"),
            format!("2027-1-11_{id}"),
            format!("2027-01-11_{}", id.to_uppercase()),
            format!("2027-01-11_{}", id.replace('-', "")),
            format!("+12027-01-11_{id}"),
            format!("2027-02-30_{id}"),
            format!("2027-01-11_{id}_"),
        ] {
            assert!(decode_cursor(&text).is_err(), "{text}");
        }
    }
}
