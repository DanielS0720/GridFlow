//! Recording, reading and cancelling operations, open items and suggested exchange rates.

use gridflow_api::ops::adjustment::AdjustmentRequest;
use gridflow_api::ops::asset::{AssetPurchaseRequest, DisposalRequest};
use gridflow_api::ops::cancel::CancelRequest;
use gridflow_api::ops::cost_correction::CostCorrectionRequest;
use gridflow_api::ops::discount::DiscountRequest;
use gridflow_api::ops::expense::ExpenseRequest;
use gridflow_api::ops::money::{OwnerMovementRequest, TransferRequest};
use gridflow_api::ops::opening::OpeningRequest;
use gridflow_api::ops::production::ProductionRequest;
use gridflow_api::ops::purchase::PurchaseRequest;
use gridflow_api::ops::returns::{CustomerReturnRequest, SupplierReturnRequest};
use gridflow_api::ops::sale::SaleRequest;
use gridflow_api::ops::settlement::SettlementRequest;
use gridflow_api::routes::exchange_rates::{SuggestedRateQuery, SuggestedRateResponse};
use gridflow_api::routes::fixed_assets::{DisposalResponse, FixedAssetsResponse};
use gridflow_api::routes::open_items::{OpenItemsQuery, OpenItemsResponse};
use gridflow_api::routes::operations::{OperationResponse, OperationsQuery, OperationsResponse};
use gridflow_api::routes::purchases::PostedOperationResponse;
use serde::Serialize;
use uuid::Uuid;

use crate::{ApiClient, ClientError};

/// Every method that records one operation takes an idempotency `key` chosen by the caller: the
/// same request sent again with the same key returns the operation already recorded instead of
/// recording another. Keep the key while it is not known whether the operation was recorded.
impl ApiClient {
    /// Posts an operation to `path` with its idempotency `key` and returns it as recorded, with
    /// its warnings.
    async fn post_operation<B: Serialize + ?Sized>(
        &self,
        path: &str,
        key: Uuid,
        request: &B,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.record_json(path, key, request).await
    }

    /// `POST /purchases`: records a purchase of goods for stock.
    pub async fn purchase(
        &self,
        key: Uuid,
        request: &PurchaseRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("purchases", key, request).await
    }

    /// `POST /sales`: records a sale.
    pub async fn sale(
        &self,
        key: Uuid,
        request: &SaleRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("sales", key, request).await
    }

    /// `POST /customer-returns`: records goods a customer gave back.
    pub async fn customer_return(
        &self,
        key: Uuid,
        request: &CustomerReturnRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("customer-returns", key, request).await
    }

    /// `POST /supplier-returns`: records goods given back to a supplier.
    pub async fn supplier_return(
        &self,
        key: Uuid,
        request: &SupplierReturnRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("supplier-returns", key, request).await
    }

    /// `POST /sale-discounts`: records a discount given on a sale.
    pub async fn sale_discount(
        &self,
        key: Uuid,
        request: &DiscountRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("sale-discounts", key, request).await
    }

    /// `POST /purchase-discounts`: records a discount received on a purchase.
    pub async fn purchase_discount(
        &self,
        key: Uuid,
        request: &DiscountRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("purchase-discounts", key, request)
            .await
    }

    /// `POST /expenses`: records an expense.
    pub async fn expense(
        &self,
        key: Uuid,
        request: &ExpenseRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("expenses", key, request).await
    }

    /// `POST /inventory-adjustments`: records a stock count difference.
    pub async fn inventory_adjustment(
        &self,
        key: Uuid,
        request: &AdjustmentRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("inventory-adjustments", key, request)
            .await
    }

    /// `POST /fixed-assets`: records the purchase of a fixed asset.
    pub async fn fixed_asset(
        &self,
        key: Uuid,
        request: &AssetPurchaseRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("fixed-assets", key, request).await
    }

    /// `POST /collections`: records money received for receivables.
    pub async fn collection(
        &self,
        key: Uuid,
        request: &SettlementRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("collections", key, request).await
    }

    /// `POST /payments`: records money paid for payables.
    pub async fn payment(
        &self,
        key: Uuid,
        request: &SettlementRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("payments", key, request).await
    }

    /// `POST /transfers`: records money moved between two money accounts.
    pub async fn transfer(
        &self,
        key: Uuid,
        request: &TransferRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("transfers", key, request).await
    }

    /// `POST /owner-contributions`: records money the owner put into the business.
    pub async fn owner_contribution(
        &self,
        key: Uuid,
        request: &OwnerMovementRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("owner-contributions", key, request)
            .await
    }

    /// `POST /owner-withdrawals`: records money the owner took out of the business.
    pub async fn owner_withdrawal(
        &self,
        key: Uuid,
        request: &OwnerMovementRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("owner-withdrawals", key, request).await
    }

    /// `POST /opening`: records the opening balance.
    pub async fn opening(
        &self,
        key: Uuid,
        request: &OpeningRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("opening", key, request).await
    }

    /// `POST /opening/cost-corrections`: records the right cost of what is left of opening lines.
    pub async fn correct_opening_cost(
        &self,
        key: Uuid,
        request: &CostCorrectionRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("opening/cost-corrections", key, request)
            .await
    }

    /// `POST /production-orders`: records raw materials turned into finished goods.
    pub async fn production(
        &self,
        key: Uuid,
        request: &ProductionRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("production-orders", key, request).await
    }

    /// `POST /operations/{id}/cancel`: cancels an operation with a reversing one.
    pub async fn cancel_operation(
        &self,
        id: Uuid,
        key: Uuid,
        request: &CancelRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation(&format!("operations/{id}/cancel"), key, request)
            .await
    }

    /// `GET /fixed-assets`: every fixed asset.
    pub async fn fixed_assets(&self) -> Result<FixedAssetsResponse, ClientError> {
        self.get("fixed-assets").await
    }

    /// `POST /fixed-assets/{id}/disposal`: records the sale or write-off of a fixed asset.
    pub async fn dispose_fixed_asset(
        &self,
        id: Uuid,
        key: Uuid,
        request: &DisposalRequest,
    ) -> Result<DisposalResponse, ClientError> {
        self.record_json(&format!("fixed-assets/{id}/disposal"), key, request)
            .await
    }

    /// `GET /operations`: one page of operations, newest first.
    pub async fn operations(
        &self,
        query: &OperationsQuery,
    ) -> Result<OperationsResponse, ClientError> {
        self.get_with("operations", query).await
    }

    /// `GET /operations/{id}`: one operation with everything it wrote.
    pub async fn operation(&self, id: Uuid) -> Result<OperationResponse, ClientError> {
        self.get(&format!("operations/{id}")).await
    }

    /// `GET /open-items`: receivables or payables.
    pub async fn open_items(
        &self,
        query: &OpenItemsQuery,
    ) -> Result<OpenItemsResponse, ClientError> {
        self.get_with("open-items", query).await
    }

    /// `GET /exchange-rates/suggested`: a suggested exchange rate for a currency and day.
    pub async fn suggested_rate(
        &self,
        query: &SuggestedRateQuery,
    ) -> Result<SuggestedRateResponse, ClientError> {
        self.get_with("exchange-rates/suggested", query).await
    }
}
