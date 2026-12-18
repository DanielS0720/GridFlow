//! The [`ReportReader`] of SQLite: a deferred transaction that only reads.
//!
//! With WAL, the snapshot is fixed by the transaction's first read and writers on other
//! connections do not wait for it.

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::{AccountRef, AccountTotal, DateRange};
use gridflow_store::{
    OperationKind, ReportLine, ReportReader, StoreError, cash_income_of, counted_on,
    sort_account_totals, sort_report_lines, sum_by_day,
};
use sqlx::{Executor, Sqlite, Transaction};
use uuid::fmt::Hyphenated;

use crate::operations::LineRow;
use crate::{backend, corrupt, decode_account, decode_date, encode_account, encode_date};

/// A read-only snapshot on one pooled connection. Dropping it rolls the transaction back.
pub(crate) struct SqliteReader {
    pub(crate) tx: Transaction<'static, Sqlite>,
}

/// Total debit minus total credit of `account` over entries dated `<= up_to`.
pub(crate) async fn account_balance<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    account: &AccountRef,
    up_to: NaiveDate,
) -> Result<i64, StoreError> {
    let (account_kind, account_key) = encode_account(account);
    let up_to = encode_date(up_to)?;
    // Each line has one zero side, so `debit - credit` stays inside i64 and the sum is exact.
    sqlx::query_scalar!(
        r#"SELECT COALESCE(SUM(l.debit - l.credit), 0) AS "balance!: i64"
           FROM journal_lines l JOIN journal_entries e ON e.id = l.entry_id
           WHERE l.account_kind = ? AND l.account_key = ? AND e.entry_date <= ?"#,
        account_kind,
        account_key,
        up_to
    )
    .fetch_one(executor)
    .await
    .map_err(backend)
}

fn decode_kind(key: &str) -> Result<OperationKind, StoreError> {
    OperationKind::from_key(key).ok_or_else(|| corrupt("operation kind", key, "unknown kind"))
}

fn decode_optional_date(text: Option<String>) -> Result<Option<NaiveDate>, StoreError> {
    text.as_deref().map(decode_date).transpose()
}

#[async_trait]
impl ReportReader for SqliteReader {
    async fn account_totals(&mut self, range: DateRange) -> Result<Vec<AccountTotal>, StoreError> {
        let (from, to) = (encode_date(range.from)?, encode_date(range.to)?);
        // SQLite's SUM of integers fails with an overflow error instead of wrapping.
        sqlx::query!(
            r#"SELECT l.account_kind AS "account_kind!", l.account_key AS "account_key!",
                      l.category_id AS "category_id?: Hyphenated",
                      SUM(l.debit) AS "debit!: i64", SUM(l.credit) AS "credit!: i64"
               FROM journal_lines l JOIN journal_entries e ON e.id = l.entry_id
               WHERE e.entry_date BETWEEN ? AND ?
               GROUP BY l.account_kind, l.account_key, l.category_id"#,
            from,
            to
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?
        .into_iter()
        .map(|row| {
            Ok(AccountTotal {
                account: decode_account(&row.account_kind, &row.account_key)?,
                category_id: row.category_id.map(Hyphenated::into_uuid),
                debit: row.debit,
                credit: row.credit,
            })
        })
        .collect::<Result<Vec<_>, StoreError>>()
        .map(|mut totals| {
            sort_account_totals(&mut totals);
            totals
        })
    }

    async fn account_balance(
        &mut self,
        account: &AccountRef,
        up_to: NaiveDate,
    ) -> Result<i64, StoreError> {
        account_balance(&mut *self.tx, account, up_to).await
    }

    async fn report_lines(
        &mut self,
        range: DateRange,
        kinds: &[OperationKind],
    ) -> Result<Vec<ReportLine>, StoreError> {
        // The keys are fixed snake_case words, so the JSON array needs no escaping.
        let kinds = format!(
            "[{}]",
            kinds
                .iter()
                .map(|kind| format!("\"{}\"", kind.key()))
                .collect::<Vec<_>>()
                .join(",")
        );
        let (from, to) = (encode_date(range.from)?, encode_date(range.to)?);
        let rows = sqlx::query!(
            r#"SELECT o.kind AS "kind!", o.op_date AS "op_date!",
                      s.effective_until AS "effective_until?: String",
                      l.operation_id AS "operation_id!: Hyphenated", l.line_no AS "line_no!",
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
                      l.adjustment_kind AS "adjustment_kind?"
               FROM operation_lines l
               JOIN operations o ON o.id = l.operation_id
               JOIN operation_spans s ON s.id = o.id
               WHERE o.kind IN (SELECT value FROM json_each(?))
                     AND (o.op_date BETWEEN ? AND ? OR s.effective_until BETWEEN ? AND ?)"#,
            kinds,
            from,
            to,
            from,
            to
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?;
        let mut lines = Vec::new();
        for row in rows {
            let kind = decode_kind(&row.kind)?;
            let effective_from = decode_date(&row.op_date)?;
            let effective_until = decode_optional_date(row.effective_until)?;
            let line = LineRow {
                operation_id: row.operation_id,
                line_no: row.line_no,
                product_id: row.product_id,
                category_id: row.category_id,
                fixed_asset_id: row.fixed_asset_id,
                description: row.description,
                quantity: row.quantity,
                unit_price: row.unit_price,
                subtotal: row.subtotal,
                tax_kind: row.tax_kind,
                tax_bp: row.tax_bp,
                tax: row.tax,
                total: row.total,
                subtotal_base: row.subtotal_base,
                tax_base: row.tax_base,
                cost_base: row.cost_base,
                source_operation_id: row.source_operation_id,
                source_line_no: row.source_line_no,
                adjustment_kind: row.adjustment_kind,
            }
            .into_line()?;
            for (date, sign) in counted_on(range, effective_from, effective_until) {
                lines.push(ReportLine {
                    date,
                    operation_id: line.operation_id,
                    kind,
                    sign,
                    line: line.clone(),
                });
            }
        }
        sort_report_lines(&mut lines);
        Ok(lines)
    }

    async fn cash_income(&mut self, range: DateRange) -> Result<Vec<(NaiveDate, i64)>, StoreError> {
        let (from, to) = (encode_date(range.from)?, encode_date(range.to)?);
        let rows = sqlx::query!(
            r#"SELECT o.kind AS "kind!", o.op_date AS "op_date!",
                      s.effective_until AS "effective_until?: String",
                      (SELECT COALESCE(SUM(st.paid_base), 0)
                       FROM settlements st JOIN open_items i ON i.id = st.open_item_id
                       WHERE st.operation_id = o.id AND i.kind = 'receivable') AS "paid!: i64",
                      (SELECT COALESCE(SUM(st.vat_base), 0)
                       FROM settlements st JOIN open_items i ON i.id = st.open_item_id
                       WHERE st.operation_id = o.id AND i.kind = 'receivable') AS "vat!: i64",
                      (SELECT COALESCE(SUM(m.amount_base), 0) FROM money_movements m
                       WHERE m.operation_id = o.id) AS "moved!: i64",
                      (SELECT COALESCE(SUM(j.debit), 0) FROM journal_lines j
                       WHERE j.entry_id = o.journal_entry_id AND j.account_kind = 'system'
                             AND j.account_key = 'vat_output_collected') AS "vat_debit!: i64"
               FROM operations o JOIN operation_spans s ON s.id = o.id
               WHERE o.kind IN ('sale', 'collection', 'customer_return', 'sale_discount')
                     AND (o.op_date BETWEEN ? AND ? OR s.effective_until BETWEEN ? AND ?)"#,
            from,
            to,
            from,
            to
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?;
        let mut amounts = Vec::new();
        for row in rows {
            let income = cash_income_of(
                decode_kind(&row.kind)?,
                row.paid,
                row.vat,
                row.moved,
                row.vat_debit,
            )?;
            let effective_from = decode_date(&row.op_date)?;
            let effective_until = decode_optional_date(row.effective_until)?;
            amounts.extend(
                counted_on(range, effective_from, effective_until)
                    .map(|(date, sign)| (date, sign, income)),
            );
        }
        sum_by_day(amounts)
    }
}
