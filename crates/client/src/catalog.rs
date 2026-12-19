//! Categories, contacts, money accounts and products.

use gridflow_api::routes::categories::{
    CategoriesResponse, CategoryResponse, CreateCategoryRequest, UpdateCategoryRequest,
};
use gridflow_api::routes::contacts::{
    ContactResponse, ContactsResponse, CreateContactRequest, UpdateContactRequest,
};
use gridflow_api::routes::money_accounts::{
    CreateMoneyAccountRequest, MoneyAccountResponse, MoneyAccountsResponse,
    UpdateMoneyAccountRequest,
};
use gridflow_api::routes::products::{
    CreateProductRequest, ProductResponse, ProductsResponse, SerialsQuery, SerialsResponse,
    UpdateProductRequest,
};
use reqwest::Method;
use uuid::Uuid;

use crate::{ApiClient, ClientError};

impl ApiClient {
    /// `GET /categories`: every category.
    pub async fn categories(&self) -> Result<CategoriesResponse, ClientError> {
        self.get("categories").await
    }

    /// `POST /categories`: adds a category.
    pub async fn create_category(
        &self,
        request: &CreateCategoryRequest,
    ) -> Result<CategoryResponse, ClientError> {
        self.send_json(Method::POST, "categories", request).await
    }

    /// `PATCH /categories/{id}`: changes a category.
    pub async fn update_category(
        &self,
        id: Uuid,
        request: &UpdateCategoryRequest,
    ) -> Result<CategoryResponse, ClientError> {
        self.send_json(Method::PATCH, &format!("categories/{id}"), request)
            .await
    }

    /// `GET /contacts`: every contact.
    pub async fn contacts(&self) -> Result<ContactsResponse, ClientError> {
        self.get("contacts").await
    }

    /// `POST /contacts`: adds a contact.
    pub async fn create_contact(
        &self,
        request: &CreateContactRequest,
    ) -> Result<ContactResponse, ClientError> {
        self.send_json(Method::POST, "contacts", request).await
    }

    /// `PATCH /contacts/{id}`: changes a contact.
    pub async fn update_contact(
        &self,
        id: Uuid,
        request: &UpdateContactRequest,
    ) -> Result<ContactResponse, ClientError> {
        self.send_json(Method::PATCH, &format!("contacts/{id}"), request)
            .await
    }

    /// `GET /money-accounts`: every money account with its balance.
    pub async fn money_accounts(&self) -> Result<MoneyAccountsResponse, ClientError> {
        self.get("money-accounts").await
    }

    /// `POST /money-accounts`: adds a money account.
    pub async fn create_money_account(
        &self,
        request: &CreateMoneyAccountRequest,
    ) -> Result<MoneyAccountResponse, ClientError> {
        self.send_json(Method::POST, "money-accounts", request)
            .await
    }

    /// `PATCH /money-accounts/{id}`: changes a money account.
    pub async fn update_money_account(
        &self,
        id: Uuid,
        request: &UpdateMoneyAccountRequest,
    ) -> Result<MoneyAccountResponse, ClientError> {
        self.send_json(Method::PATCH, &format!("money-accounts/{id}"), request)
            .await
    }

    /// `GET /products`: every product with its stock.
    pub async fn products(&self) -> Result<ProductsResponse, ClientError> {
        self.get("products").await
    }

    /// `POST /products`: adds a product.
    pub async fn create_product(
        &self,
        request: &CreateProductRequest,
    ) -> Result<ProductResponse, ClientError> {
        self.send_json(Method::POST, "products", request).await
    }

    /// `PATCH /products/{id}`: changes a product.
    pub async fn update_product(
        &self,
        id: Uuid,
        request: &UpdateProductRequest,
    ) -> Result<ProductResponse, ClientError> {
        self.send_json(Method::PATCH, &format!("products/{id}"), request)
            .await
    }

    /// `GET /products/{id}/serials`: the serial-numbered units of a product.
    pub async fn serials(
        &self,
        id: Uuid,
        query: &SerialsQuery,
    ) -> Result<SerialsResponse, ClientError> {
        self.get_with(&format!("products/{id}/serials"), query)
            .await
    }
}
