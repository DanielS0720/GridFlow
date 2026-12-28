//! Cancelling an operation (spec §7.7). Records are never edited or deleted: a cancellation is
//! its own operation whose entry reverses the original's ([`JournalEntry::reversal`]), and the
//! effects the original had on stock, open items and money accounts are undone from the rows it
//! wrote, whatever its kind:
//!
//! - layers it created must be untouched and become inactive; serial units it brought in must be
//!   in stock and become `cancelled` (a customer return's go back to `sold`);
//! - what it took from layers goes back on them; serial units it took out are back in stock,
//!   unless a unit returned to the supplier or written off would then share its serial number
//!   with another live unit (`409 serial_taken`: the serial was bought or counted in again).
//!   They are available again from the date of the cancellation, not from the date of the
//!   original: see [`Reserved`] and [`gridflow_store::StoreTx::serial_stock_dates`];
//! - for the same reason, a cancellation that takes goods out of stock is refused when it posts
//!   before the date on which another cancellation brought some of them back
//!   (`409 insufficient_stock_at_date`, `409 serial_unavailable_at_date`): until that date they
//!   were not there to take out;
//! - cost it took off layers or serial units (a purchase discount) is added back, while they are
//!   untouched or in stock. It cannot post before the last day those goods moved
//!   (`409 insufficient_stock_at_date`, `409 serial_unavailable_at_date`), or that cost would be
//!   added on days without goods;
//! - a cost correction is undone while its goods are exactly as it left them: the same quantity
//!   and cost, and no later correction still active (`409 layer_consumed`). It cannot post before
//!   the last day those goods moved or changed cost (`409 insufficient_stock_at_date`,
//!   `409 serial_unavailable_at_date`), nor can the cancellation of an opening, a
//!   purchase or a customer return, which take out goods whose cost can change;
//! - its own open items become inactive with nothing outstanding; what it settled of other open
//!   items (collections, payments, returns, discounts) is added back as stored;
//! - its money movements get negated copies under the cancellation, so balances stay sums;
//! - an asset purchase needs its asset active and never depreciated, and the asset becomes
//!   `cancelled`; an asset disposal makes its asset `active` again, keeping the depreciation
//!   posted before it (those `depreciation` operations stay: they cannot be cancelled). The
//!   depreciation and the disposal of an asset have the purchase as `related_id`, so while any
//!   of them is active the purchase has dependents. An opening's assets follow the purchase
//!   rule: the opening is their `related_id`, they must be active and depreciated only as
//!   loaded, and they become `cancelled`.
//!
//! Every check runs before anything is written, so an error leaves the store unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{CoreError, depreciation_for, months_due};
use gridflow_store::{
    AssetStatus, CostTarget, Direction, InventoryLayer, MoneyMovement, OpenItem, Operation,
    OperationKind, OperationLine, OperationStatus, Product, SerialItem, SerialStatus, Store,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::opening::month_end;
use crate::ops::stock::{CostChanges, Reserved, check_arrival, none_at_date};
use crate::ops::{Actor, Posted, PostingContext};
use crate::validate;

/// A cancellation of an operation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CancelRequest {
    /// The date the reversal posts on when the operation's own date is in a closed period: after
    /// the last closed period and not before the opening balance. When the operation's date is
    /// still open the reversal posts on that date and this one is not used.
    pub date: NaiveDate,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
}

fn consumed<T>() -> Result<T, ApiError> {
    Err(ApiError::Conflict("layer_consumed"))
}

fn overflow() -> ApiError {
    CoreError::Overflow.into()
}

fn add(a: i64, b: i64) -> Result<i64, ApiError> {
    a.checked_add(b).ok_or_else(overflow)
}

/// Whether a layer still holds exactly what came in: nothing was taken from it.
fn untouched(layer: &InventoryLayer) -> bool {
    layer.active && layer.qty_remaining == layer.qty_in && layer.cost_remaining == layer.cost_in
}

/// The kinds that cannot be cancelled: a cancellation itself and depreciation, which follows
/// from the asset and the calendar rather than from a document.
fn cancellable(kind: OperationKind) -> bool {
    !matches!(
        kind,
        OperationKind::Cancellation | OperationKind::Depreciation
    )
}

/// The name of product `id`, one of the locked `products`.
fn name_of(products: &[Product], id: Uuid) -> Result<&str, ApiError> {
    products
        .iter()
        .find(|product| product.id == id)
        .map(|product| product.name.as_str())
        .ok_or_else(|| ApiError::Backend("lock_products skipped a product".into()))
}

/// Whether `layer` holds exactly what a cost correction with these `lines` left in it. Each line
/// names the opening line its layer came from, and keeps the quantity and cost it left.
fn as_corrected(layer: &InventoryLayer, lines: &[OperationLine]) -> bool {
    let source = Some((layer.operation_id, layer.line_no));
    layer.active
        && lines.iter().any(|line| {
            line.source == source
                && line.quantity == Some(layer.qty_remaining)
                && line.cost_base == layer.cost_remaining
        })
}

/// A fixed asset's stored state: depreciated through, accumulated, status, disposal.
type AssetState = (Option<NaiveDate>, i64, AssetStatus, Option<Uuid>);

/// The status a serial unit that `kind` took out of stock has while that operation counts.
fn status_after_out(kind: OperationKind) -> Result<SerialStatus, ApiError> {
    match kind {
        OperationKind::Sale => Ok(SerialStatus::Sold),
        OperationKind::InventoryAdjustment => Ok(SerialStatus::WrittenOff),
        OperationKind::SupplierReturn => Ok(SerialStatus::Returned),
        _ => Err(ApiError::Backend(format!(
            "a {} that took serial units out",
            kind.key()
        ))),
    }
}

/// The reversal posts on the original's date while it is open, otherwise on `requested`, which
/// must then be open (`409 period_closed`) and not before the opening balance (`422`).
fn posting_date(
    ctx: &PostingContext,
    original: &Operation,
    requested: NaiveDate,
) -> Result<NaiveDate, ApiError> {
    let closed = ctx
        .settings
        .closed_through
        .is_some_and(|closed| original.date <= closed);
    let date = if closed { requested } else { original.date };
    ctx.check_date(date)?;
    Ok(date)
}

/// Cancels operation `id`: validate → begin → lock the operation and the document it reduces →
/// check its status, kind and dependents → lock its products, serial units, open items and fixed
/// assets, reading every mutable row a rule checks only after the lock that guards it → check
/// every rule → post the reversal and record the cancellation → undo the rows →
/// mark the original `cancelled` → commit.
pub async fn cancel(
    store: &Arc<dyn Store>,
    actor: Actor,
    id: Uuid,
    request: CancelRequest,
) -> Result<Posted, ApiError> {
    let memo = validate::memo(request.memo.as_deref())?;

    let mut ctx = PostingContext::begin(store, actor).await?;
    let target = ctx.tx.lock_operation(id).await?;
    if target.status != OperationStatus::Active {
        return Err(ApiError::Conflict("already_cancelled"));
    }
    if !cancellable(target.kind) {
        return Err(ApiError::Conflict("not_cancellable"));
    }
    if !ctx.tx.dependents(id).await?.is_empty() {
        return Err(ApiError::Conflict("has_dependents"));
    }
    let date = posting_date(&ctx, &target, request.date)?;
    if let Some(related) = target.related_id {
        ctx.tx.lock_operation(related).await?;
    }

    let lines = ctx.tx.operation_lines(id).await?;
    let created = ctx.tx.layers_for_operation(id).await?;
    let consumptions = ctx.tx.consumptions_for_operation(id).await?;
    let movements = ctx.tx.serial_movements_for_operation(id).await?;
    let adjustments = ctx.tx.cost_adjustments_for_operation(id).await?;
    let products: Vec<Uuid> = lines
        .iter()
        .filter_map(|line| line.product_id)
        .chain(created.iter().map(|layer| layer.product_id))
        .collect();
    let products = if products.is_empty() {
        Vec::new()
    } else {
        ctx.tx.lock_products(&products).await?
    };
    // Read the created layers again now that their products are locked: a sale, adjustment or
    // supplier return that took from one of them may have committed while this waited for the
    // lock, and the copy read before it would still look untouched. A layer's product never
    // changes, so the products locked above are still the right ones.
    let created = ctx.tx.layers_for_operation(id).await?;
    let layer_ids: Vec<Uuid> = consumptions
        .iter()
        .map(|row| row.layer_id)
        .chain(adjustments.iter().filter_map(|row| match row.target {
            CostTarget::Layer(id) => Some(id),
            CostTarget::SerialItem(_) => None,
        }))
        .collect();
    let mut layers: BTreeMap<Uuid, InventoryLayer> = ctx
        .tx
        .layers_by_id(&layer_ids)
        .await?
        .into_iter()
        .map(|layer| (layer.id, layer))
        .collect();
    let unit_ids: Vec<Uuid> = movements
        .iter()
        .map(|row| row.serial_item_id)
        .chain(adjustments.iter().filter_map(|row| match row.target {
            CostTarget::SerialItem(id) => Some(id),
            CostTarget::Layer(_) => None,
        }))
        .collect();
    let mut units: BTreeMap<Uuid, SerialItem> = ctx
        .tx
        .lock_serial_items(&unit_ids)
        .await?
        .into_iter()
        .map(|unit| (unit.id, unit))
        .collect();
    // A unit returned to the supplier or written off has let go of its serial number, and the
    // number may belong to a new unit since. Bringing the old one back into stock then would
    // give two live units the same serial. The products are locked, so what `serial_items` reads
    // is what stays until the commit; this runs before any write and in the lock order, before
    // the open items.
    for movement in &movements {
        let Some(unit) = units.get(&movement.serial_item_id) else {
            continue;
        };
        if movement.direction != Direction::Out
            || !matches!(
                unit.status,
                SerialStatus::Returned | SerialStatus::WrittenOff
            )
        {
            continue;
        }
        let holders = ctx
            .tx
            .serial_items(unit.product_id, std::slice::from_ref(&unit.serial))
            .await?;
        if holders
            .iter()
            .any(|holder| holder.id != unit.id && holder.status.is_live())
        {
            return Err(ApiError::Conflict("serial_taken"));
        }
    }
    let own = ctx.tx.open_items_for_operation(id).await?;
    let settlements = ctx.tx.settlements_for_operation(id).await?;
    let item_ids: Vec<Uuid> = own
        .iter()
        .map(|item| item.id)
        .chain(settlements.iter().map(|row| row.open_item_id))
        .collect();
    let mut items: BTreeMap<Uuid, OpenItem> = ctx
        .tx
        .lock_open_items(&item_ids)
        .await?
        .into_iter()
        .map(|item| (item.id, item))
        .collect();
    // Read again now that the open items are locked: a payment or collection of one of them that
    // committed meanwhile is a dependent too.
    if !ctx.tx.dependents(id).await?.is_empty() {
        return Err(ApiError::Conflict("has_dependents"));
    }
    let asset_ids: Vec<Uuid> = match target.kind {
        OperationKind::AssetPurchase | OperationKind::AssetDisposal | OperationKind::Opening => {
            lines
                .iter()
                .filter_map(|line| line.fixed_asset_id)
                .collect()
        }
        _ => Vec::new(),
    };
    let assets = if asset_ids.is_empty() {
        Vec::new()
    } else {
        ctx.tx.lock_fixed_assets(&asset_ids).await?
    };
    let money = ctx.tx.money_movements_for_operation(id).await?;
    let original = ctx.tx.journal_entry(target.journal_entry_id).await?;

    if matches!(
        target.kind,
        OperationKind::AssetPurchase | OperationKind::AssetDisposal
    ) && assets.is_empty()
    {
        return Err(ApiError::Backend(format!(
            "an {} without a fixed asset",
            target.kind.key()
        )));
    }
    let mut asset_states: BTreeMap<Uuid, AssetState> = BTreeMap::new();
    for asset in &assets {
        let state = if target.kind == OperationKind::Opening {
            // Its assets' depreciation and disposal are dependents, refused above; this guards
            // the asset's own state as well: still active and depreciated only as loaded.
            if asset.status != AssetStatus::Active
                || asset.depreciated_through != Some(month_end(target.date)?)
            {
                return Err(ApiError::Conflict("has_dependents"));
            }
            (
                asset.depreciated_through,
                asset.accumulated_base,
                AssetStatus::Cancelled,
                None,
            )
        } else if target.kind == OperationKind::AssetPurchase {
            // Its depreciation and disposal are dependents, refused above; this guards the
            // asset's own state as well.
            if asset.status != AssetStatus::Active
                || asset.accumulated_base != 0
                || asset.depreciated_through.is_some()
            {
                return Err(ApiError::Conflict("has_dependents"));
            }
            (None, 0, AssetStatus::Cancelled, None)
        } else {
            if asset.status != AssetStatus::Disposed || asset.disposal_operation_id != Some(id) {
                return Err(ApiError::Backend(
                    "the asset of a disposal is not disposed by it".into(),
                ));
            }
            // Back in use, the asset would owe depreciation for months already closed, which no
            // later operation could post.
            if let Some(closed) = ctx.settings.closed_through
                && !months_due(asset.in_service_date, asset.depreciated_through, closed).is_empty()
                && depreciation_for(
                    asset.cost_base,
                    asset.accumulated_base,
                    asset.annual_rate_bp,
                )? > 0
            {
                return Err(ApiError::Conflict("period_closed"));
            }
            (
                asset.depreciated_through,
                asset.accumulated_base,
                AssetStatus::Active,
                None,
            )
        };
        asset_states.insert(asset.id, state);
    }

    for layer in &created {
        if !untouched(layer) {
            return consumed();
        }
    }
    let layered: BTreeSet<Uuid> = created.iter().map(|layer| layer.product_id).collect();
    let reserved = Reserved::read(&mut ctx, &layered, date).await?;
    for layer in &created {
        let available = reserved.free(layer)?.qty_remaining;
        if available == layer.qty_remaining {
            continue;
        }
        return Err(ApiError::InsufficientStockAtDate {
            product: name_of(&products, layer.product_id)?.to_owned(),
            date,
            available,
            cost_changed_on: reserved.cost_changed_on([layer]),
        });
    }
    // Only the goods of an opening or a purchase change cost, and only those two or a customer
    // return bring them in. `reserved` already withholds the layers.
    let cost_changes = match target.kind {
        OperationKind::Opening
        | OperationKind::Purchase
        | OperationKind::CustomerReturn
        | OperationKind::CostCorrection => {
            let ids: Vec<Uuid> = products.iter().map(|product| product.id).collect();
            CostChanges::read(&mut ctx, &ids, Some(id)).await?
        }
        _ => CostChanges::default(),
    };
    let looked_at: Vec<Uuid> = movements
        .iter()
        .filter(|movement| movement.direction == Direction::In)
        .map(|movement| movement.serial_item_id)
        .chain(adjustments.iter().filter_map(|row| match row.target {
            CostTarget::SerialItem(id) => Some(id),
            CostTarget::Layer(_) => None,
        }))
        .collect();
    let arrivals = ctx.tx.serial_stock_dates(&looked_at).await?;
    let mut unit_status: BTreeMap<Uuid, SerialStatus> = BTreeMap::new();
    for movement in &movements {
        let unit = units
            .get(&movement.serial_item_id)
            .ok_or_else(|| ApiError::Backend("lock_serial_items skipped a unit".into()))?;
        let status = match movement.direction {
            Direction::In => {
                // A unit that costs something else than what came in was corrected since: its
                // whole cost could not leave with it.
                if unit.status != SerialStatus::InStock || unit.cost != movement.cost {
                    return consumed();
                }
                check_arrival(&arrivals, unit, date)?;
                let name = name_of(&products, unit.product_id)?;
                cost_changes.check(
                    CostTarget::SerialItem(unit.id),
                    name,
                    Some(&unit.serial),
                    date,
                )?;
                if target.kind == OperationKind::CustomerReturn {
                    SerialStatus::Sold
                } else {
                    SerialStatus::Cancelled
                }
            }
            Direction::Out => {
                if unit.status != status_after_out(target.kind)? {
                    return Err(ApiError::Backend(
                        "a serial unit taken out has moved since".into(),
                    ));
                }
                SerialStatus::InStock
            }
        };
        unit_status.insert(unit.id, status);
    }
    let mut repriced: BTreeSet<Uuid> = BTreeSet::new();
    let mut recosted: BTreeSet<Uuid> = BTreeSet::new();
    let correction = target.kind == OperationKind::CostCorrection;
    for adjustment in &adjustments {
        // Discounts add up in any order, but a later correction set the whole cost anew.
        if correction && cost_changes.changed_since(adjustment.target, id) {
            return consumed();
        }
        match adjustment.target {
            CostTarget::Layer(layer_id) => {
                let layer = layers
                    .get_mut(&layer_id)
                    .ok_or_else(|| ApiError::Backend("layers_by_id skipped a layer".into()))?;
                let as_left = if correction {
                    as_corrected(layer, &lines)
                } else {
                    untouched(layer)
                };
                if !as_left {
                    return consumed();
                }
                let name = name_of(&products, layer.product_id)?;
                if ctx.tx.layer_last_moved(layer_id).await? > Some(date) {
                    return Err(none_at_date(name, date));
                }
                if correction {
                    cost_changes.check(adjustment.target, name, None, date)?;
                }
                layer.cost_in = add(layer.cost_in, adjustment.amount)?;
                layer.cost_remaining = add(layer.cost_remaining, adjustment.amount)?;
                repriced.insert(layer_id);
            }
            CostTarget::SerialItem(unit_id) => {
                let unit = units
                    .get_mut(&unit_id)
                    .ok_or_else(|| ApiError::Backend("lock_serial_items skipped a unit".into()))?;
                if unit.status != SerialStatus::InStock {
                    return consumed();
                }
                check_arrival(&arrivals, unit, date)?;
                if correction {
                    let name = name_of(&products, unit.product_id)?;
                    cost_changes.check(adjustment.target, name, Some(&unit.serial), date)?;
                }
                unit.cost = add(unit.cost, adjustment.amount)?;
                recosted.insert(unit_id);
            }
        }
    }
    let mut restored: BTreeSet<Uuid> = BTreeSet::new();
    for consumption in &consumptions {
        let layer = layers
            .get_mut(&consumption.layer_id)
            .ok_or_else(|| ApiError::Backend("layers_by_id skipped a layer".into()))?;
        layer.qty_remaining = layer.qty_remaining.checked_add(consumption.quantity)?;
        layer.cost_remaining = add(layer.cost_remaining, consumption.cost)?;
        if layer.qty_remaining > layer.qty_in {
            return Err(ApiError::Backend(
                "a layer would hold more than came in".into(),
            ));
        }
        restored.insert(layer.id);
    }
    let mut reopened: BTreeSet<Uuid> = BTreeSet::new();
    for row in &settlements {
        let item = items
            .get_mut(&row.open_item_id)
            .ok_or_else(|| ApiError::Backend("lock_open_items skipped an open item".into()))?;
        if item.operation_id == id {
            continue;
        }
        item.outstanding = add(item.outstanding, row.amount)?;
        item.outstanding_base = add(item.outstanding_base, row.carrying_base)?;
        item.vat_pending_base = add(item.vat_pending_base, row.vat_base)?;
        item.active = true;
        if item.outstanding > item.original {
            return Err(ApiError::Backend(
                "an open item would owe more than its original amount".into(),
            ));
        }
        reopened.insert(item.id);
    }
    for item in &own {
        let item = items
            .get_mut(&item.id)
            .ok_or_else(|| ApiError::Backend("lock_open_items skipped an open item".into()))?;
        item.outstanding = 0;
        item.outstanding_base = 0;
        item.vat_pending_base = 0;
        item.active = false;
        reopened.insert(item.id);
    }
    let reversal = original.reversal(date);

    let mut op = ctx.new_operation(
        OperationKind::Cancellation,
        date,
        target.contact_id,
        target.currency,
        target.rate,
        memo,
    );
    op.cancels_id = Some(id);
    op.journal_entry_id = reversal.id;
    ctx.tx.post_journal_entry(&reversal).await?;
    ctx.tx.insert_operation(&op).await?;

    let mut created = created;
    created.sort_by_key(|layer| layer.id);
    for layer in &created {
        ctx.tx
            .update_layer(layer.id, layer.qty_remaining, layer.cost_remaining, false)
            .await?;
    }
    for (layer_id, layer) in &layers {
        if repriced.contains(layer_id) {
            ctx.tx
                .reprice_layer(layer.id, layer.cost_in, layer.cost_remaining)
                .await?;
        }
        if restored.contains(layer_id) {
            ctx.tx
                .update_layer(
                    layer.id,
                    layer.qty_remaining,
                    layer.cost_remaining,
                    layer.active,
                )
                .await?;
        }
    }
    for (unit_id, unit) in &units {
        let status = unit_status.get(unit_id).copied();
        let cost = recosted.contains(unit_id).then_some(unit.cost);
        if status.is_some() || cost.is_some() {
            ctx.tx
                .set_serial_status(unit.id, status.unwrap_or(unit.status), cost)
                .await?;
        }
    }
    for item_id in &reopened {
        let item = &items[item_id];
        ctx.tx
            .update_open_item(
                item.id,
                item.outstanding,
                item.outstanding_base,
                item.vat_pending_base,
                item.active,
            )
            .await?;
    }
    let negated: Vec<MoneyMovement> = money
        .iter()
        .map(|row| {
            Ok(MoneyMovement {
                id: Uuid::now_v7(),
                operation_id: op.id,
                account_id: row.account_id,
                amount: row.amount.checked_neg().ok_or_else(overflow)?,
                amount_base: row.amount_base.checked_neg().ok_or_else(overflow)?,
            })
        })
        .collect::<Result<_, ApiError>>()?;
    if !negated.is_empty() {
        ctx.write_money_movements(&negated).await?;
    }
    for (asset_id, (through, accumulated, status, disposal)) in &asset_states {
        ctx.tx
            .update_fixed_asset(*asset_id, *through, *accumulated, *status, *disposal)
            .await?;
    }
    ctx.tx
        .set_operation_status(id, OperationStatus::Cancelled)
        .await?;
    ctx.finish(op.id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_documents_and_movements_can_be_cancelled() {
        let refused: Vec<&str> = OperationKind::ALL
            .iter()
            .filter(|kind| !cancellable(**kind))
            .map(OperationKind::key)
            .collect();
        assert_eq!(refused, ["depreciation", "cancellation"]);
    }

    #[test]
    fn only_kinds_that_take_units_out_have_a_status_to_undo() {
        assert_eq!(
            status_after_out(OperationKind::Sale).unwrap(),
            SerialStatus::Sold
        );
        assert_eq!(
            status_after_out(OperationKind::InventoryAdjustment).unwrap(),
            SerialStatus::WrittenOff
        );
        assert_eq!(
            status_after_out(OperationKind::SupplierReturn).unwrap(),
            SerialStatus::Returned
        );
        assert!(matches!(
            status_after_out(OperationKind::Purchase),
            Err(ApiError::Backend(_))
        ));
    }
}
