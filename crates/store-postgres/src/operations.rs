//! Operations, their lines, open items, settlements and money movements.
//!
//! The functions here are shared by the [`StoreTx`](gridflow_store::StoreTx) methods in `tx.rs`
//! and the plain reads of [`Store`](gridflow_store::Store). Reads take any executor; writes take
//! the connection of the transaction they belong to.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, SubsecRound, Utc};
use gridflow_core::{Currency, ExchangeRate, Quantity, TaxTreatment};
use gridflow_store::{
    AdjustmentKind, ListedOperation, MoneyMovement, OpenItem, OpenItemKind, Operation,
    OperationFilter, OperationKind, OperationLine, OperationStatus, Produced, ProductionRole,
    SettlementRow, StoreError,
};
use sqlx::error::ErrorKind;
use sqlx::{Executor, PgConnection, Postgres};
use uuid::Uuid;

use crate::{backend, corrupt, is_violation};

fn decode_currency(code: &str) -> Result<Currency, StoreError> {
    Currency::parse(code).map_err(|error| corrupt("currency", code, error))
}

struct OperationRow {
    id: Uuid,
    kind: String,
    op_date: NaiveDate,
    contact_id: Option<Uuid>,
    currency: String,
    rate_micro: Option<i64>,
    memo: String,
    status: String,
    related_id: Option<Uuid>,
    cancels_id: Option<Uuid>,
    journal_entry_id: Uuid,
    created_by: Uuid,
    created_at: DateTime<Utc>,
}

impl OperationRow {
    fn into_operation(self) -> Result<Operation, StoreError> {
        Ok(Operation {
            id: self.id,
            kind: OperationKind::from_key(&self.kind)
                .ok_or_else(|| corrupt("operation kind", &self.kind, "unknown kind"))?,
            date: self.op_date,
            contact_id: self.contact_id,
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
            related_id: self.related_id,
            cancels_id: self.cancels_id,
            journal_entry_id: self.journal_entry_id,
            created_by: self.created_by,
            created_at: self.created_at,
        })
    }
}

/// An operation of the list, with the output line of a production order.
struct ListedRow {
    id: Uuid,
    kind: String,
    op_date: NaiveDate,
    contact_id: Option<Uuid>,
    currency: String,
    rate_micro: Option<i64>,
    memo: String,
    status: String,
    related_id: Option<Uuid>,
    cancels_id: Option<Uuid>,
    journal_entry_id: Uuid,
    created_by: Uuid,
    created_at: DateTime<Utc>,
    made_id: Option<Uuid>,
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
                    product_id,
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
    pub(crate) operation_id: Uuid,
    pub(crate) line_no: i32,
    pub(crate) product_id: Option<Uuid>,
    pub(crate) category_id: Option<Uuid>,
    pub(crate) fixed_asset_id: Option<Uuid>,
    pub(crate) description: String,
    pub(crate) quantity: Option<i64>,
    pub(crate) unit_price: Option<i64>,
    pub(crate) subtotal: i64,
    pub(crate) tax_kind: String,
    pub(crate) tax_bp: Option<i32>,
    pub(crate) tax: i64,
    pub(crate) total: i64,
    pub(crate) subtotal_base: i64,
    pub(crate) tax_base: i64,
    pub(crate) cost_base: i64,
    pub(crate) source_operation_id: Option<Uuid>,
    pub(crate) source_line_no: Option<i32>,
    pub(crate) adjustment_kind: Option<String>,
    pub(crate) production_role: Option<String>,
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
            (Some(operation_id), Some(line_no)) => Some((operation_id, line_no)),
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
            operation_id: self.operation_id,
            line_no: self.line_no,
            product_id: self.product_id,
            category_id: self.category_id,
            fixed_asset_id: self.fixed_asset_id,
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
    pub(crate) id: Uuid,
    pub(crate) operation_id: Uuid,
    pub(crate) kind: String,
    pub(crate) contact_id: Option<Uuid>,
    pub(crate) currency: String,
    pub(crate) due_date: Option<NaiveDate>,
    pub(crate) original: i64,
    pub(crate) outstanding: i64,
    pub(crate) outstanding_base: i64,
    pub(crate) vat_pending_base: i64,
    pub(crate) active: bool,
}

impl OpenItemRow {
    pub(crate) fn into_open_item(self) -> Result<OpenItem, StoreError> {
        Ok(OpenItem {
            id: self.id,
            operation_id: self.operation_id,
            kind: OpenItemKind::from_key(&self.kind)
                .ok_or_else(|| corrupt("open item kind", &self.kind, "unknown kind"))?,
            contact_id: self.contact_id,
            currency: decode_currency(&self.currency)?,
            due_date: self.due_date,
            original: self.original,
            outstanding: self.outstanding,
            outstanding_base: self.outstanding_base,
            vat_pending_base: self.vat_pending_base,
            active: self.active,
        })
    }
}

struct SettlementDbRow {
    id: Uuid,
    operation_id: Uuid,
    open_item_id: Uuid,
    amount: i64,
    carrying_base: i64,
    paid_base: i64,
    vat_base: i64,
}

impl SettlementDbRow {
    fn into_settlement(self) -> SettlementRow {
        SettlementRow {
            id: self.id,
            operation_id: self.operation_id,
            open_item_id: self.open_item_id,
            amount: self.amount,
            carrying_base: self.carrying_base,
            paid_base: self.paid_base,
            vat_base: self.vat_base,
        }
    }
}

struct MoneyMovementDbRow {
    id: Uuid,
    operation_id: Uuid,
    account_id: Uuid,
    amount: i64,
    amount_base: i64,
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
    executor: impl Executor<'e, Database = Postgres>,
    id: Uuid,
) -> Result<Operation, StoreError> {
    sqlx::query_as!(
        OperationRow,
        "SELECT id, kind, op_date, contact_id, currency, rate_micro, memo, status, related_id,
                cancels_id, journal_entry_id, created_by, created_at
         FROM operations WHERE id = $1",
        id
    )
    .fetch_optional(executor)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_operation()
}

/// Like [`fetch_operation`], but takes the row `FOR UPDATE` until the transaction ends.
pub(crate) async fn lock_operation(
    conn: &mut PgConnection,
    id: Uuid,
) -> Result<Operation, StoreError> {
    sqlx::query_as!(
        OperationRow,
        "SELECT id, kind, op_date, contact_id, currency, rate_micro, memo, status, related_id,
                cancels_id, journal_entry_id, created_by, created_at
         FROM operations WHERE id = $1 FOR UPDATE",
        id
    )
    .fetch_optional(conn)
    .await
    .map_err(backend)?
    .ok_or(StoreError::NotFound)?
    .into_operation()
}

pub(crate) async fn fetch_lines<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    operation_id: Uuid,
) -> Result<Vec<OperationLine>, StoreError> {
    sqlx::query_as!(
        LineRow,
        "SELECT operation_id, line_no, product_id, category_id, fixed_asset_id, description,
                quantity, unit_price, subtotal, tax_kind, tax_bp, tax, total, subtotal_base,
                tax_base, cost_base, source_operation_id, source_line_no, adjustment_kind,
                production_role
         FROM operation_lines WHERE operation_id = $1 ORDER BY line_no",
        operation_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(LineRow::into_line)
    .collect()
}

pub(crate) async fn fetch_operation_dates<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    ids: &[Uuid],
) -> Result<BTreeMap<Uuid, NaiveDate>, StoreError> {
    Ok(
        sqlx::query!("SELECT id, op_date FROM operations WHERE id = ANY($1)", ids)
            .fetch_all(executor)
            .await
            .map_err(backend)?
            .into_iter()
            .map(|row| (row.id, row.op_date))
            .collect(),
    )
}

pub(crate) async fn fetch_latest_rate<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    currency: Currency,
    on_or_before: NaiveDate,
) -> Result<Option<ExchangeRate>, StoreError> {
    let copying: Vec<String> = OperationKind::COPIES_SOURCE_RATE
        .iter()
        .map(|kind| kind.key().to_owned())
        .collect();
    sqlx::query!(
        r#"SELECT rate_micro AS "rate_micro!" FROM operations
           WHERE currency = $1 AND rate_micro IS NOT NULL AND status = $2 AND kind <> ALL($3)
                 AND op_date <= $4
           ORDER BY op_date DESC, id DESC LIMIT 1"#,
        currency.code(),
        OperationStatus::Active.key(),
        &copying[..],
        on_or_before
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
    executor: impl Executor<'e, Database = Postgres>,
    operation_id: Uuid,
    kind: OperationKind,
) -> Result<Vec<OperationLine>, StoreError> {
    sqlx::query_as!(
        LineRow,
        "SELECT l.operation_id, l.line_no, l.product_id, l.category_id, l.fixed_asset_id,
                l.description, l.quantity, l.unit_price, l.subtotal, l.tax_kind, l.tax_bp, l.tax,
                l.total, l.subtotal_base, l.tax_base, l.cost_base, l.source_operation_id,
                l.source_line_no, l.adjustment_kind, l.production_role
         FROM operation_lines l JOIN operations o ON o.id = l.operation_id
         WHERE l.source_operation_id = $1 AND o.kind = $2 AND o.status = 'active'
         ORDER BY l.operation_id, l.line_no",
        operation_id,
        kind.key()
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(LineRow::into_line)
    .collect()
}

pub(crate) async fn fetch_open_items_for_operation<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    operation_id: Uuid,
) -> Result<Vec<OpenItem>, StoreError> {
    sqlx::query_as!(
        OpenItemRow,
        "SELECT id, operation_id, kind, contact_id, currency, due_date, original, outstanding,
                outstanding_base, vat_pending_base, active
         FROM open_items WHERE operation_id = $1 ORDER BY id",
        operation_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(OpenItemRow::into_open_item)
    .collect()
}

pub(crate) async fn fetch_settlements_for_operation<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    operation_id: Uuid,
) -> Result<Vec<SettlementRow>, StoreError> {
    Ok(sqlx::query_as!(
        SettlementDbRow,
        "SELECT id, operation_id, open_item_id, amount, carrying_base, paid_base, vat_base
         FROM settlements WHERE operation_id = $1 ORDER BY id",
        operation_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(SettlementDbRow::into_settlement)
    .collect())
}

pub(crate) async fn fetch_settlements_for_open_item<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    open_item_id: Uuid,
) -> Result<Vec<SettlementRow>, StoreError> {
    Ok(sqlx::query_as!(
        SettlementDbRow,
        "SELECT id, operation_id, open_item_id, amount, carrying_base, paid_base, vat_base
         FROM settlements WHERE open_item_id = $1 ORDER BY id",
        open_item_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(SettlementDbRow::into_settlement)
    .collect())
}

pub(crate) async fn fetch_money_movements<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    operation_id: Uuid,
) -> Result<Vec<MoneyMovement>, StoreError> {
    Ok(sqlx::query_as!(
        MoneyMovementDbRow,
        "SELECT id, operation_id, account_id, amount, amount_base
         FROM money_movements WHERE operation_id = $1 ORDER BY id",
        operation_id
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?
    .into_iter()
    .map(|row| MoneyMovement {
        id: row.id,
        operation_id: row.operation_id,
        account_id: row.account_id,
        amount: row.amount,
        amount_base: row.amount_base,
    })
    .collect())
}

pub(crate) async fn list_operations<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    filter: &OperationFilter,
) -> Result<Vec<ListedOperation>, StoreError> {
    let kind = filter.kind.map(|kind| kind.key());
    let status = filter.status.map(|status| status.key());
    let after_date = filter.after.map(|(date, _)| date);
    let after_id = filter.after.map(|(_, id)| id);
    let limit = i64::from(filter.limit);
    // The page is cut first and at most one line joins each of its rows, so what an order made
    // neither changes the page nor is read for orders outside it.
    sqlx::query_as!(
        ListedRow,
        r#"SELECT o.id AS "id!", o.kind AS "kind!", o.op_date AS "op_date!",
                  o.contact_id AS "contact_id?", o.currency AS "currency!",
                  o.rate_micro AS "rate_micro?", o.memo AS "memo!", o.status AS "status!",
                  o.related_id AS "related_id?", o.cancels_id AS "cancels_id?",
                  o.journal_entry_id AS "journal_entry_id!", o.created_by AS "created_by!",
                  o.created_at AS "created_at!", p.id AS "made_id?",
                  l.description AS "made_name?", l.quantity AS "made_quantity?",
                  p.unit AS "made_unit?", l.cost_base AS "made_cost?"
           FROM (
               SELECT * FROM operations
               WHERE ($1::TEXT IS NULL OR kind = $1) AND ($2::DATE IS NULL OR op_date >= $2)
                 AND ($3::DATE IS NULL OR op_date <= $3) AND ($4::TEXT IS NULL OR status = $4)
                 AND ($5::UUID IS NULL OR contact_id = $5)
                 AND ($6::DATE IS NULL OR (op_date, id) < ($6, $7::UUID))
               ORDER BY op_date DESC, id DESC LIMIT $8
           ) o
           LEFT JOIN operation_lines l
             ON o.kind = 'production' AND l.operation_id = o.id AND l.line_no = (
                SELECT MIN(line_no) FROM operation_lines
                WHERE operation_id = o.id AND production_role = 'output')
           LEFT JOIN products p ON p.id = l.product_id
           ORDER BY o.op_date DESC, o.id DESC"#,
        kind,
        filter.from,
        filter.to,
        status,
        filter.contact_id,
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
    executor: impl Executor<'e, Database = Postgres>,
    kind: OpenItemKind,
    only_open: bool,
) -> Result<Vec<(OpenItem, NaiveDate)>, StoreError> {
    sqlx::query!(
        "SELECT i.id, i.operation_id, i.kind, i.contact_id, i.currency, i.due_date, i.original,
                i.outstanding, i.outstanding_base, i.vat_pending_base, i.active,
                o.op_date AS document_date
         FROM open_items i JOIN operations o ON o.id = i.operation_id
         WHERE i.kind = $1 AND (NOT $2 OR (i.active AND i.outstanding > 0))
         ORDER BY i.due_date NULLS LAST, i.id",
        kind.key(),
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
        Ok((item.into_open_item()?, row.document_date))
    })
    .collect()
}

/// Every money account's balance, oldest account first: the sums of its movements, or with
/// `up_to`, of the movements of operations dated on or before it.
pub(crate) async fn money_account_balances<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    up_to: Option<NaiveDate>,
) -> Result<Vec<(Uuid, i64, i64)>, StoreError> {
    // `SUM` of a BIGINT is a NUMERIC, so the totals are exact beyond 2^53. They are cast back to
    // BIGINT, which fails loudly instead of wrapping if one does not fit.
    let rows = sqlx::query!(
        r#"SELECT a.id AS "id!", COALESCE(SUM(m.amount), 0)::BIGINT AS "amount!",
                  COALESCE(SUM(m.amount_base), 0)::BIGINT AS "amount_base!"
           FROM money_accounts a
           LEFT JOIN (SELECT mm.account_id, mm.amount, mm.amount_base
                      FROM money_movements mm JOIN operations o ON o.id = mm.operation_id
                      WHERE $1::DATE IS NULL OR o.op_date <= $1) m ON m.account_id = a.id
           GROUP BY a.id ORDER BY a.created_at, a.id"#,
        up_to
    )
    .fetch_all(executor)
    .await
    .map_err(backend)?;
    Ok(rows
        .into_iter()
        .map(|row| (row.id, row.amount, row.amount_base))
        .collect())
}

pub(crate) async fn money_account_balance<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    id: Uuid,
) -> Result<(i64, i64), StoreError> {
    // As in `money_account_balances`: exact NUMERIC sums, cast back to BIGINT, which fails
    // loudly instead of wrapping.
    let row = sqlx::query!(
        r#"SELECT COALESCE(SUM(amount), 0)::BIGINT AS "amount!",
                  COALESCE(SUM(amount_base), 0)::BIGINT AS "amount_base!"
           FROM money_movements WHERE account_id = $1"#,
        id
    )
    .fetch_one(executor)
    .await
    .map_err(backend)?;
    Ok((row.amount, row.amount_base))
}

pub(crate) async fn insert_operation(
    conn: &mut PgConnection,
    operation: &Operation,
) -> Result<(), StoreError> {
    sqlx::query!(
        "INSERT INTO operations
             (id, kind, op_date, contact_id, currency, rate_micro, memo, status, related_id,
              cancels_id, journal_entry_id, created_by, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13)",
        operation.id,
        operation.kind.key(),
        operation.date,
        operation.contact_id,
        operation.currency.code(),
        operation.rate.map(|rate| rate.micro),
        operation.memo,
        operation.status.key(),
        operation.related_id,
        operation.cancels_id,
        operation.journal_entry_id,
        operation.created_by,
        operation.created_at.trunc_subsecs(6)
    )
    .execute(conn)
    .await
    .map_err(backend)?;
    Ok(())
}

pub(crate) async fn insert_lines(
    conn: &mut PgConnection,
    lines: &[OperationLine],
) -> Result<(), StoreError> {
    for line in lines {
        let (tax_kind, tax_bp) = match line.treatment {
            TaxTreatment::Rate { basis_points } => (
                "rate",
                Some(i32::try_from(basis_points).map_err(|_| {
                    StoreError::Invalid("a tax rate is too large to store".to_owned())
                })?),
            ),
            TaxTreatment::Exempt => ("exempt", None),
        };
        sqlx::query!(
            "INSERT INTO operation_lines
                 (operation_id, line_no, product_id, category_id, fixed_asset_id, description,
                  quantity, unit_price, subtotal, tax_kind, tax_bp, tax, total, subtotal_base,
                  tax_base, cost_base, source_operation_id, source_line_no, adjustment_kind,
                  production_role)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17,
                     $18, $19, $20)",
            line.operation_id,
            line.line_no,
            line.product_id,
            line.category_id,
            line.fixed_asset_id,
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
            line.source.map(|(operation_id, _)| operation_id),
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
    conn: &mut PgConnection,
    id: Uuid,
    status: OperationStatus,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE operations SET status = $2 WHERE id = $1",
        id,
        status.key()
    )
    .execute(conn)
    .await
    .map_err(backend)?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn active_operations_exist(
    conn: &mut PgConnection,
    excluding: &[OperationKind],
) -> Result<bool, StoreError> {
    let excluded: Vec<String> = excluding.iter().map(|kind| kind.key().to_owned()).collect();
    sqlx::query_scalar!(
        r#"SELECT EXISTS (
               SELECT 1 FROM operations WHERE status = 'active' AND kind <> ALL($1)
           ) AS "exists!""#,
        &excluded[..]
    )
    .fetch_one(conn)
    .await
    .map_err(backend)
}

pub(crate) async fn active_opening(
    conn: &mut PgConnection,
) -> Result<Option<Operation>, StoreError> {
    sqlx::query_as!(
        OperationRow,
        "SELECT id, kind, op_date, contact_id, currency, rate_micro, memo, status, related_id,
                cancels_id, journal_entry_id, created_by, created_at
         FROM operations WHERE kind = 'opening' AND status = 'active'
         ORDER BY op_date, id LIMIT 1"
    )
    .fetch_optional(conn)
    .await
    .map_err(backend)?
    .map(OperationRow::into_operation)
    .transpose()
}

pub(crate) async fn insert_open_item(
    conn: &mut PgConnection,
    item: &OpenItem,
) -> Result<(), StoreError> {
    sqlx::query!(
        "INSERT INTO open_items
             (id, operation_id, kind, contact_id, currency, due_date, original, outstanding,
              outstanding_base, vat_pending_base, active, original_base,
              original_vat_pending_base)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $9, $10)",
        item.id,
        item.operation_id,
        item.kind.key(),
        item.contact_id,
        item.currency.code(),
        item.due_date,
        item.original,
        item.outstanding,
        item.outstanding_base,
        item.vat_pending_base,
        item.active
    )
    .execute(conn)
    .await
    .map_err(amount_write_error(OPEN_ITEM_RANGE))?;
    Ok(())
}

pub(crate) async fn lock_open_items(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> Result<Vec<OpenItem>, StoreError> {
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    ids.dedup();
    let rows = sqlx::query_as!(
        OpenItemRow,
        "SELECT id, operation_id, kind, contact_id, currency, due_date, original, outstanding,
                outstanding_base, vat_pending_base, active
         FROM open_items WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        &ids[..]
    )
    .fetch_all(conn)
    .await
    .map_err(backend)?;
    if rows.len() != ids.len() {
        return Err(StoreError::NotFound);
    }
    rows.into_iter().map(OpenItemRow::into_open_item).collect()
}

pub(crate) async fn update_open_item(
    conn: &mut PgConnection,
    id: Uuid,
    outstanding: i64,
    outstanding_base: i64,
    vat_pending_base: i64,
    active: bool,
) -> Result<(), StoreError> {
    let result = sqlx::query!(
        "UPDATE open_items
         SET outstanding = $2, outstanding_base = $3, vat_pending_base = $4, active = $5
         WHERE id = $1",
        id,
        outstanding,
        outstanding_base,
        vat_pending_base,
        active
    )
    .execute(conn)
    .await
    .map_err(amount_write_error(OPEN_ITEM_RANGE))?;
    if result.rows_affected() == 0 {
        return Err(StoreError::NotFound);
    }
    Ok(())
}

pub(crate) async fn insert_settlements(
    conn: &mut PgConnection,
    rows: &[SettlementRow],
) -> Result<(), StoreError> {
    for row in rows {
        sqlx::query!(
            "INSERT INTO settlements
                 (id, operation_id, open_item_id, amount, carrying_base, paid_base, vat_base)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
            row.id,
            row.operation_id,
            row.open_item_id,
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
    conn: &mut PgConnection,
    rows: &[MoneyMovement],
) -> Result<(), StoreError> {
    for row in rows {
        sqlx::query!(
            "INSERT INTO money_movements (id, operation_id, account_id, amount, amount_base)
             VALUES ($1, $2, $3, $4, $5)",
            row.id,
            row.operation_id,
            row.account_id,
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
    conn: &mut PgConnection,
    operation_id: Uuid,
) -> Result<Vec<Operation>, StoreError> {
    sqlx::query_as!(
        OperationRow,
        "SELECT o.id, o.kind, o.op_date, o.contact_id, o.currency, o.rate_micro, o.memo, o.status,
                o.related_id, o.cancels_id, o.journal_entry_id, o.created_by, o.created_at
         FROM operations o
         WHERE o.status = 'active'
           AND (o.related_id = $1
                OR (o.id <> $1 AND EXISTS (
                        SELECT 1 FROM settlements s
                        JOIN open_items i ON i.id = s.open_item_id
                        WHERE s.operation_id = o.id AND i.operation_id = $1)))
         ORDER BY o.op_date, o.id",
        operation_id
    )
    .fetch_all(conn)
    .await
    .map_err(backend)?
    .into_iter()
    .map(OperationRow::into_operation)
    .collect()
}
