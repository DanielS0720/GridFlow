//! The [`ReportReader`] of SQLite: a deferred transaction that only reads.
//!
//! With WAL, the snapshot is fixed by the transaction's first read and writers on other
//! connections do not wait for it.

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::{AccountRef, AccountTotal, DateRange};
use gridflow_store::{
    FixedAssetAt, LayerSums, MoneyMovementRow, OpenItemAt, OpenItemKind, OperationKind, ReportLine,
    ReportReader, SerialSums, SettledSums, StockRow, StoreError, cash_income_of, counted_on,
    fixed_asset_at, money_flows, open_item_at, sort_account_totals, sort_open_items_at,
    sort_report_lines, stock_rows, sum_by_day, truncate_to,
};
use sqlx::{Executor, Sqlite, Transaction};
use uuid::Uuid;
use uuid::fmt::Hyphenated;

use crate::assets::AssetRow;
use crate::operations::{LineRow, OpenItemRow, money_account_balances};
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

    async fn stock_at(&mut self, date: NaiveDate) -> Result<Vec<StockRow>, StoreError> {
        let on = encode_date(date)?;
        // In force on ?1: dated on or before it and not cancelled on or before it. Every value is
        // a SUM, which SQLite fails instead of wrapping; the arithmetic is done in Rust.
        let layers = sqlx::query!(
            r#"SELECT l.product_id AS "product_id!: Hyphenated",
                      SUM(l.qty_in) AS "qty_in!: i64",
                      SUM((SELECT COALESCE(SUM(c.quantity), 0)
                           FROM inventory_consumptions c JOIN operation_spans cs ON cs.id = c.operation_id
                           WHERE c.layer_id = l.id AND cs.effective_from <= ?1
                                 AND (cs.effective_until IS NULL OR cs.effective_until > ?1)))
                          AS "qty_out!: i64",
                      SUM(l.cost_in) AS "cost_in!: i64",
                      SUM((SELECT COALESCE(SUM(a.amount), 0)
                           FROM cost_adjustments a JOIN operation_spans s_a ON s_a.id = a.operation_id
                           WHERE a.layer_id = l.id AND s_a.effective_until IS NULL))
                          AS "adjusted_now!: i64",
                      SUM((SELECT COALESCE(SUM(a.amount), 0)
                           FROM cost_adjustments a JOIN operation_spans s_a ON s_a.id = a.operation_id
                           WHERE a.layer_id = l.id AND s_a.effective_from <= ?1
                                 AND (s_a.effective_until IS NULL OR s_a.effective_until > ?1)))
                          AS "adjusted_at!: i64",
                      SUM((SELECT COALESCE(SUM(c.cost), 0)
                           FROM inventory_consumptions c JOIN operation_spans cs ON cs.id = c.operation_id
                           WHERE c.layer_id = l.id AND cs.effective_from <= ?1
                                 AND (cs.effective_until IS NULL OR cs.effective_until > ?1)))
                          AS "cost_out!: i64"
               FROM inventory_layers l
               JOIN products p ON p.id = l.product_id
               JOIN operation_spans s ON s.id = l.operation_id
               WHERE p.serial_tracked = 0 AND s.effective_from <= ?1
                     AND (s.effective_until IS NULL OR s.effective_until > ?1)
               GROUP BY l.product_id"#,
            on
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?
        .into_iter()
        .map(|row| LayerSums {
            product_id: row.product_id.into_uuid(),
            qty_in: row.qty_in,
            qty_out: row.qty_out,
            cost_in: row.cost_in,
            adjusted_now: row.adjusted_now,
            adjusted_at: row.adjusted_at,
            cost_out: row.cost_out,
        })
        .collect::<Vec<_>>();
        let serials = sqlx::query!(
            r#"SELECT i.product_id AS "product_id!: Hyphenated", COUNT(*) AS "units!: i64",
                      SUM(x.cost_in) AS "cost_in!: i64", SUM(x.cost_out) AS "cost_out!: i64",
                      SUM((SELECT COALESCE(SUM(a.amount), 0)
                           FROM cost_adjustments a JOIN operation_spans s_a ON s_a.id = a.operation_id
                           WHERE a.serial_item_id = i.id AND s_a.effective_from <= ?1
                                 AND (s_a.effective_until IS NULL OR s_a.effective_until > ?1)))
                          AS "adjusted_at!: i64"
               FROM (SELECT m.serial_item_id AS item_id,
                            SUM(CASE WHEN m.direction = 'in' THEN 1 ELSE -1 END) AS net,
                            SUM(CASE WHEN m.direction = 'in' THEN m.cost ELSE 0 END) AS cost_in,
                            SUM(CASE WHEN m.direction = 'out' THEN m.cost ELSE 0 END) AS cost_out
                     FROM serial_movements m JOIN operation_spans s ON s.id = m.operation_id
                     WHERE s.effective_from <= ?1
                           AND (s.effective_until IS NULL OR s.effective_until > ?1)
                     GROUP BY m.serial_item_id) x
               JOIN serial_items i ON i.id = x.item_id
               JOIN products p ON p.id = i.product_id
               WHERE x.net = 1 AND p.serial_tracked = 1
               GROUP BY i.product_id"#,
            on
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?
        .into_iter()
        .map(|row| SerialSums {
            product_id: row.product_id.into_uuid(),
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
        let on = encode_date(date)?;
        let rows = sqlx::query!(
            r#"SELECT i.id AS "id!: Hyphenated", i.operation_id AS "operation_id!: Hyphenated",
                      i.kind AS "kind!", i.contact_id AS "contact_id?: Hyphenated",
                      i.currency AS "currency!", i.due_date AS "due_date?",
                      i.original AS "original!: i64", i.outstanding AS "outstanding!: i64",
                      i.outstanding_base AS "outstanding_base!: i64",
                      i.vat_pending_base AS "vat_pending_base!: i64", i.active AS "active!: bool",
                      s.effective_from AS "document_date!", c.name AS "contact_name?",
                      (SELECT COALESCE(SUM(CASE WHEN ss.effective_from <= ?1
                                                     AND (ss.effective_until IS NULL
                                                          OR ss.effective_until > ?1)
                                                THEN st.amount ELSE 0 END), 0)
                       FROM settlements st JOIN operation_spans ss ON ss.id = st.operation_id
                       WHERE st.open_item_id = i.id) AS "amount_at!: i64",
                      (SELECT COALESCE(SUM(CASE WHEN ss.effective_until IS NULL
                                                THEN st.carrying_base ELSE 0 END), 0)
                       FROM settlements st JOIN operation_spans ss ON ss.id = st.operation_id
                       WHERE st.open_item_id = i.id) AS "carrying_now!: i64",
                      (SELECT COALESCE(SUM(CASE WHEN ss.effective_from <= ?1
                                                     AND (ss.effective_until IS NULL
                                                          OR ss.effective_until > ?1)
                                                THEN st.carrying_base ELSE 0 END), 0)
                       FROM settlements st JOIN operation_spans ss ON ss.id = st.operation_id
                       WHERE st.open_item_id = i.id) AS "carrying_at!: i64",
                      (SELECT COALESCE(SUM(CASE WHEN ss.effective_until IS NULL
                                                THEN st.vat_base ELSE 0 END), 0)
                       FROM settlements st JOIN operation_spans ss ON ss.id = st.operation_id
                       WHERE st.open_item_id = i.id) AS "vat_now!: i64",
                      (SELECT COALESCE(SUM(CASE WHEN ss.effective_from <= ?1
                                                     AND (ss.effective_until IS NULL
                                                          OR ss.effective_until > ?1)
                                                THEN st.vat_base ELSE 0 END), 0)
                       FROM settlements st JOIN operation_spans ss ON ss.id = st.operation_id
                       WHERE st.open_item_id = i.id) AS "vat_at!: i64"
               FROM open_items i
               JOIN operation_spans s ON s.id = i.operation_id
               LEFT JOIN contacts c ON c.id = i.contact_id
               WHERE i.kind = ?2 AND s.effective_from <= ?1
                     AND (s.effective_until IS NULL OR s.effective_until > ?1)"#,
            on,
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
            let document_date = decode_date(&row.document_date)?;
            items.extend(open_item_at(item, document_date, row.contact_name, sums)?);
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
        let (from, to) = (encode_date(range.from)?, encode_date(range.to)?);
        // Outflows are summed as negative amounts and negated in Rust: negating in SQL could
        // overflow into a float.
        let rows = sqlx::query!(
            r#"SELECT a.id AS "id!: Hyphenated",
                      COALESCE(SUM(CASE WHEN m.amount > 0 THEN m.amount ELSE 0 END), 0)
                          AS "inflow!: i64",
                      COALESCE(SUM(CASE WHEN m.amount < 0 THEN m.amount ELSE 0 END), 0)
                          AS "outflow!: i64"
               FROM money_accounts a
               LEFT JOIN (SELECT mm.account_id, mm.amount
                          FROM money_movements mm JOIN operations o ON o.id = mm.operation_id
                          WHERE o.op_date BETWEEN ?1 AND ?2) m ON m.account_id = a.id
               GROUP BY a.id ORDER BY a.created_at, a.id"#,
            from,
            to
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?;
        money_flows(
            rows.into_iter()
                .map(|row| (row.id.into_uuid(), row.inflow, row.outflow)),
        )
    }

    async fn money_movements_in(
        &mut self,
        range: DateRange,
        limit: u32,
    ) -> Result<(Vec<MoneyMovementRow>, bool), StoreError> {
        let (from, to) = (encode_date(range.from)?, encode_date(range.to)?);
        let fetch = i64::from(limit) + 1;
        let rows = sqlx::query!(
            r#"SELECT o.op_date AS "op_date!", o.id AS "operation_id!: Hyphenated",
                      o.kind AS "kind!", o.memo AS "memo!",
                      m.account_id AS "account_id!: Hyphenated", m.amount AS "amount!: i64",
                      m.amount_base AS "amount_base!: i64"
               FROM money_movements m JOIN operations o ON o.id = m.operation_id
               WHERE o.op_date BETWEEN ?1 AND ?2
               ORDER BY o.op_date, o.id, m.id
               LIMIT ?3"#,
            from,
            to,
            fetch
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?
        .into_iter()
        .map(|row| {
            Ok(MoneyMovementRow {
                date: decode_date(&row.op_date)?,
                operation_id: row.operation_id.into_uuid(),
                kind: decode_kind(&row.kind)?,
                memo: row.memo,
                account_id: row.account_id.into_uuid(),
                amount: row.amount,
                amount_base: row.amount_base,
            })
        })
        .collect::<Result<Vec<_>, StoreError>>()?;
        Ok(truncate_to(rows, limit))
    }

    async fn fixed_assets_at(&mut self, date: NaiveDate) -> Result<Vec<FixedAssetAt>, StoreError> {
        let on = encode_date(date)?;
        let rows = sqlx::query!(
            r#"SELECT a.id AS "id!: Hyphenated", a.operation_id AS "operation_id!: Hyphenated",
                      a.name AS "name!", a.category AS "category!",
                      a.cost_base AS "cost_base!: i64", a.annual_rate_bp AS "annual_rate_bp!: i64",
                      a.in_service_date AS "in_service_date!",
                      a.depreciated_through AS "depreciated_through?",
                      a.accumulated_base AS "accumulated_base!: i64", a.status AS "status!",
                      a.disposal_operation_id AS "disposal_operation_id?: Hyphenated",
                      s.effective_from AS "acquired_on!", o.kind AS "acquired_by!",
                      (SELECT COALESCE(SUM(l.subtotal_base), 0)
                       FROM operation_lines l JOIN operations d ON d.id = l.operation_id
                       WHERE l.fixed_asset_id = a.id AND d.kind = 'depreciation'
                             AND d.op_date > ?1) AS "later_depreciation!: i64",
                      (SELECT MAX(d.op_date)
                       FROM operation_lines l JOIN operations d ON d.id = l.operation_id
                       WHERE l.fixed_asset_id = a.id AND d.kind = 'depreciation'
                             AND d.op_date <= ?1) AS "last_depreciation?: String",
                      (SELECT MAX(ds.effective_from)
                       FROM operation_lines l
                       JOIN operations d ON d.id = l.operation_id
                       JOIN operation_spans ds ON ds.id = d.id
                       WHERE l.fixed_asset_id = a.id AND d.kind = 'asset_disposal'
                             AND ds.effective_from <= ?1
                             AND (ds.effective_until IS NULL OR ds.effective_until > ?1))
                          AS "disposed_on?: String"
               FROM fixed_assets a
               JOIN operations o ON o.id = a.operation_id
               JOIN operation_spans s ON s.id = a.operation_id
               WHERE s.effective_from <= ?1
                     AND (s.effective_until IS NULL OR s.effective_until > ?1)
               ORDER BY a.id"#,
            on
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
                decode_date(&row.acquired_on)?,
                decode_kind(&row.acquired_by)? == OperationKind::Opening,
                row.later_depreciation,
                decode_optional_date(row.last_depreciation)?,
                decode_optional_date(row.disposed_on)?,
            )?);
        }
        Ok(assets)
    }
}
