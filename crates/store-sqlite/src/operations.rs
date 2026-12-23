//! Operations, their lines, open items, settlements and money movements.
//!
//! The functions here are shared by the [`StoreTx`](gridflow_store::StoreTx) methods in `tx.rs`
//! and the plain reads of [`Store`](gridflow_store::Store). Reads take any executor; writes take
//! the connection of the transaction they belong to.

use std::collections::BTreeMap;

use chrono::NaiveDate;
use gridflow_core::{Currency, ExchangeRate, Quantity, TaxTreatment};
use gridflow_store::{
    AdjustmentKind, ListedOperation, MoneyMovement, OpenItem, OpenItemKind, Operation,
    OperationFilter, OperationKind, OperationLine, OperationStatus, Produced, ProductionRole,
    SettlementRow, StoreError,
};
use sqlx::error::ErrorKind;
use sqlx::{Executor, Sqlite, SqliteConnection};
use uuid::Uuid;
use uuid::fmt::Hyphenated;

use crate::is_violation;
use crate::{backend, corrupt, decode_date, decode_timestamp, encode_date, encode_timestamp};

fn decode_currency(code: &str) -> Result<Currency, StoreError> {
    Currency::parse(code).map_err(|error| corrupt("currency", code, error))
}

fn optional_hyphenated(id: Option<Uuid>) -> Option<Hyphenated> {
    id.map(|id| id.hyphenated())
}

struct OperationRow {
    id: Hyphenated,
    kind: String,
    op_date: String,
    contact_id: Option<Hyphenated>,
    currency: String,
    rate_micro: Option<i64>,
    memo: String,
    status: String,
    related_id: Option<Hyphenated>,
    cancels_id: Option<Hyphenated>,
    journal_entry_id: Hyphenated,
    created_by: Hyphenated,
    created_at: String,
}

impl OperationRow {
    fn into_operation(self) -> Result<Operation, StoreError> {
        Ok(Operation {
            id: self.id.into_uuid(),
            kind: OperationKind::from_key(&self.kind)
                .ok_or_else(|| corrupt("operation kind", &self.kind, "unknown kind"))?,
            date: decode_date(&self.op_date)?,
            contact_id: self.contact_id.map(Hyphenated::into_uuid),
            currency: decode_currency(&self.currency)?,
            rate: self
                .rate_micro
                .map(|micro| {
                    ExchangeRate::from_micro(micro)
                        .map_err(|error| corrupt("exchange rate", &micro.to_string(), error))
                })
                .transpose()?,
            memo: self.memo,
            status: OperationStatus::from_key(&self.status)
                .ok_or_else(|| corrupt("operation status", &self.status, "unknown status"))?,
            related_id: self.related_id.map(Hyphenated::into_uuid),
            cancels_id: self.cancels_id.map(Hyphenated::into_uuid),
            journal_entry_id: self.journal_entry_id.into_uuid(),
            created_by: self.created_by.into_uuid(),
            created_at: decode_timestamp(&self.created_at)?,
        })
    }
}

/// An operation of the list, with the output line of a production order.
struct ListedRow {
    id: Hyphenated,
    kind: String,
    op_date: String,
    contact_id: Option<Hyphenated>,
    currency: String,
    rate_micro: Option<i64>,
    memo: String,
    status: String,
    related_id: Option<Hyphenated>,
    cancels_id: Option<Hyphenated>,
    journal_entry_id: Hyphenated,
    created_by: Hyphenated,
    created_at: String,
    made_id: Option<Hyphenated>,
    made_name: Option<String>,
    made_quantity: Option<i64>,
    made_unit: Option<String>,
    made_cost: Option<i64>,
}

impl ListedRow {
    fn into_listed(self) -> Result<ListedOperation, StoreError> {
        let produced = match (
            self.made_id,
            self.made_name,
            self.made_quantity,
            self.made_unit,
            self.made_cost,
        ) {
            (Some(product_id), Some(name), Some(quantity), Some(unit), Some(cost_base)) => {
                Some(Produced {
                    product_id: product_id.into_uuid(),
                    name,
                    quantity: Quantity::from_milli(quantity),
                    unit,
                    cost_base,
                })
            }
            _ => None,
        };
        let operation = OperationRow {
            id: self.id,
            kind: self.kind,
            op_date: self.op_date,
            contact_id: self.contact_id,
            currency: self.currency,
            rate_micro: self.rate_micro,
            memo: self.memo,
            status: self.status,
            related_id: self.related_id,
            cancels_id: self.cancels_id,
            journal_entry_id: self.journal_entry_id,
            created_by: self.created_by,
            created_at: self.created_at,
        }
        .into_operation()?;
        Ok(ListedOperation {
            operation,
            produced,
        })
    }
}

pub(crate) struct LineRow {
    pub(crate) operation_id: Hyphenated,
    pub(crate) line_no: i64,
    pub(crate) product_id: Option<Hyphenated>,
    pub(crate) category_id: Option<Hyphenated>,
    pub(crate) fixed_asset_id: Option<Hyphenated>,
    pub(crate) description: String,
    pub(crate) quantity: Option<i64>,
    pub(crate) unit_price: Option<i64>,
    pub(crate) subtotal: i64,
    pub(crate) tax_kind: String,
    pub(crate) tax_bp: Option<i64>,
    pub(crate) tax: i64,
    pub(crate) total: i64,
    pub(crate) subtotal_base: i64,
    pub(crate) tax_base: i64,
    pub(crate) cost_base: i64,
    pub(crate) source_operation_id: Option<Hyphenated>,
    pub(crate) source_line_no: Option<i64>,
    pub(crate) adjustment_kind: Option<String>,
    pub(crate) production_role: Option<String>,
}

pub(crate) fn decode_line_no(value: i64) -> Result<i32, StoreError> {
    i32::try_from(value).map_err(|error| corrupt("line number", &value.to_string(), error))
}

impl LineRow {
    pub(crate) fn into_line(self) -> Result<OperationLine, StoreError> {
        let treatment = match (self.tax_kind.as_str(), self.tax_bp) {
            ("rate", Some(basis_points)) => TaxTreatment::Rate {
                basis_points: u32::try_from(basis_points)
                    .map_err(|error| corrupt("tax rate", &basis_points.to_string(), error))?,
            },
            ("exempt", None) => TaxTreatment::Exempt,
            (kind, _) => return Err(corrupt("tax treatment", kind, "kind and rate disagree")),
        };
        let source = match (self.source_operation_id, self.source_line_no) {
            (Some(operation_id), Some(line_no)) => {
                Some((operation_id.into_uuid(), decode_line_no(line_no)?))
            }
            (None, None) => None,
            _ => {
                return Err(corrupt(
                    "line source",
                    &self.operation_id.to_string(),
                    "half a reference",
                ));
            }
        };
        let adjustment_kind = self
            .adjustment_kind
            .map(|key| {
                AdjustmentKind::from_key(&key)
                    .ok_or_else(|| corrupt("adjustment kind", &key, "unknown kind"))
            })
            .transpose()?;
        let production_role = self
            .production_role
            .map(|key| {
                ProductionRole::from_key(&key)
                    .ok_or_else(|| corrupt("production role", &key, "unknown role"))
            })
            .transpose()?;
        Ok(OperationLine {
            operation_id: self.operation_id.into_uuid(),
            line_no: decode_line_no(self.line_no)?,
            product_id: self.product_id.map(Hyphenated::into_uuid),
            category_id: self.category_id.map(Hyphenated::into_uuid),
            fixed_asset_id: self.fixed_asset_id.map(Hyphenated::into_uuid),
            description: self.description,
            quantity: self.quantity.map(Quantity::from_milli),
            unit_price: self.unit_price,
            subtotal: self.subtotal,
            treatment,
            tax: self.tax,
            total: self.total,
            subtotal_base: self.subtotal_base,
            tax_base: self.tax_base,
            cost_base: self.cost_base,
            source,
            adjustment_kind,
            production_role,
        })
    }
}

pub(crate) struct OpenItemRow {
    pub(crate) id: Hyphenated,
    pub(crate) operation_id: Hyphenated,
    pub(crate) kind: String,
    pub(crate) contact_id: Option<Hyphenated>,
    pub(crate) currency: String,
    pub(crate) due_date: Option<String>,
    pub(crate) original: i64,
    pub(crate) outstanding: i64,
    pub(crate) outstanding_base: i64,
    pub(crate) vat_pending_base: i64,
    pub(crate) active: bool,
}

impl OpenItemRow {
    pub(crate) fn into_open_item(self) -> Result<OpenItem, StoreError> {
        Ok(OpenItem {
            id: self.id.into_uuid(),
            operation_id: self.operation_id.into_uuid(),
            kind: OpenItemKind::from_key(&self.kind)
                .ok_or_else(|| corrupt("open item kind", &self.kind, "unknown kind"))?,
            contact_id: self.contact_id.map(Hyphenated::into_uuid),
            currency: decode_currency(&self.currency)?,
            due_date: self.due_date.as_deref().map(decode_date).transpose()?,
            original: self.original,
            outstanding: self.outstanding,
            outstanding_base: self.outstanding_base,
            vat_pending_base: self.vat_pending_base,
            active: self.active,
        })
    }
}

/// An open item or settlement write can break the rules that amounts stay in range.
fn amount_write_error(message: &'static str) -> impl Fn(sqlx::Error) -> StoreError {
    move |error| {
        if is_violation(&error, ErrorKind::CheckViolation) {
            StoreError::Invalid(message.to_owned())
        } else {
            backend(error)
        }
    }
}

const OPEN_ITEM_RANGE: &str =
    "an open item needs a positive original amount and an outstanding amount from 0 to it";

pub(crate) async fn fetch_operation<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    id: Uuid,
) -> Result<Operation, StoreError> {
    sqlx::query_as!(
        OperationRow,
        r#"SELECT id AS "id!: Hyphenated", kind AS "kind!", op_date AS "op_date!",
                  contact_id AS "contact_id?: Hyphenated", currency AS "currency!",
                  rate_micro AS "rate_micro?: i64", memo AS "memo!", status AS "status!",
                  related_id AS "related_id?: Hyphenated", cancels_id AS "cancels_id?: Hyphenated",
                  journal_entry_id AS "journal_entry_id!: Hyphenated",
                  created_by AS "created_by!: Hyphenated", created_at AS "created_at!"
           FROM operations WHERE id = ?"#,
        id.hyphenated()
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_operation()
}

pub(crate) async fn fetch_lines<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    operation_id: Uuid,
) -> Result<Vec<OperationLine>, StoreError> {
    sqlx::query_as!(
        LineRow,
        r#"SELECT operation_id AS "operation_id!: Hyphenated", line_no AS "line_no!",
                  product_id AS "product_id?: Hyphenated", category_id AS "category_id?: Hyphenated",
                  fixed_asset_id AS "fixed_asset_id?: Hyphenated", description AS "description!",
                  quantity AS "quantity?: i64", unit_price AS "unit_price?: i64",
                  subtotal AS "subtotal!: i64", tax_kind AS "tax_kind!", tax_bp AS "tax_bp?: i64",
                  tax AS "tax!: i64", total AS "total!: i64",
                  subtotal_base AS "subtotal_base!: i64", tax_base AS "tax_base!: i64",
                  cost_base AS "cost_base!: i64",
                  source_operation_id AS "source_operation_id?: Hyphenated",
                  source_line_no AS "source_line_no?: i64",
                  adjustment_kind AS "adjustment_kind?",
                  production_role AS "production_role?"
           FROM operation_lines WHERE operation_id = ? ORDER BY line_no"#,
        operation_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(LineRow::into_line)
    .collect()
}

pub(crate) async fn fetch_operation_dates(
    conn: &mut SqliteConnection,
    ids: &[Uuid],
) -> Result<BTreeMap<Uuid, NaiveDate>, StoreError> {
    let mut dates = BTreeMap::new();
    for &id in ids {
        if dates.contains_key(&id) {
            continue;
        }
        let row = sqlx::query!(
            r#"SELECT op_date AS "op_date!" FROM operations WHERE id = ?"#,
            id.hyphenated()
        )
        .fetch_optional(&mut *conn)
        .await
        .map_err(backend)?;
        if let Some(row) = row {
            dates.insert(id, decode_date(&row.op_date)?);
        }
    }
    Ok(dates)
}

pub(crate) async fn fetch_latest_rate<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    currency: Currency,
    on_or_before: NaiveDate,
) -> Result<Option<ExchangeRate>, StoreError> {
    // The keys are fixed snake_case words, so the JSON array needs no escaping.
    let copying = format!(
        "[{}]",
        OperationKind::COPIES_SOURCE_RATE
            .iter()
            .map(|kind| format!("\"{}\"", kind.key()))
            .collect::<Vec<_>>()
            .join(",")
    );
    sqlx::query!(
        r#"SELECT rate_micro AS "rate_micro!" FROM operations
           WHERE currency = ? AND rate_micro IS NOT NULL AND status = ?
                 AND kind NOT IN (SELECT value FROM json_each(?)) AND op_date <= ?
           ORDER BY op_date DESC, id DESC LIMIT 1"#,
        currency.code(),
        OperationStatus::Active.key(),
        copying,
        encode_date(on_or_before)?
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .map(|row| {
        ExchangeRate::from_micro(row.rate_micro)
            .map_err(|error| corrupt("exchange rate", &row.rate_micro.to_string(), error))
    })
    .transpose()
}

pub(crate) async fn fetch_lines_sourced_from<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    operation_id: Uuid,
    kind: OperationKind,
) -> Result<Vec<OperationLine>, StoreError> {
    sqlx::query_as!(
        LineRow,
        r#"SELECT l.operation_id AS "operation_id!: Hyphenated", l.line_no AS "line_no!",
                  l.product_id AS "product_id?: Hyphenated",
                  l.category_id AS "category_id?: Hyphenated",
                  l.fixed_asset_id AS "fixed_asset_id?: Hyphenated",
                  l.description AS "description!",
                  l.quantity AS "quantity?: i64", l.unit_price AS "unit_price?: i64",
                  l.subtotal AS "subtotal!: i64", l.tax_kind AS "tax_kind!",
                  l.tax_bp AS "tax_bp?: i64", l.tax AS "tax!: i64", l.total AS "total!: i64",
                  l.subtotal_base AS "subtotal_base!: i64", l.tax_base AS "tax_base!: i64",
                  l.cost_base AS "cost_base!: i64",
                  l.source_operation_id AS "source_operation_id?: Hyphenated",
                  l.source_line_no AS "source_line_no?: i64",
                  l.adjustment_kind AS "adjustment_kind?",
                  l.production_role AS "production_role?"
           FROM operation_lines l JOIN operations o ON o.id = l.operation_id
           WHERE l.source_operation_id = ? AND o.kind = ? AND o.status = 'active'
           ORDER BY l.operation_id, l.line_no"#,
        operation_id.hyphenated(),
        kind.key()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(LineRow::into_line)
    .collect()
}

pub(crate) async fn fetch_open_item<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    id: Uuid,
) -> Result<OpenItem, StoreError> {
    sqlx::query_as!(
        OpenItemRow,
        r#"SELECT id AS "id!: Hyphenated", operation_id AS "operation_id!: Hyphenated",
                  kind AS "kind!", contact_id AS "contact_id?: Hyphenated",
                  currency AS "currency!", due_date AS "due_date?",
                  original AS "original!: i64", outstanding AS "outstanding!: i64",
                  outstanding_base AS "outstanding_base!: i64",
                  vat_pending_base AS "vat_pending_base!: i64", active AS "active!: bool"
           FROM open_items WHERE id = ?"#,
        id.hyphenated()
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_open_item()
}

pub(crate) async fn fetch_open_items_for_operation<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    operation_id: Uuid,
) -> Result<Vec<OpenItem>, StoreError> {
    sqlx::query_as!(
        OpenItemRow,
        r#"SELECT id AS "id!: Hyphenated", operation_id AS "operation_id!: Hyphenated",
                  kind AS "kind!", contact_id AS "contact_id?: Hyphenated",
                  currency AS "currency!", due_date AS "due_date?",
                  original AS "original!: i64", outstanding AS "outstanding!: i64",
                  outstanding_base AS "outstanding_base!: i64",
                  vat_pending_base AS "vat_pending_base!: i64", active AS "active!: bool"
           FROM open_items WHERE operation_id = ? ORDER BY id"#,
        operation_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(OpenItemRow::into_open_item)
    .collect()
}

pub(crate) async fn fetch_settlements_for_operation<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    operation_id: Uuid,
) -> Result<Vec<SettlementRow>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id!: Hyphenated", operation_id AS "operation_id!: Hyphenated",
                  open_item_id AS "open_item_id!: Hyphenated", amount AS "amount!: i64",
                  carrying_base AS "carrying_base!: i64", paid_base AS "paid_base!: i64",
                  vat_base AS "vat_base!: i64"
           FROM settlements WHERE operation_id = ? ORDER BY id"#,
        operation_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    Ok(rows
        .into_iter()
        .map(|row| SettlementRow {
            id: row.id.into_uuid(),
            operation_id: row.operation_id.into_uuid(),
            open_item_id: row.open_item_id.into_uuid(),
            amount: row.amount,
            carrying_base: row.carrying_base,
            paid_base: row.paid_base,
            vat_base: row.vat_base,
        })
        .collect())
}

pub(crate) async fn fetch_settlements_for_open_item<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    open_item_id: Uuid,
) -> Result<Vec<SettlementRow>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id!: Hyphenated", operation_id AS "operation_id!: Hyphenated",
                  open_item_id AS "open_item_id!: Hyphenated", amount AS "amount!: i64",
                  carrying_base AS "carrying_base!: i64", paid_base AS "paid_base!: i64",
                  vat_base AS "vat_base!: i64"
           FROM settlements WHERE open_item_id = ? ORDER BY id"#,
        open_item_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    Ok(rows
        .into_iter()
        .map(|row| SettlementRow {
            id: row.id.into_uuid(),
            operation_id: row.operation_id.into_uuid(),
            open_item_id: row.open_item_id.into_uuid(),
            amount: row.amount,
            carrying_base: row.carrying_base,
            paid_base: row.paid_base,
            vat_base: row.vat_base,
        })
        .collect())
}

pub(crate) async fn fetch_money_movements<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    operation_id: Uuid,
) -> Result<Vec<MoneyMovement>, StoreError> {
    let rows = sqlx::query!(
        r#"SELECT id AS "id!: Hyphenated", operation_id AS "operation_id!: Hyphenated",
                  account_id AS "account_id!: Hyphenated", amount AS "amount!: i64",
                  amount_base AS "amount_base!: i64"
           FROM money_movements WHERE operation_id = ? ORDER BY id"#,
        operation_id.hyphenated()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    Ok(rows
        .into_iter()
        .map(|row| MoneyMovement {
            id: row.id.into_uuid(),
            operation_id: row.operation_id.into_uuid(),
            account_id: row.account_id.into_uuid(),
            amount: row.amount,
            amount_base: row.amount_base,
        })
        .collect())
}

pub(crate) async fn list_operations<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    filter: &OperationFilter,
) -> Result<Vec<ListedOperation>, StoreError> {
    let kind = filter.kind.map(|kind| kind.key());
    let from = filter.from.map(encode_date).transpose()?;
    let to = filter.to.map(encode_date).transpose()?;
    let status = filter.status.map(|status| status.key());
    let contact_id = optional_hyphenated(filter.contact_id);
    let after_date = filter
        .after
        .map(|(date, _)| encode_date(date))
        .transpose()?;
    let after_id = filter.after.map(|(_, id)| id.hyphenated());
    let limit = i64::from(filter.limit);
    // The ids are lowercase hyphenated text, which sorts like the UUID bytes PostgreSQL sorts by,
    // so both engines walk the same order and the same cursor.
    // The page is cut first and at most one line joins each of its rows, so what an order made
    // neither changes the page nor is read for orders outside it.
    sqlx::query_as!(
        ListedRow,
        r#"SELECT o.id AS "id!: Hyphenated", o.kind AS "kind!", o.op_date AS "op_date!",
                  o.contact_id AS "contact_id?: Hyphenated", o.currency AS "currency!",
                  o.rate_micro AS "rate_micro?: i64", o.memo AS "memo!", o.status AS "status!",
                  o.related_id AS "related_id?: Hyphenated",
                  o.cancels_id AS "cancels_id?: Hyphenated",
                  o.journal_entry_id AS "journal_entry_id!: Hyphenated",
                  o.created_by AS "created_by!: Hyphenated", o.created_at AS "created_at!",
                  p.id AS "made_id?: Hyphenated", l.description AS "made_name?",
                  l.quantity AS "made_quantity?: i64", p.unit AS "made_unit?",
                  l.cost_base AS "made_cost?: i64"
           FROM (
               SELECT * FROM operations
               WHERE (?1 IS NULL OR kind = ?1) AND (?2 IS NULL OR op_date >= ?2)
                 AND (?3 IS NULL OR op_date <= ?3) AND (?4 IS NULL OR status = ?4)
                 AND (?5 IS NULL OR contact_id = ?5)
                 AND (?6 IS NULL OR (op_date, id) < (?6, ?7))
               ORDER BY op_date DESC, id DESC LIMIT ?8
           ) o
           LEFT JOIN operation_lines l
             ON o.kind = 'production' AND l.operation_id = o.id AND l.line_no = (
                SELECT MIN(line_no) FROM operation_lines
                WHERE operation_id = o.id AND production_role = 'output')
           LEFT JOIN products p ON p.id = l.product_id
           ORDER BY o.op_date DESC, o.id DESC"#,
        kind,
        from,
        to,
        status,
        contact_id,
        after_date,
        after_id,
        limit
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(ListedRow::into_listed)
    .collect()
}

pub(crate) async fn list_open_items<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    kind: OpenItemKind,
    only_open: bool,
) -> Result<Vec<(OpenItem, NaiveDate)>, StoreError> {
    let kind = kind.key();
    sqlx::query!(
        r#"SELECT i.id AS "id!: Hyphenated", i.operation_id AS "operation_id!: Hyphenated",
                  i.kind AS "kind!", i.contact_id AS "contact_id?: Hyphenated",
                  i.currency AS "currency!", i.due_date AS "due_date?",
                  i.original AS "original!: i64", i.outstanding AS "outstanding!: i64",
                  i.outstanding_base AS "outstanding_base!: i64",
                  i.vat_pending_base AS "vat_pending_base!: i64", i.active AS "active!: bool",
                  o.op_date AS "document_date!"
           FROM open_items i JOIN operations o ON o.id = i.operation_id
           WHERE i.kind = ?1 AND (NOT ?2 OR (i.active = 1 AND i.outstanding > 0))
           ORDER BY i.due_date IS NULL, i.due_date, i.id"#,
        kind,
        only_open
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| {
        let item = OpenItemRow {
            id: row.id,
            operation_id: row.operation_id,
            kind: row.kind,
            contact_id: row.contact_id,
            currency: row.currency,
            due_date: row.due_date,
            original: row.original,
            outstanding: row.outstanding,
            outstanding_base: row.outstanding_base,
            vat_pending_base: row.vat_pending_base,
            active: row.active,
        };
        Ok((item.into_open_item()?, decode_date(&row.document_date)?))
    })
    .collect()
}

/// Every money account's balance, oldest account first: the sums of its movements, or with
/// `up_to`, of the movements of operations dated on or before it.
pub(crate) async fn money_account_balances<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    up_to: Option<NaiveDate>,
) -> Result<Vec<(Uuid, i64, i64)>, StoreError> {
    let up_to = up_to.map(encode_date).transpose()?;
    // A sum that does not fit in i64 makes SQLite fail the query instead of wrapping.
    let rows = sqlx::query!(
        r#"SELECT a.id AS "id!: Hyphenated", COALESCE(SUM(m.amount), 0) AS "amount!: i64",
                  COALESCE(SUM(m.amount_base), 0) AS "amount_base!: i64"
           FROM money_accounts a
           LEFT JOIN (SELECT mm.account_id, mm.amount, mm.amount_base
                      FROM money_movements mm JOIN operations o ON o.id = mm.operation_id
                      WHERE ?1 IS NULL OR o.op_date <= ?1) m ON m.account_id = a.id
           GROUP BY a.id ORDER BY a.created_at, a.id"#,
        up_to
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    Ok(rows
        .into_iter()
        .map(|row| (row.id.into_uuid(), row.amount, row.amount_base))
        .collect())
}

pub(crate) async fn money_account_balance<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    id: Uuid,
) -> Result<(i64, i64), StoreError> {
    // A sum that does not fit in i64 makes SQLite fail the query instead of wrapping.
    let row = sqlx::query!(
        r#"SELECT COALESCE(SUM(amount), 0) AS "amount!: i64",
                  COALESCE(SUM(amount_base), 0) AS "amount_base!: i64"
           FROM money_movements WHERE account_id = ?"#,
        id.hyphenated()
    )
    .fetch_one(executor)
    .await
    .map_err(backend)?;
    Ok((row.amount, row.amount_base))
}

pub(crate) async fn insert_operation(
    conn: &mut SqliteConnection,
    operation: &Operation,
) -> Result<(), StoreError> {
    let op_date = encode_date(operation.date)?;
    let created_at = encode_timestamp(operation.created_at)?;
    sqlx::query!(
        "INSERT INTO operations
             (id, kind, op_date, contact_id, currency, rate_micro, memo, status, related_id,
              cancels_id, journal_entry_id, created_by, created_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        operation.id.hyphenated(),
        operation.kind.key(),
        op_date,
        optional_hyphenated(operation.contact_id),
        operation.currency.code(),
        operation.rate.map(|rate| rate.micro),
        operation.memo,
        operation.status.key(),
        optional_hyphenated(operation.related_id),
        optional_hyphenated(operation.cancels_id),
        operation.journal_entry_id.hyphenated(),
        operation.created_by.hyphenated(),
        created_at
    )
    .execute(&mut *conn)
    .await
    .map_err(backend)?;
    Ok(())
}

pub(crate) async fn insert_lines(
    conn: &mut SqliteConnection,
    lines: &[OperationLine],
) -> Result<(), StoreError> {
    for line in lines {
        let (tax_kind, tax_bp) = match line.treatment {
            TaxTreatment::Rate { basis_points } => ("rate", Some(i64::from(basis_points))),
            TaxTreatment::Exempt => ("exempt", None),
        };
        sqlx::query!(
            "INSERT INTO operation_lines
                 (operation_id, line_no, product_id, category_id, fixed_asset_id, description,
                  quantity, unit_price, subtotal, tax_kind, tax_bp, tax, total, subtotal_base,
                  tax_base, cost_base, source_operation_id, source_line_no, adjustment_kind,
                  production_role)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            line.operation_id.hyphenated(),
            line.line_no,
            optional_hyphenated(line.product_id),
            optional_hyphenated(line.category_id),
            optional_hyphenated(line.fixed_asset_id),
            line.description,
            line.quantity.map(Quantity::milli),
            line.unit_price,
            line.subtotal,
            tax_kind,
            tax_bp,
            line.tax,
            line.total,
            line.subtotal_base,
            line.tax_base,
            line.cost_base,
            optional_hyphenated(line.source.map(|(operation_id, _)| operation_id)),
            line.source.map(|(_, line_no)| line_no),
            line.adjustment_kind.map(|kind| kind.key()),
            line.production_role.map(|role| role.key())
        )
        .execute(&mut *conn)
        .await
        .map_err(backend)?;
    }
    Ok(())
}

pub(crate) async fn set_operation_status(
    conn: &mut SqliteConnection,
    id: Uuid,
    status: OperationStatus,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE operations SET status = ? WHERE id = ?",
        status.key(),
        id.hyphenated()
    )
    .execute(&mut *conn)
    .await
    .map_err(backend)?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn active_operations_exist(
    conn: &mut SqliteConnection,
    excluding: &[OperationKind],
) -> Result<bool, StoreError> {
    // The keys are fixed snake_case words, so the JSON array needs no escaping.
    let excluded = format!(
        "[{}]",
        excluding
            .iter()
            .map(|kind| format!("\"{}\"", kind.key()))
            .collect::<Vec<_>>()
            .join(",")
    );
    sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM operations
               WHERE status = 'active' AND kind NOT IN (SELECT value FROM json_each(?))
           ) AS "exists!: bool""#,
        excluded
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(backend)
}

pub(crate) async fn active_opening(
    conn: &mut SqliteConnection,
) -> Result<Option<Operation>, StoreError> {
    sqlx::query_as!(
        OperationRow,
        r#"SELECT id AS "id!: Hyphenated", kind AS "kind!", op_date AS "op_date!",
                  contact_id AS "contact_id?: Hyphenated", currency AS "currency!",
                  rate_micro AS "rate_micro?: i64", memo AS "memo!", status AS "status!",
                  related_id AS "related_id?: Hyphenated",
                  cancels_id AS "cancels_id?: Hyphenated",
                  journal_entry_id AS "journal_entry_id!: Hyphenated",
                  created_by AS "created_by!: Hyphenated", created_at AS "created_at!"
           FROM operations WHERE kind = 'opening' AND status = 'active'
           ORDER BY op_date, id LIMIT 1"#
    )
    .fetch_optional(&mut *conn)
    .await
    .map_err(backend)?
    .map(OperationRow::into_operation)
    .transpose()
}

pub(crate) async fn insert_open_item(
    conn: &mut SqliteConnection,
    item: &OpenItem,
) -> Result<(), StoreError> {
    let due_date = item.due_date.map(encode_date).transpose()?;
    sqlx::query!(
        "INSERT INTO open_items
             (id, operation_id, kind, contact_id, currency, due_date, original, outstanding,
              outstanding_base, vat_pending_base, active, original_base,
              original_vat_pending_base)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        item.id.hyphenated(),
        item.operation_id.hyphenated(),
        item.kind.key(),
        optional_hyphenated(item.contact_id),
        item.currency.code(),
        due_date,
        item.original,
        item.outstanding,
        item.outstanding_base,
        item.vat_pending_base,
        item.active,
        item.outstanding_base,
        item.vat_pending_base
    )
    .execute(&mut *conn)
    .await
    .map_err(amount_write_error(OPEN_ITEM_RANGE))?;
    Ok(())
}

pub(crate) async fn lock_open_items(
    conn: &mut SqliteConnection,
    ids: &[Uuid],
) -> Result<Vec<OpenItem>, StoreError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let mut items = Vec::with_capacity(ids.len());
    for id in ids {
        items.push(fetch_open_item(&mut *conn, id).await?);
    }
    Ok(items)
}

pub(crate) async fn update_open_item(
    conn: &mut SqliteConnection,
    id: Uuid,
    outstanding: i64,
    outstanding_base: i64,
    vat_pending_base: i64,
    active: bool,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE open_items
         SET outstanding = ?, outstanding_base = ?, vat_pending_base = ?, active = ?
         WHERE id = ?",
        outstanding,
        outstanding_base,
        vat_pending_base,
        active,
        id.hyphenated()
    )
    .execute(&mut *conn)
    .await
    .map_err(amount_write_error(OPEN_ITEM_RANGE))?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn insert_settlements(
    conn: &mut SqliteConnection,
    rows: &[SettlementRow],
) -> Result<(), StoreError> {
    for row in rows {
        sqlx::query!(
            "INSERT INTO settlements
                 (id, operation_id, open_item_id, amount, carrying_base, paid_base, vat_base)
             VALUES (?, ?, ?, ?, ?, ?, ?)",
            row.id.hyphenated(),
            row.operation_id.hyphenated(),
            row.open_item_id.hyphenated(),
            row.amount,
            row.carrying_base,
            row.paid_base,
            row.vat_base
        )
        .execute(&mut *conn)
        .await
        .map_err(amount_write_error(
            "a settlement must pay a positive amount",
        ))?;
    }
    Ok(())
}

pub(crate) async fn insert_money_movements(
    conn: &mut SqliteConnection,
    rows: &[MoneyMovement],
) -> Result<(), StoreError> {
    for row in rows {
        sqlx::query!(
            "INSERT INTO money_movements (id, operation_id, account_id, amount, amount_base)
             VALUES (?, ?, ?, ?, ?)",
            row.id.hyphenated(),
            row.operation_id.hyphenated(),
            row.account_id.hyphenated(),
            row.amount,
            row.amount_base
        )
        .execute(&mut *conn)
        .await
        .map_err(backend)?;
    }
    Ok(())
}

pub(crate) async fn dependents(
    conn: &mut SqliteConnection,
    operation_id: Uuid,
) -> Result<Vec<Operation>, StoreError> {
    sqlx::query_as!(
        OperationRow,
        r#"SELECT o.id AS "id!: Hyphenated", o.kind AS "kind!", o.op_date AS "op_date!",
                  o.contact_id AS "contact_id?: Hyphenated", o.currency AS "currency!",
                  o.rate_micro AS "rate_micro?: i64", o.memo AS "memo!", o.status AS "status!",
                  o.related_id AS "related_id?: Hyphenated",
                  o.cancels_id AS "cancels_id?: Hyphenated",
                  o.journal_entry_id AS "journal_entry_id!: Hyphenated",
                  o.created_by AS "created_by!: Hyphenated", o.created_at AS "created_at!"
           FROM operations o
           WHERE o.status = 'active'
             AND (o.related_id = ?1
                  OR (o.id <> ?1 AND EXISTS (
                          SELECT 1 FROM settlements s
                          JOIN open_items i ON i.id = s.open_item_id
                          WHERE s.operation_id = o.id AND i.operation_id = ?1)))
           ORDER BY o.op_date, o.id"#,
        operation_id.hyphenated()
    )
    .fetch_all(&mut *conn)
    .await
    .map_err(backend)?
    .into_iter()
    .map(OperationRow::into_operation)
    .collect()
}
