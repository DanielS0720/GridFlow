//! The [`ReportReader`] of PostgreSQL: a REPEATABLE READ, READ ONLY transaction, whose snapshot
//! is fixed by its first statement.

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::{AccountRef, AccountTotal, DateRange};
use gridflow_store::{
    OperationKind, ReportLine, ReportReader, StoreError, cash_income_of, counted_on,
    sort_account_totals, sort_report_lines, sum_by_day,
};
use sqlx::{Executor, Postgres, Transaction};

use crate::operations::LineRow;
use crate::{backend, corrupt, decode_account, encode_account};

/// A read-only snapshot on one pooled connection. Dropping it rolls the transaction back.
pub(crate) struct PgReader {
    pub(crate) tx: Transaction<'static, Postgres>,
}

/// Total debit minus total credit of `account` over entries dated `<= up_to`.
pub(crate) async fn account_balance<'e>(
    executor: impl Executor<'e, Database = Postgres>,
    account: &AccountRef,
    up_to: NaiveDate,
) -> Result<i64, StoreError> {
    let (account_kind, account_key) = encode_account(account);
    // `SUM` of a BIGINT is a NUMERIC, so the totals are exact beyond 2^53. The difference is
    // cast back to BIGINT, which fails loudly instead of wrapping if it does not fit.
    sqlx::query_scalar!(
        r#"SELECT COALESCE(SUM(l.debit) - SUM(l.credit), 0)::BIGINT AS "balance!"
           FROM journal_lines l JOIN journal_entries e ON e.id = l.entry_id
           WHERE l.account_kind = $1 AND l.account_key = $2 AND e.entry_date <= $3"#,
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

#[async_trait]
impl ReportReader for PgReader {
    async fn account_totals(&mut self, range: DateRange) -> Result<Vec<AccountTotal>, StoreError> {
        // The NUMERIC sums are cast back to BIGINT, which fails instead of wrapping.
        sqlx::query!(
            r#"SELECT l.account_kind AS "account_kind!", l.account_key AS "account_key!",
                      l.category_id, SUM(l.debit)::BIGINT AS "debit!",
                      SUM(l.credit)::BIGINT AS "credit!"
               FROM journal_lines l JOIN journal_entries e ON e.id = l.entry_id
               WHERE e.entry_date BETWEEN $1 AND $2
               GROUP BY l.account_kind, l.account_key, l.category_id"#,
            range.from,
            range.to
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?
        .into_iter()
        .map(|row| {
            Ok(AccountTotal {
                account: decode_account(&row.account_kind, &row.account_key)?,
                category_id: row.category_id,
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
        let kinds: Vec<String> = kinds.iter().map(|kind| kind.key().to_owned()).collect();
        let rows = sqlx::query!(
            r#"SELECT o.kind, o.op_date, s.effective_until AS "effective_until?",
                      l.operation_id, l.line_no, l.product_id, l.category_id, l.fixed_asset_id,
                      l.description, l.quantity, l.unit_price, l.subtotal, l.tax_kind, l.tax_bp,
                      l.tax, l.total, l.subtotal_base, l.tax_base, l.cost_base,
                      l.source_operation_id, l.source_line_no, l.adjustment_kind
               FROM operation_lines l
               JOIN operations o ON o.id = l.operation_id
               JOIN operation_spans s ON s.id = o.id
               WHERE o.kind = ANY($1)
                     AND (o.op_date BETWEEN $2 AND $3 OR s.effective_until BETWEEN $2 AND $3)"#,
            &kinds[..],
            range.from,
            range.to
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?;
        let mut lines = Vec::new();
        for row in rows {
            let kind = decode_kind(&row.kind)?;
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
            for (date, sign) in counted_on(range, row.op_date, row.effective_until) {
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
        let rows = sqlx::query!(
            r#"SELECT o.kind, o.op_date, s.effective_until AS "effective_until?",
                      (SELECT COALESCE(SUM(st.paid_base), 0)::BIGINT
                       FROM settlements st JOIN open_items i ON i.id = st.open_item_id
                       WHERE st.operation_id = o.id AND i.kind = 'receivable') AS "paid!",
                      (SELECT COALESCE(SUM(st.vat_base), 0)::BIGINT
                       FROM settlements st JOIN open_items i ON i.id = st.open_item_id
                       WHERE st.operation_id = o.id AND i.kind = 'receivable') AS "vat!",
                      (SELECT COALESCE(SUM(m.amount_base), 0)::BIGINT FROM money_movements m
                       WHERE m.operation_id = o.id) AS "moved!",
                      (SELECT COALESCE(SUM(j.debit), 0)::BIGINT FROM journal_lines j
                       WHERE j.entry_id = o.journal_entry_id AND j.account_kind = 'system'
                             AND j.account_key = 'vat_output_collected') AS "vat_debit!"
               FROM operations o JOIN operation_spans s ON s.id = o.id
               WHERE o.kind IN ('sale', 'collection', 'customer_return', 'sale_discount')
                     AND (o.op_date BETWEEN $1 AND $2 OR s.effective_until BETWEEN $1 AND $2)"#,
            range.from,
            range.to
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
            amounts.extend(
                counted_on(range, row.op_date, row.effective_until)
                    .map(|(date, sign)| (date, sign, income)),
            );
        }
        sum_by_day(amounts)
    }
}
