//! The PostgreSQL [`StoreTx`].
//!
//! The transaction runs at READ COMMITTED: a statement that waits for a row lock re-reads the
//! newest committed row instead of failing with a serialization error. Lock methods take row
//! locks in the order documented on [`StoreTx`].

use std::collections::BTreeMap;

use async_trait::async_trait;
use chrono::NaiveDate;
use gridflow_core::{Currency, ExchangeRate, JournalEntry, Quantity};
use gridflow_store::{
    AssetStatus, BusinessSettings, Category, Consumption, Contact, CostAdjustment, CostCorrection,
    FixedAsset, IdempotencyRecord, InventoryLayer, LaterConsumption, MoneyAccount, MoneyMovement,
    OpenItem, Operation, OperationKind, OperationLine, OperationStatus, Product,
    REVERSED_ENTRY_NOT_FOUND, Recipe, SerialItem, SerialMovement, SerialStatus, SettlementRow,
    StoreError, StoreTx, validate_entry,
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

use crate::{
    CategoryRow, ContactRow, MoneyAccountRow, ProductRow, SettingsRow, assets, backend,
    encode_account, fetch_journal_entry, idempotency, inventory, now, operations, recipes,
};

/// A write transaction that owns its pooled connection. Dropping it rolls back.
pub(crate) struct PgTx {
    pub(crate) tx: Transaction<'static, Postgres>,
}

#[async_trait]
impl StoreTx for PgTx {
    async fn commit(self: Box<Self>) -> Result<(), StoreError> {
        self.tx.commit().await.map_err(backend)
    }

    async fn claim_idempotency_key(
        &mut self,
        key: Uuid,
    ) -> Result<Option<IdempotencyRecord>, StoreError> {
        idempotency::claim_key(&mut self.tx, key).await
    }

    async fn insert_idempotency_record(
        &mut self,
        record: &IdempotencyRecord,
    ) -> Result<(), StoreError> {
        idempotency::insert_record(&mut self.tx, record).await
    }

    async fn settings_for_posting(&mut self) -> Result<BusinessSettings, StoreError> {
        sqlx::query_as!(
            SettingsRow,
            "SELECT business_name, base_currency, closed_through, serial_threshold,
                    fiscal_year_start_month, tax_regime, isr_rate_bp, isr_basis, report_language,
                    vat_rates_bp
             FROM settings WHERE id = 1 FOR SHARE"
        )
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_settings()
    }

    async fn lock_settings(&mut self) -> Result<BusinessSettings, StoreError> {
        sqlx::query_as!(
            SettingsRow,
            "SELECT business_name, base_currency, closed_through, serial_threshold,
                    fiscal_year_start_month, tax_regime, isr_rate_bp, isr_basis, report_language,
                    vat_rates_bp
             FROM settings WHERE id = 1 FOR UPDATE"
        )
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_settings()
    }

    async fn set_closed_through(&mut self, date: NaiveDate) -> Result<(), StoreError> {
        let result = sqlx::query!("UPDATE settings SET closed_through = $1 WHERE id = 1", date)
            .execute(&mut *self.tx)
            .await
            .map_err(backend)?;
        if result.rows_affected() == 0 {
            return Err(StoreError::NotFound);
        }
        Ok(())
    }

    async fn category(&mut self, id: Uuid) -> Result<Category, StoreError> {
        sqlx::query_as!(
            CategoryRow,
            "SELECT id, name, level, active FROM categories WHERE id = $1",
            id
        )
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_category()
    }

    async fn contact(&mut self, id: Uuid) -> Result<Contact, StoreError> {
        sqlx::query_as!(
            ContactRow,
            "SELECT id, name, kind, tax_id, active FROM contacts WHERE id = $1",
            id
        )
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_contact()
    }

    async fn money_account(&mut self, id: Uuid) -> Result<MoneyAccount, StoreError> {
        sqlx::query_as!(
            MoneyAccountRow,
            "SELECT id, name, kind, currency, active FROM money_accounts WHERE id = $1",
            id
        )
        .fetch_optional(&mut *self.tx)
        .await
        .map_err(backend)?
        .ok_or(StoreError::NotFound)?
        .into_money_account()
    }

    async fn lock_products(&mut self, ids: &[Uuid]) -> Result<Vec<Product>, StoreError> {
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        let rows = sqlx::query_as!(
            ProductRow,
            "SELECT id, sku, name, kind, serial_tracked, unit, revenue_category_id, active
             FROM products WHERE id = ANY($1) ORDER BY id FOR UPDATE",
            &ids[..]
        )
        .fetch_all(&mut *self.tx)
        .await
        .map_err(backend)?;
        if rows.len() != ids.len() {
            return Err(StoreError::NotFound);
        }
        rows.into_iter().map(ProductRow::into_product).collect()
    }

    async fn recipe(&mut self, product_id: Uuid) -> Result<Option<Recipe>, StoreError> {
        recipes::fetch_recipe(&mut *self.tx, product_id).await
    }

    async fn insert_operation(&mut self, operation: &Operation) -> Result<(), StoreError> {
        operations::insert_operation(&mut self.tx, operation).await
    }

    async fn insert_lines(&mut self, lines: &[OperationLine]) -> Result<(), StoreError> {
        operations::insert_lines(&mut self.tx, lines).await
    }

    async fn lock_operation(&mut self, id: Uuid) -> Result<Operation, StoreError> {
        operations::lock_operation(&mut self.tx, id).await
    }

    async fn operation_dates(
        &mut self,
        ids: &[Uuid],
    ) -> Result<BTreeMap<Uuid, NaiveDate>, StoreError> {
        operations::fetch_operation_dates(&mut *self.tx, ids).await
    }

    async fn latest_rate(
        &mut self,
        currency: Currency,
        on_or_before: NaiveDate,
    ) -> Result<Option<ExchangeRate>, StoreError> {
        operations::fetch_latest_rate(&mut *self.tx, currency, on_or_before).await
    }

    async fn operation_lines(&mut self, id: Uuid) -> Result<Vec<OperationLine>, StoreError> {
        operations::fetch_lines(&mut *self.tx, id).await
    }

    async fn lines_sourced_from(
        &mut self,
        operation_id: Uuid,
        kind: OperationKind,
    ) -> Result<Vec<OperationLine>, StoreError> {
        operations::fetch_lines_sourced_from(&mut *self.tx, operation_id, kind).await
    }

    async fn set_operation_status(
        &mut self,
        id: Uuid,
        status: OperationStatus,
    ) -> Result<(), StoreError> {
        operations::set_operation_status(&mut self.tx, id, status).await
    }

    async fn active_operations_exist(
        &mut self,
        excluding: &[OperationKind],
    ) -> Result<bool, StoreError> {
        operations::active_operations_exist(&mut self.tx, excluding).await
    }

    async fn active_opening(&mut self) -> Result<Option<Operation>, StoreError> {
        operations::active_opening(&mut self.tx).await
    }

    async fn insert_open_item(&mut self, item: &OpenItem) -> Result<(), StoreError> {
        operations::insert_open_item(&mut self.tx, item).await
    }

    async fn lock_open_items(&mut self, ids: &[Uuid]) -> Result<Vec<OpenItem>, StoreError> {
        operations::lock_open_items(&mut self.tx, ids).await
    }

    async fn open_items_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<OpenItem>, StoreError> {
        operations::fetch_open_items_for_operation(&mut *self.tx, operation_id).await
    }

    async fn update_open_item(
        &mut self,
        id: Uuid,
        outstanding: i64,
        outstanding_base: i64,
        vat_pending_base: i64,
        active: bool,
    ) -> Result<(), StoreError> {
        operations::update_open_item(
            &mut self.tx,
            id,
            outstanding,
            outstanding_base,
            vat_pending_base,
            active,
        )
        .await
    }

    async fn insert_settlements(&mut self, rows: &[SettlementRow]) -> Result<(), StoreError> {
        operations::insert_settlements(&mut self.tx, rows).await
    }

    async fn settlements_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<SettlementRow>, StoreError> {
        operations::fetch_settlements_for_operation(&mut *self.tx, operation_id).await
    }

    async fn settlements_for_open_item(
        &mut self,
        open_item_id: Uuid,
    ) -> Result<Vec<SettlementRow>, StoreError> {
        operations::fetch_settlements_for_open_item(&mut *self.tx, open_item_id).await
    }

    async fn insert_money_movements(&mut self, rows: &[MoneyMovement]) -> Result<(), StoreError> {
        operations::insert_money_movements(&mut self.tx, rows).await
    }

    async fn money_account_balance(&mut self, id: Uuid) -> Result<(i64, i64), StoreError> {
        operations::money_account_balance(&mut *self.tx, id).await
    }

    async fn money_movements_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<MoneyMovement>, StoreError> {
        operations::fetch_money_movements(&mut *self.tx, operation_id).await
    }

    async fn dependents(&mut self, operation_id: Uuid) -> Result<Vec<Operation>, StoreError> {
        operations::dependents(&mut self.tx, operation_id).await
    }

    async fn open_layers(
        &mut self,
        product_id: Uuid,
        through: NaiveDate,
    ) -> Result<Vec<InventoryLayer>, StoreError> {
        inventory::open_layers(&mut *self.tx, product_id, through).await
    }

    async fn insert_layer(&mut self, layer: &InventoryLayer) -> Result<(), StoreError> {
        inventory::insert_layer(&mut self.tx, layer).await
    }

    async fn layers_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<InventoryLayer>, StoreError> {
        inventory::layers_for_operation(&mut *self.tx, operation_id).await
    }

    async fn layers_by_id(&mut self, ids: &[Uuid]) -> Result<Vec<InventoryLayer>, StoreError> {
        inventory::layers_by_id(&mut self.tx, ids).await
    }

    async fn update_layer(
        &mut self,
        id: Uuid,
        qty_remaining: Quantity,
        cost_remaining: i64,
        active: bool,
    ) -> Result<(), StoreError> {
        inventory::update_layer(&mut self.tx, id, qty_remaining, cost_remaining, active).await
    }

    async fn reprice_layer(
        &mut self,
        id: Uuid,
        cost_in: i64,
        cost_remaining: i64,
    ) -> Result<(), StoreError> {
        inventory::reprice_layer(&mut self.tx, id, cost_in, cost_remaining).await
    }

    async fn insert_consumptions(&mut self, rows: &[Consumption]) -> Result<(), StoreError> {
        inventory::insert_consumptions(&mut self.tx, rows).await
    }

    async fn consumptions_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<Consumption>, StoreError> {
        inventory::consumptions_for_operation(&mut *self.tx, operation_id).await
    }

    async fn later_consumptions(
        &mut self,
        product_id: Uuid,
        date: NaiveDate,
    ) -> Result<Vec<LaterConsumption>, StoreError> {
        inventory::later_consumptions(&mut *self.tx, product_id, date).await
    }

    async fn layer_last_moved(&mut self, layer_id: Uuid) -> Result<Option<NaiveDate>, StoreError> {
        inventory::layer_last_moved(&mut *self.tx, layer_id).await
    }

    async fn cost_corrections(
        &mut self,
        product_id: Uuid,
    ) -> Result<Vec<CostCorrection>, StoreError> {
        inventory::cost_corrections(&mut *self.tx, product_id).await
    }

    async fn serial_items(
        &mut self,
        product_id: Uuid,
        serials: &[String],
    ) -> Result<Vec<SerialItem>, StoreError> {
        inventory::serial_items(&mut self.tx, product_id, serials).await
    }

    async fn lock_serial_items(&mut self, ids: &[Uuid]) -> Result<Vec<SerialItem>, StoreError> {
        inventory::lock_serial_items(&mut self.tx, ids).await
    }

    async fn insert_serial_item(&mut self, item: &SerialItem) -> Result<(), StoreError> {
        inventory::insert_serial_item(&mut self.tx, item).await
    }

    async fn set_serial_status(
        &mut self,
        id: Uuid,
        status: SerialStatus,
        cost: Option<i64>,
    ) -> Result<(), StoreError> {
        inventory::set_serial_status(&mut self.tx, id, status, cost).await
    }

    async fn insert_serial_movements(&mut self, rows: &[SerialMovement]) -> Result<(), StoreError> {
        inventory::insert_serial_movements(&mut self.tx, rows).await
    }

    async fn serial_movements_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<SerialMovement>, StoreError> {
        inventory::serial_movements_for_operation(&mut *self.tx, operation_id).await
    }

    async fn serial_stock_dates(
        &mut self,
        ids: &[Uuid],
    ) -> Result<BTreeMap<Uuid, NaiveDate>, StoreError> {
        inventory::serial_stock_dates(&mut self.tx, ids).await
    }

    async fn insert_cost_adjustments(&mut self, rows: &[CostAdjustment]) -> Result<(), StoreError> {
        inventory::insert_cost_adjustments(&mut self.tx, rows).await
    }

    async fn cost_adjustments_for_operation(
        &mut self,
        operation_id: Uuid,
    ) -> Result<Vec<CostAdjustment>, StoreError> {
        inventory::cost_adjustments_for_operation(&mut *self.tx, operation_id).await
    }

    async fn insert_fixed_asset(&mut self, asset: &FixedAsset) -> Result<(), StoreError> {
        assets::insert_fixed_asset(&mut self.tx, asset).await
    }

    async fn fixed_asset(&mut self, id: Uuid) -> Result<FixedAsset, StoreError> {
        assets::fetch_fixed_asset(&mut *self.tx, id).await
    }

    async fn lock_fixed_assets(&mut self, ids: &[Uuid]) -> Result<Vec<FixedAsset>, StoreError> {
        assets::lock_fixed_assets(&mut self.tx, ids).await
    }

    async fn active_fixed_assets_for_update(&mut self) -> Result<Vec<FixedAsset>, StoreError> {
        assets::lock_active_fixed_assets(&mut self.tx).await
    }

    async fn update_fixed_asset(
        &mut self,
        id: Uuid,
        depreciated_through: Option<NaiveDate>,
        accumulated_base: i64,
        status: AssetStatus,
        disposal_operation_id: Option<Uuid>,
    ) -> Result<(), StoreError> {
        assets::update_fixed_asset(
            &mut self.tx,
            id,
            depreciated_through,
            accumulated_base,
            status,
            disposal_operation_id,
        )
        .await
    }

    async fn journal_entry(&mut self, id: Uuid) -> Result<JournalEntry, StoreError> {
        fetch_journal_entry(&mut self.tx, id).await
    }

    async fn post_journal_entry(&mut self, entry: &JournalEntry) -> Result<(), StoreError> {
        validate_entry(entry)?;
        if let Some(reversed) = entry.reverses {
            // Entries are never deleted, so the answer cannot change before commit.
            let exists = sqlx::query_scalar!(
                r#"SELECT EXISTS (SELECT 1 FROM journal_entries WHERE id = $1) AS "exists!""#,
                reversed
            )
            .fetch_one(&mut *self.tx)
            .await
            .map_err(backend)?;
            if !exists {
                return Err(StoreError::Invalid(REVERSED_ENTRY_NOT_FOUND.to_owned()));
            }
        }
        sqlx::query!(
            "INSERT INTO journal_entries (id, entry_date, memo, reverses_id, created_at)
             VALUES ($1, $2, $3, $4, $5)",
            entry.id,
            entry.date,
            entry.memo,
            entry.reverses,
            now()
        )
        .execute(&mut *self.tx)
        .await
        .map_err(backend)?;
        for (line_no, line) in (0_i32..).zip(&entry.lines) {
            let (account_kind, account_key) = encode_account(&line.account);
            sqlx::query!(
                "INSERT INTO journal_lines
                     (entry_id, line_no, account_kind, account_key, debit, credit, category_id)
                 VALUES ($1, $2, $3, $4, $5, $6, $7)",
                entry.id,
                line_no,
                account_kind,
                account_key,
                line.debit,
                line.credit,
                line.category_id
            )
            .execute(&mut *self.tx)
            .await
            .map_err(backend)?;
        }
        Ok(())
    }
}
