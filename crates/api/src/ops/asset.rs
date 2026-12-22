//! Fixed assets (spec §7.9): buying one, its monthly straight-line depreciation, and disposing of
//! it by sale or write-off.
//!
//! Every asset operation is tied to the asset purchase by `related_id`: each `depreciation`
//! operation and the `asset_disposal`. They are therefore the purchase's dependents, so the
//! purchase can only be cancelled while none of them is active (`409 has_dependents`).

use std::sync::Arc;

use chrono::NaiveDate;
use gridflow_core::{
    AccountRef, AssetCategory, EntryBuilder, Money, SystemAccount, TaxTreatment, depreciation_for,
    months_due,
};
use gridflow_store::{
    AssetStatus, FixedAsset, MoneyMovement, OpenItem, OpenItemKind, OperationDetail, OperationKind,
    OperationLine, Store,
};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::error::ApiError;
use crate::ops::document::{
    Totals, cash_account, check_contact, check_header, due_date, invalid, parse_currency,
    plan_full_settlement,
};
use crate::ops::settlement::write_settlement;
use crate::ops::{Actor, PaymentTerms, Posted, PostingContext, Warning, referenced};
use crate::validate;

/// The highest annual depreciation rate: 100 % a year.
const MAX_RATE_BP: u32 = 10_000;

/// A fixed asset bought on credit or for cash.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetPurchaseRequest {
    /// After the last closed period and not before the opening balance.
    pub date: NaiveDate,
    /// The supplier: an active contact.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contact_id: Option<Uuid>,
    /// The ISO 4217 code of the document currency of `subtotal`.
    #[schema(example = "MXN")]
    pub currency: String,
    /// The exchange rate to the base currency, a decimal string with up to 6 decimals. Required
    /// for a foreign currency, refused for the base currency.
    #[schema(example = "17.500000")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<String>,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    pub payment: PaymentTerms,
    /// 1 to 200 characters after trimming.
    #[schema(example = "Laptop")]
    pub name: String,
    /// `computer`, `furniture`, `machinery`, `vehicle` or `other`.
    #[schema(value_type = String, example = "computer")]
    pub category: AssetCategory,
    /// The cost before tax, in minor units of the document currency; greater than zero. Its
    /// base-currency value is the asset's cost.
    #[schema(example = 2_000_000)]
    pub subtotal: i64,
    /// `{"rate":{"basis_points":1600}}` or `"exempt"`.
    #[schema(value_type = Object)]
    pub tax: TaxTreatment,
    /// The straight-line annual depreciation rate in basis points, from 1 to 10000 (100 %).
    /// Defaults to the category's LISR art. 34 rate: computer 3000, furniture 1000, machinery
    /// 1000, vehicle 2500, other 1000.
    #[schema(example = 3000)]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub annual_rate_bp: Option<u32>,
    /// When the asset starts being used: on or after `date`. Depreciation starts the month after.
    pub in_service_date: NaiveDate,
}

/// What a fixed asset was sold for.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DisposalProceeds {
    /// The active money account the money goes into, in the base currency.
    pub money_account_id: Uuid,
    /// The price before tax, in minor units of the base currency; zero or more.
    #[schema(example = 1_900_000)]
    pub subtotal: i64,
    /// `{"rate":{"basis_points":1600}}` or `"exempt"`.
    #[schema(value_type = Object)]
    pub tax: TaxTreatment,
}

/// A fixed asset taken out of use: sold (with proceeds) or written off (without).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct DisposalRequest {
    /// After the last closed period, on or after the asset purchase, and after the last month
    /// already depreciated.
    pub date: NaiveDate,
    /// Up to 500 characters.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memo: Option<String>,
    /// Left out for a write-off.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proceeds: Option<DisposalProceeds>,
}

/// The rate an asset depreciates at: the request's, which must be 1 to 10000 basis points, or
/// the category's default.
pub(crate) fn annual_rate(
    category: AssetCategory,
    requested: Option<u32>,
) -> Result<u32, ApiError> {
    match requested {
        None => Ok(category.default_rate_bp()),
        Some(rate) if (1..=MAX_RATE_BP).contains(&rate) => Ok(rate),
        Some(_) => invalid("annual_rate_bp must be from 1 to 10000"),
    }
}

/// Records a fixed-asset purchase: validate → begin → contact and money account → compute →
/// record → the asset, the payable and, for cash, its payment → commit.
///
/// The entry debits FixedAssets with the base-currency subtotal, which becomes the asset's cost,
/// and pending input VAT with the tax, and credits Accounts payable with the total.
pub async fn asset_purchase(
    store: &Arc<dyn Store>,
    actor: Actor,
    request: AssetPurchaseRequest,
) -> Result<Posted, ApiError> {
    let memo = check_header(
        "asset purchase",
        request.memo.as_deref(),
        request.date,
        &request.payment,
        1,
    )?;
    let name = validate::name(&request.name)?;
    if request.subtotal <= 0 {
        return invalid("subtotal must be positive");
    }
    let annual_rate_bp = annual_rate(request.category, request.annual_rate_bp)?;
    if request.in_service_date < request.date {
        return invalid("in_service_date must not be before the date");
    }
    let currency = parse_currency(&request.currency)?;

    let mut ctx = PostingContext::begin(store, actor).await?;
    ctx.check_date(request.date)?;
    let rate = ctx.doc_currency(currency, request.rate.as_deref())?;
    check_contact(&mut ctx, request.contact_id).await?;
    let cash_account = cash_account(&mut ctx, &request.payment).await?;

    let amounts = ctx.money_line(Money::new(request.subtotal, currency), request.tax, rate)?;
    if amounts.subtotal_base <= 0 {
        return invalid("subtotal must be worth at least one minor unit of the base currency");
    }
    let Totals {
        total,
        tax_base,
        total_base,
    } = Totals::of(&[amounts])?;
    let mut op = ctx.new_operation(
        OperationKind::AssetPurchase,
        request.date,
        request.contact_id,
        currency,
        rate,
        memo.clone(),
    );
    let asset = FixedAsset {
        id: Uuid::now_v7(),
        operation_id: op.id,
        name: name.clone(),
        category: request.category,
        cost_base: amounts.subtotal_base,
        annual_rate_bp,
        in_service_date: request.in_service_date,
        depreciated_through: None,
        accumulated_base: 0,
        status: AssetStatus::Active,
        disposal_operation_id: None,
    };
    let mut entry = EntryBuilder::new(request.date, memo);
    entry
        .add(
            AccountRef::System(SystemAccount::FixedAssets),
            None,
            amounts.subtotal_base,
        )
        .add(
            AccountRef::System(SystemAccount::VatInputPending),
            None,
            tax_base,
        )
        .add(
            AccountRef::System(SystemAccount::AccountsPayable),
            None,
            -total_base,
        );
    let line = OperationLine {
        operation_id: op.id,
        line_no: 0,
        product_id: None,
        category_id: None,
        fixed_asset_id: Some(asset.id),
        description: name,
        quantity: None,
        unit_price: None,
        subtotal: amounts.subtotal,
        treatment: request.tax,
        tax: amounts.tax,
        total: amounts.total,
        subtotal_base: amounts.subtotal_base,
        tax_base: amounts.tax_base,
        cost_base: 0,
        source: None,
        adjustment_kind: None,
        production_role: None,
    };
    let payable = OpenItem {
        id: Uuid::now_v7(),
        operation_id: op.id,
        kind: OpenItemKind::Payable,
        contact_id: request.contact_id,
        currency,
        due_date: due_date(&request.payment),
        original: total,
        outstanding: total,
        outstanding_base: total_base,
        vat_pending_base: tax_base,
        active: true,
    };
    let payment = plan_full_settlement(
        &mut entry,
        ctx.base(),
        OpenItemKind::Payable,
        &request.payment,
        cash_account.as_ref(),
        rate,
        &payable,
    )?;

    ctx.record(&mut op, std::slice::from_ref(&line), entry)
        .await?;
    ctx.tx.insert_fixed_asset(&asset).await?;
    ctx.tx.insert_open_item(&payable).await?;
    if let Some(pending) = payment {
        write_settlement(&mut ctx, op.id, pending).await?;
    }
    ctx.finish(op.id).await
}

/// Posts the depreciation `asset` still needs through `through`: one `depreciation` operation per
/// month from [`months_due`], dated at that month's end, each with its own entry (+Depreciation,
/// −AccumulatedDepreciation) and one line on the asset, and `related_id` set to the asset
/// purchase. The amount of a month is [`depreciation_for`], so the last month takes only what is
/// left; the first month with nothing left stops the loop, so the book value never goes below
/// zero. Each month posted must be open (`409 period_closed`). `asset` and its stored row are
/// brought up to date. Returns the operations posted, oldest first, as written in this
/// transaction.
///
/// The caller holds the asset's lock ([`StoreTx::lock_fixed_assets`] or
/// [`StoreTx::active_fixed_assets_for_update`]) and, before it, either the asset purchase's
/// operation lock or the settings lock of a period close, because each operation it writes
/// references the purchase. `asset` must be active.
///
/// [`StoreTx::lock_fixed_assets`]: gridflow_store::StoreTx::lock_fixed_assets
/// [`StoreTx::active_fixed_assets_for_update`]: gridflow_store::StoreTx::active_fixed_assets_for_update
pub async fn post_depreciation(
    ctx: &mut PostingContext,
    asset: &mut FixedAsset,
    through: NaiveDate,
) -> Result<Vec<OperationDetail>, ApiError> {
    if asset.status != AssetStatus::Active {
        return Err(ApiError::Backend(
            "post_depreciation: the asset is not active".into(),
        ));
    }
    let base = ctx.base();
    let due = months_due(asset.in_service_date, asset.depreciated_through, through);
    // Closed periods are contiguous: when the first month that needs depreciation is open, every
    // later one is too. Checking it first keeps every check before the first write.
    if let Some(first) = due.first()
        && depreciation_for(
            asset.cost_base,
            asset.accumulated_base,
            asset.annual_rate_bp,
        )? > 0
    {
        ctx.check_date(*first)?;
    }
    let mut posted = Vec::new();
    for month_end in due {
        let amount = depreciation_for(
            asset.cost_base,
            asset.accumulated_base,
            asset.annual_rate_bp,
        )?;
        if amount == 0 {
            break;
        }
        ctx.check_date(month_end)?;
        let memo = format!("Depreciation {}", month_end.format("%Y-%m"));
        let mut op = ctx.new_operation(
            OperationKind::Depreciation,
            month_end,
            None,
            base,
            None,
            memo.clone(),
        );
        op.related_id = Some(asset.operation_id);
        let mut entry = EntryBuilder::new(month_end, memo);
        entry
            .add(
                AccountRef::System(SystemAccount::Depreciation),
                None,
                amount,
            )
            .add(
                AccountRef::System(SystemAccount::AccumulatedDepreciation),
                None,
                -amount,
            );
        let lines = vec![OperationLine {
            operation_id: op.id,
            line_no: 0,
            product_id: None,
            category_id: None,
            fixed_asset_id: Some(asset.id),
            description: asset.name.clone(),
            quantity: None,
            unit_price: None,
            subtotal: amount,
            treatment: TaxTreatment::Exempt,
            tax: 0,
            total: amount,
            subtotal_base: amount,
            tax_base: 0,
            cost_base: 0,
            source: None,
            adjustment_kind: None,
            production_role: None,
        }];
        let entry = ctx.record(&mut op, &lines, entry).await?;
        asset.accumulated_base = asset
            .accumulated_base
            .checked_add(amount)
            .ok_or_else(|| ApiError::from(gridflow_core::CoreError::Overflow))?;
        asset.depreciated_through = Some(month_end);
        posted.push(OperationDetail {
            operation: op,
            lines,
            settlements: Vec::new(),
            movements: Vec::new(),
            entry,
        });
    }
    if !posted.is_empty() {
        ctx.tx
            .update_fixed_asset(
                asset.id,
                asset.depreciated_through,
                asset.accumulated_base,
                asset.status,
                asset.disposal_operation_id,
            )
            .await?;
    }
    Ok(posted)
}

/// A disposal and the depreciation operations it posted first, oldest first.
pub struct Disposal {
    pub detail: OperationDetail,
    pub depreciation_ids: Vec<Uuid>,
    pub warnings: Vec<Warning>,
}

/// Disposes of fixed asset `asset_id`: validate → begin → read the asset, lock its purchase,
/// read the proceeds account, lock the asset → check → post the depreciation due through the day
/// before `date` ([`post_depreciation`]) → record the disposal → its money movement → the asset
/// `disposed` → commit.
///
/// The disposal entry debits AccumulatedDepreciation with what was depreciated and the money
/// account with the proceeds' total, credits FixedAssets with the cost and collected output VAT
/// with the proceeds' tax, and books the difference between the proceeds' subtotal and the book
/// value as a gain (OtherIncome) or a loss (OtherExpenses). Without proceeds the whole book
/// value is a loss.
pub async fn dispose(
    store: &Arc<dyn Store>,
    actor: Actor,
    asset_id: Uuid,
    request: DisposalRequest,
) -> Result<Disposal, ApiError> {
    let memo = validate::memo(request.memo.as_deref())?;
    if request
        .proceeds
        .as_ref()
        .is_some_and(|proceeds| proceeds.subtotal < 0)
    {
        return invalid("proceeds.subtotal must not be negative");
    }

    let mut ctx = PostingContext::begin(store, actor).await?;
    ctx.check_date(request.date)?;
    let found = ctx.tx.fixed_asset(asset_id).await?;
    let purchase = ctx.tx.lock_operation(found.operation_id).await?;
    let account = match &request.proceeds {
        Some(proceeds) => {
            let account = referenced(
                ctx.tx.money_account(proceeds.money_account_id).await,
                "proceeds.money_account_id",
            )?;
            if !account.active {
                return invalid("proceeds.money_account_id must be an active money account");
            }
            if account.currency != ctx.base() {
                return invalid("proceeds.money_account_id must be in the base currency");
            }
            Some(account)
        }
        None => None,
    };
    let mut asset = ctx
        .tx
        .lock_fixed_assets(&[asset_id])
        .await?
        .pop()
        .ok_or_else(|| ApiError::Backend("lock_fixed_assets skipped the asset".into()))?;
    if asset.status != AssetStatus::Active {
        return Err(ApiError::Conflict("asset_not_active"));
    }
    if request.date < purchase.date {
        return invalid("date must not be before the asset purchase");
    }
    if asset
        .depreciated_through
        .is_some_and(|done| request.date <= done)
    {
        return invalid("date must be after the last month depreciated");
    }

    let through = request
        .date
        .pred_opt()
        .ok_or_else(|| ApiError::Validation("date is out of range".into()))?;
    let depreciation = post_depreciation(&mut ctx, &mut asset, through).await?;

    let base = ctx.base();
    let (treatment, subtotal) = match &request.proceeds {
        Some(proceeds) => (proceeds.tax, proceeds.subtotal),
        None => (TaxTreatment::Exempt, 0),
    };
    let amounts = ctx.money_line(Money::new(subtotal, base), treatment, None)?;
    let total_base = amounts.total_base()?;
    let book = asset
        .cost_base
        .checked_sub(asset.accumulated_base)
        .ok_or_else(|| ApiError::from(gridflow_core::CoreError::Overflow))?;
    let gain = amounts
        .subtotal_base
        .checked_sub(book)
        .ok_or_else(|| ApiError::from(gridflow_core::CoreError::Overflow))?;

    let mut op = ctx.new_operation(
        OperationKind::AssetDisposal,
        request.date,
        None,
        base,
        None,
        memo.clone(),
    );
    op.related_id = Some(asset.operation_id);
    let mut entry = EntryBuilder::new(request.date, memo);
    entry.add(
        AccountRef::System(SystemAccount::AccumulatedDepreciation),
        None,
        asset.accumulated_base,
    );
    if let Some(account) = &account {
        entry.add(AccountRef::Money(account.id), None, total_base);
    }
    entry
        .add(
            AccountRef::System(SystemAccount::FixedAssets),
            None,
            -asset.cost_base,
        )
        .add(
            AccountRef::System(SystemAccount::VatOutputCollected),
            None,
            -amounts.tax_base,
        );
    if gain > 0 {
        entry.add(AccountRef::System(SystemAccount::OtherIncome), None, -gain);
    } else {
        entry.add(
            AccountRef::System(SystemAccount::OtherExpenses),
            None,
            -gain,
        );
    }
    let line = OperationLine {
        operation_id: op.id,
        line_no: 0,
        product_id: None,
        category_id: None,
        fixed_asset_id: Some(asset.id),
        description: asset.name.clone(),
        quantity: None,
        unit_price: None,
        subtotal: amounts.subtotal,
        treatment,
        tax: amounts.tax,
        total: amounts.total,
        subtotal_base: amounts.subtotal_base,
        tax_base: amounts.tax_base,
        cost_base: 0,
        source: None,
        adjustment_kind: None,
        production_role: None,
    };

    ctx.record(&mut op, std::slice::from_ref(&line), entry)
        .await?;
    if let Some(account) = &account
        && total_base != 0
    {
        ctx.write_money_movements(&[MoneyMovement {
            id: Uuid::now_v7(),
            operation_id: op.id,
            account_id: account.id,
            amount: amounts.total,
            amount_base: total_base,
        }])
        .await?;
    }
    ctx.tx
        .update_fixed_asset(
            asset.id,
            asset.depreciated_through,
            asset.accumulated_base,
            AssetStatus::Disposed,
            Some(op.id),
        )
        .await?;
    let depreciation_ids: Vec<Uuid> = depreciation
        .iter()
        .map(|detail| detail.operation.id)
        .collect();
    ctx.depreciation_ids.clone_from(&depreciation_ids);
    let (detail, warnings) = ctx.finish(op.id).await?;
    Ok(Disposal {
        detail,
        depreciation_ids,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_defaults_to_the_category_and_is_bounded() {
        assert_eq!(annual_rate(AssetCategory::Computer, None).unwrap(), 3000);
        assert_eq!(annual_rate(AssetCategory::Vehicle, None).unwrap(), 2500);
        assert_eq!(annual_rate(AssetCategory::Computer, Some(1)).unwrap(), 1);
        assert_eq!(
            annual_rate(AssetCategory::Computer, Some(10_000)).unwrap(),
            10_000
        );
        for rate in [0, 10_001, u32::MAX] {
            assert!(matches!(
                annual_rate(AssetCategory::Other, Some(rate)),
                Err(ApiError::Validation(_))
            ));
        }
    }
}
