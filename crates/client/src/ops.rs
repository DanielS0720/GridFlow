//! Recording, reading and cancelling operations, open items and suggested exchange rates.

use gridflow_api::ops::adjustment::AdjustmentRequest;
use gridflow_api::ops::asset::{AssetPurchaseRequest, DisposalRequest};
use gridflow_api::ops::cancel::CancelRequest;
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
use reqwest::Method;
use serde::Serialize;
use uuid::Uuid;

use crate::{ApiClient, ClientError};

impl ApiClient {
    /// Posts an operation to `path` and returns it as recorded, with its warnings.
    async fn post_operation<B: Serialize + ?Sized>(
        &self,
        path: &str,
        request: &B,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.send_json(Method::POST, path, request).await
    }

    /// `POST /purchases`: records a purchase of goods for stock.
    pub async fn purchase(
        &self,
        request: &PurchaseRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("purchases", request).await
    }

    /// `POST /sales`: records a sale.
    pub async fn sale(
        &self,
        request: &SaleRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("sales", request).await
    }

    /// `POST /customer-returns`: records goods a customer gave back.
    pub async fn customer_return(
        &self,
        request: &CustomerReturnRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("customer-returns", request).await
    }

    /// `POST /supplier-returns`: records goods given back to a supplier.
    pub async fn supplier_return(
        &self,
        request: &SupplierReturnRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("supplier-returns", request).await
    }

    /// `POST /sale-discounts`: records a discount given on a sale.
    pub async fn sale_discount(
        &self,
        request: &DiscountRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("sale-discounts", request).await
    }

    /// `POST /purchase-discounts`: records a discount received on a purchase.
    pub async fn purchase_discount(
        &self,
        request: &DiscountRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("purchase-discounts", request).await
    }

    /// `POST /expenses`: records an expense.
    pub async fn expense(
        &self,
        request: &ExpenseRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("expenses", request).await
    }

    /// `POST /inventory-adjustments`: records a stock count difference.
    pub async fn inventory_adjustment(
        &self,
        request: &AdjustmentRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("inventory-adjustments", request).await
    }

    /// `POST /fixed-assets`: records the purchase of a fixed asset.
    pub async fn fixed_asset(
        &self,
        request: &AssetPurchaseRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("fixed-assets", request).await
    }

    /// `POST /collections`: records money received for receivables.
    pub async fn collection(
        &self,
        request: &SettlementRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("collections", request).await
    }

    /// `POST /payments`: records money paid for payables.
    pub async fn payment(
        &self,
        request: &SettlementRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("payments", request).await
    }

    /// `POST /transfers`: records money moved between two money accounts.
    pub async fn transfer(
        &self,
        request: &TransferRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("transfers", request).await
    }

    /// `POST /owner-contributions`: records money the owner put into the business.
    pub async fn owner_contribution(
        &self,
        request: &OwnerMovementRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("owner-contributions", request).await
    }

    /// `POST /owner-withdrawals`: records money the owner took out of the business.
    pub async fn owner_withdrawal(
        &self,
        request: &OwnerMovementRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("owner-withdrawals", request).await
    }

    /// `POST /opening`: records the opening balance.
    pub async fn opening(
        &self,
        request: &OpeningRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("opening", request).await
    }

    /// `POST /production-orders`: records raw materials turned into finished goods.
    pub async fn production(
        &self,
        request: &ProductionRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation("production-orders", request).await
    }

    /// `POST /operations/{id}/cancel`: cancels an operation with a reversing one.
    pub async fn cancel_operation(
        &self,
        id: Uuid,
        request: &CancelRequest,
    ) -> Result<PostedOperationResponse, ClientError> {
        self.post_operation(&format!("operations/{id}/cancel"), request)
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
        request: &DisposalRequest,
    ) -> Result<DisposalResponse, ClientError> {
        self.send_json(
            Method::POST,
            &format!("fixed-assets/{id}/disposal"),
            request,
        )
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
