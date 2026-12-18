//! The [`ReportReader`] of PostgreSQL: a REPEATABLE READ, READ ONLY transaction, whose snapshot
//! is fixed by its first statement.

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::{AccountRef, AccountTotal, DateRange};
use gridflow_store::{
    FixedAssetAt, LayerSums, MoneyMovementRow, OpenItemAt, OpenItemKind, OperationKind, ReportLine,
    ReportReader, SerialSums, SettledSums, StockRow, StoreError, cash_income_of, counted_on,
    fixed_asset_at, money_flows, open_item_at, sort_account_totals, sort_open_items_at,
    sort_report_lines, stock_rows, sum_by_day, truncate_to,
};
use sqlx::{Executor, Postgres, Transaction};
use uuid::Uuid;

use crate::assets::AssetRow;
use crate::operations::{LineRow, OpenItemRow, money_account_balances};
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

    async fn stock_at(&mut self, date: NaiveDate) -> Result<Vec<StockRow>, StoreError> {
        // In force on $1: dated on or before it and not cancelled on or before it. The NUMERIC
        // sums are cast back to BIGINT, which fails instead of wrapping; the arithmetic is done in
        // Rust.
        let layers = sqlx::query!(
            r#"SELECT l.product_id AS "product_id!",
                      SUM(l.qty_in)::BIGINT AS "qty_in!",
                      SUM((SELECT COALESCE(SUM(c.quantity), 0)
                           FROM inventory_consumptions c JOIN operation_spans cs ON cs.id = c.operation_id
                           WHERE c.layer_id = l.id AND cs.effective_from <= $1
                                 AND (cs.effective_until IS NULL OR cs.effective_until > $1)))::BIGINT
                          AS "qty_out!",
                      SUM(l.cost_in)::BIGINT AS "cost_in!",
                      SUM((SELECT COALESCE(SUM(a.amount), 0)
                           FROM cost_adjustments a JOIN operation_spans s_a ON s_a.id = a.operation_id
                           WHERE a.layer_id = l.id AND s_a.effective_until IS NULL))::BIGINT
                          AS "adjusted_now!",
                      SUM((SELECT COALESCE(SUM(a.amount), 0)
                           FROM cost_adjustments a JOIN operation_spans s_a ON s_a.id = a.operation_id
                           WHERE a.layer_id = l.id AND s_a.effective_from <= $1
                                 AND (s_a.effective_until IS NULL OR s_a.effective_until > $1)))::BIGINT
                          AS "adjusted_at!",
                      SUM((SELECT COALESCE(SUM(c.cost), 0)
                           FROM inventory_consumptions c JOIN operation_spans cs ON cs.id = c.operation_id
                           WHERE c.layer_id = l.id AND cs.effective_from <= $1
                                 AND (cs.effective_until IS NULL OR cs.effective_until > $1)))::BIGINT
                          AS "cost_out!"
               FROM inventory_layers l
               JOIN products p ON p.id = l.product_id
               JOIN operation_spans s ON s.id = l.operation_id
               WHERE NOT p.serial_tracked AND s.effective_from <= $1
                     AND (s.effective_until IS NULL OR s.effective_until > $1)
               GROUP BY l.product_id"#,
            date
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?
        .into_iter()
        .map(|row| LayerSums {
            product_id: row.product_id,
            qty_in: row.qty_in,
            qty_out: row.qty_out,
            cost_in: row.cost_in,
            adjusted_now: row.adjusted_now,
            adjusted_at: row.adjusted_at,
            cost_out: row.cost_out,
        })
        .collect::<Vec<_>>();
        let serials = sqlx::query!(
            r#"SELECT i.product_id AS "product_id!", COUNT(*) AS "units!",
                      SUM(x.cost_in)::BIGINT AS "cost_in!", SUM(x.cost_out)::BIGINT AS "cost_out!",
                      SUM((SELECT COALESCE(SUM(a.amount), 0)
                           FROM cost_adjustments a JOIN operation_spans s_a ON s_a.id = a.operation_id
                           WHERE a.serial_item_id = i.id AND s_a.effective_from <= $1
                                 AND (s_a.effective_until IS NULL OR s_a.effective_until > $1)))::BIGINT
                          AS "adjusted_at!"
               FROM (SELECT m.serial_item_id AS item_id,
                            SUM(CASE WHEN m.direction = 'in' THEN 1 ELSE -1 END) AS net,
                            SUM(CASE WHEN m.direction = 'in' THEN m.cost ELSE 0 END) AS cost_in,
                            SUM(CASE WHEN m.direction = 'out' THEN m.cost ELSE 0 END) AS cost_out
                     FROM serial_movements m JOIN operation_spans s ON s.id = m.operation_id
                     WHERE s.effective_from <= $1
                           AND (s.effective_until IS NULL OR s.effective_until > $1)
                     GROUP BY m.serial_item_id) x
               JOIN serial_items i ON i.id = x.item_id
               JOIN products p ON p.id = i.product_id
               WHERE x.net = 1 AND p.serial_tracked
               GROUP BY i.product_id"#,
            date
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?
        .into_iter()
        .map(|row| SerialSums {
            product_id: row.product_id,
            units: row.units,
            cost_in: row.cost_in,
            cost_out: row.cost_out,
            adjusted_at: row.adjusted_at,
        })
        .collect::<Vec<_>>();
        stock_rows(&layers, &serials)
    }

    async fn open_items_at(
        &mut self,
        kind: OpenItemKind,
        date: NaiveDate,
    ) -> Result<Vec<OpenItemAt>, StoreError> {
        let rows = sqlx::query!(
            r#"SELECT i.id, i.operation_id, i.kind, i.contact_id, i.currency, i.due_date,
                      i.original, i.outstanding, i.outstanding_base, i.vat_pending_base, i.active,
                      s.effective_from AS "document_date!", c.name AS "contact_name?",
                      (SELECT COALESCE(SUM(st.amount) FILTER (
                                  WHERE ss.effective_from <= $1
                                        AND (ss.effective_until IS NULL OR ss.effective_until > $1)),
                              0)::BIGINT
                       FROM settlements st JOIN operation_spans ss ON ss.id = st.operation_id
                       WHERE st.open_item_id = i.id) AS "amount_at!",
                      (SELECT COALESCE(SUM(st.carrying_base) FILTER (
                                  WHERE ss.effective_until IS NULL), 0)::BIGINT
                       FROM settlements st JOIN operation_spans ss ON ss.id = st.operation_id
                       WHERE st.open_item_id = i.id) AS "carrying_now!",
                      (SELECT COALESCE(SUM(st.carrying_base) FILTER (
                                  WHERE ss.effective_from <= $1
                                        AND (ss.effective_until IS NULL OR ss.effective_until > $1)),
                              0)::BIGINT
                       FROM settlements st JOIN operation_spans ss ON ss.id = st.operation_id
                       WHERE st.open_item_id = i.id) AS "carrying_at!",
                      (SELECT COALESCE(SUM(st.vat_base) FILTER (
                                  WHERE ss.effective_until IS NULL), 0)::BIGINT
                       FROM settlements st JOIN operation_spans ss ON ss.id = st.operation_id
                       WHERE st.open_item_id = i.id) AS "vat_now!",
                      (SELECT COALESCE(SUM(st.vat_base) FILTER (
                                  WHERE ss.effective_from <= $1
                                        AND (ss.effective_until IS NULL OR ss.effective_until > $1)),
                              0)::BIGINT
                       FROM settlements st JOIN operation_spans ss ON ss.id = st.operation_id
                       WHERE st.open_item_id = i.id) AS "vat_at!"
               FROM open_items i
               JOIN operation_spans s ON s.id = i.operation_id
               LEFT JOIN contacts c ON c.id = i.contact_id
               WHERE i.kind = $2 AND s.effective_from <= $1
                     AND (s.effective_until IS NULL OR s.effective_until > $1)"#,
            date,
            kind.key()
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?;
        let mut items = Vec::new();
        for row in rows {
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
            }
            .into_open_item()?;
            let sums = SettledSums {
                amount_at: row.amount_at,
                carrying_now: row.carrying_now,
                carrying_at: row.carrying_at,
                vat_now: row.vat_now,
                vat_at: row.vat_at,
            };
            items.extend(open_item_at(
                item,
                row.document_date,
                row.contact_name,
                sums,
            )?);
        }
        sort_open_items_at(&mut items);
        Ok(items)
    }

    async fn money_balances_at(
        &mut self,
        date: NaiveDate,
    ) -> Result<Vec<(Uuid, i64, i64)>, StoreError> {
        money_account_balances(&mut *self.tx, Some(date)).await
    }

    async fn money_flows_in(
        &mut self,
        range: DateRange,
    ) -> Result<Vec<(Uuid, i64, i64)>, StoreError> {
        // Outflows are summed as negative amounts and negated in Rust, as on SQLite.
        let rows = sqlx::query!(
            r#"SELECT a.id AS "id!",
                      COALESCE(SUM(m.amount) FILTER (WHERE m.amount > 0), 0)::BIGINT
                          AS "inflow!",
                      COALESCE(SUM(m.amount) FILTER (WHERE m.amount < 0), 0)::BIGINT
                          AS "outflow!"
               FROM money_accounts a
               LEFT JOIN (SELECT mm.account_id, mm.amount
                          FROM money_movements mm JOIN operations o ON o.id = mm.operation_id
                          WHERE o.op_date BETWEEN $1 AND $2) m ON m.account_id = a.id
               GROUP BY a.id ORDER BY a.created_at, a.id"#,
            range.from,
            range.to
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?;
        money_flows(
            rows.into_iter()
                .map(|row| (row.id, row.inflow, row.outflow)),
        )
    }

    async fn money_movements_in(
        &mut self,
        range: DateRange,
        limit: u32,
    ) -> Result<(Vec<MoneyMovementRow>, bool), StoreError> {
        let fetch = i64::from(limit) + 1;
        let rows = sqlx::query!(
            r#"SELECT o.op_date, o.id AS operation_id, o.kind, o.memo, m.account_id, m.amount,
                      m.amount_base
               FROM money_movements m JOIN operations o ON o.id = m.operation_id
               WHERE o.op_date BETWEEN $1 AND $2
               ORDER BY o.op_date, o.id, m.id
               LIMIT $3"#,
            range.from,
            range.to,
            fetch
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?
        .into_iter()
        .map(|row| {
            Ok(MoneyMovementRow {
                date: row.op_date,
                operation_id: row.operation_id,
                kind: decode_kind(&row.kind)?,
                memo: row.memo,
                account_id: row.account_id,
                amount: row.amount,
                amount_base: row.amount_base,
            })
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
        Ok(truncate_to(rows, limit))
    }

    async fn fixed_assets_at(&mut self, date: NaiveDate) -> Result<Vec<FixedAssetAt>, StoreError> {
        let rows = sqlx::query!(
            r#"SELECT a.id, a.operation_id, a.name, a.category, a.cost_base, a.annual_rate_bp,
                      a.in_service_date, a.depreciated_through, a.accumulated_base, a.status,
                      a.disposal_operation_id,
                      s.effective_from AS "acquired_on!", o.kind AS acquired_by,
                      (SELECT COALESCE(SUM(l.subtotal_base), 0)::BIGINT
                       FROM operation_lines l JOIN operations d ON d.id = l.operation_id
                       WHERE l.fixed_asset_id = a.id AND d.kind = 'depreciation'
                             AND d.op_date > $1) AS "later_depreciation!",
                      (SELECT MAX(d.op_date)
                       FROM operation_lines l JOIN operations d ON d.id = l.operation_id
                       WHERE l.fixed_asset_id = a.id AND d.kind = 'depreciation'
                             AND d.op_date <= $1) AS "last_depreciation?",
                      (SELECT MAX(ds.effective_from)
                       FROM operation_lines l
                       JOIN operations d ON d.id = l.operation_id
                       JOIN operation_spans ds ON ds.id = d.id
                       WHERE l.fixed_asset_id = a.id AND d.kind = 'asset_disposal'
                             AND ds.effective_from <= $1
                             AND (ds.effective_until IS NULL OR ds.effective_until > $1))
                          AS "disposed_on?"
               FROM fixed_assets a
               JOIN operations o ON o.id = a.operation_id
               JOIN operation_spans s ON s.id = a.operation_id
               WHERE s.effective_from <= $1
                     AND (s.effective_until IS NULL OR s.effective_until > $1)
               ORDER BY a.id"#,
            date
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?;
        let mut assets = Vec::with_capacity(rows.len());
        for row in rows {
            let asset = AssetRow {
                id: row.id,
                operation_id: row.operation_id,
                name: row.name,
                category: row.category,
                cost_base: row.cost_base,
                annual_rate_bp: row.annual_rate_bp,
                in_service_date: row.in_service_date,
                depreciated_through: row.depreciated_through,
                accumulated_base: row.accumulated_base,
                status: row.status,
                disposal_operation_id: row.disposal_operation_id,
            }
            .into_asset()?;
            assets.push(fixed_asset_at(
                asset,
                row.acquired_on,
                decode_kind(&row.acquired_by)? == OperationKind::Opening,
                row.later_depreciation,
                row.last_depreciation,
                row.disposed_on,
            )?);
        }
        Ok(assets)
    }
}
