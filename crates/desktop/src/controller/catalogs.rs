//! The catalogs: products, categories, contacts and money accounts. The forms check what the user
//! typed before anything is sent, an edit sends only the fields that changed, and the lists keep
//! inactive items apart from active ones.

use gridflow_api::routes::categories::{CategoryDto, CreateCategoryRequest, UpdateCategoryRequest};
use gridflow_api::routes::contacts::{ContactDto, CreateContactRequest, UpdateContactRequest};
use gridflow_api::routes::money_accounts::{
    CreateMoneyAccountRequest, MoneyAccountDto, UpdateMoneyAccountRequest,
};
use gridflow_api::routes::products::{
    CreateProductRequest, ProductDto, SerialsQuery, UpdateProductRequest,
};
use gridflow_client::{ApiClient, ClientError};
use gridflow_core::{CategoryLevel, Currency, Quantity, Unit, format_amount};
use gridflow_store::{ContactKind, MoneyAccountKind, ProductKind};
use slint::{ComponentHandle, ModelRc, SharedString, StandardListViewItem, VecModel};
use uuid::Uuid;

use super::documents::{DocumentKind, doubt_toast_of};
use super::startup::FormErrors;
use super::{Controller, Screen, UiError, resolve_error};
use crate::{AppWindow, CatalogErrors, Catalogs, Messages};

/// The longest name the API takes (categories, contacts, money accounts, products).
const MAX_NAME_CHARS: usize = 200;
/// The longest SKU the API takes.
const MAX_SKU_CHARS: usize = 64;
/// The longest unit of measure the API takes.
const MAX_UNIT_CHARS: usize = 16;
/// The longest tax id the API takes.
const MAX_TAX_ID_CHARS: usize = 20;

/// One of the four catalog screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Catalog {
    Products,
    Categories,
    Contacts,
    MoneyAccounts,
}

impl Catalog {
    /// The catalog shown by `screen`, if it shows one.
    pub fn of(screen: Screen) -> Option<Catalog> {
        match screen {
            Screen::Products => Some(Catalog::Products),
            Screen::Categories => Some(Catalog::Categories),
            Screen::Contacts => Some(Catalog::Contacts),
            Screen::MoneyAccounts => Some(Catalog::MoneyAccounts),
            _ => None,
        }
    }

    /// The screen that shows the catalog.
    pub fn screen(self) -> Screen {
        match self {
            Catalog::Products => Screen::Products,
            Catalog::Categories => Screen::Categories,
            Catalog::Contacts => Screen::Contacts,
            Catalog::MoneyAccounts => Screen::MoneyAccounts,
        }
    }
}

/// The items of a catalog, active ones apart from inactive ones, each in the API's order
/// (oldest first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed<T> {
    pub active: Vec<T>,
    pub inactive: Vec<T>,
}

impl<T> Listed<T> {
    fn split<D>(items: &[D], active: impl Fn(&D) -> bool, row: impl Fn(&D) -> T) -> Listed<T> {
        let (on, off): (Vec<&D>, Vec<&D>) = items.iter().partition(|item| active(item));
        Listed {
            active: on.into_iter().map(&row).collect(),
            inactive: off.into_iter().map(&row).collect(),
        }
    }
}

/// Why a catalog item was not saved.
#[derive(Debug)]
pub enum SaveError {
    /// Fields to fix: codes for `Messages.field-error`, keyed by field. A form the app finds wrong
    /// sends no request; a SKU or name the server finds taken comes back here too.
    Invalid(FormErrors),
    /// Any other failure; show it through [`super::handle_error`].
    Failed(ClientError),
}

impl From<ClientError> for SaveError {
    fn from(error: ClientError) -> SaveError {
        let field = match error.code() {
            "sku_taken" => Some(("sku", "sku_taken")),
            "name_taken" => Some(("name", "name_taken")),
            _ => None,
        };
        match field {
            Some((field, code)) => {
                let mut errors = FormErrors::default();
                errors.add(field, code);
                SaveError::Invalid(errors)
            }
            None => SaveError::Failed(error),
        }
    }
}

/// `value` trimmed, or the field's error code: `required` when blank and `required` is set,
/// `too_long` when longer than `max` characters, `invalid_characters` with a control character.
fn text_field(
    errors: &mut FormErrors,
    field: &'static str,
    value: &str,
    max: usize,
    too_long: &'static str,
    required: bool,
) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        if required {
            errors.add(field, "required");
        }
        return None;
    }
    if value.chars().count() > max {
        errors.add(field, too_long);
    } else if value.chars().any(char::is_control) {
        errors.add(field, "invalid_characters");
    }
    Some(value.to_owned())
}

fn name_field(errors: &mut FormErrors, value: &str) -> String {
    text_field(errors, "name", value, MAX_NAME_CHARS, "name_too_long", true).unwrap_or_default()
}

fn checked<T>(errors: FormErrors, value: T) -> Result<T, FormErrors> {
    if errors.0.is_empty() {
        Ok(value)
    } else {
        Err(errors)
    }
}

/// `new` when it differs from `current`.
fn changed<T: PartialEq>(new: T, current: &T) -> Option<T> {
    (new != *current).then_some(new)
}

/// The product form. `kind`, `unit` and `serial_tracked` are only read when creating: the API
/// does not let them change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductForm {
    pub sku: String,
    pub name: String,
    pub kind: ProductKind,
    pub unit: String,
    pub serial_tracked: bool,
    pub revenue_category_id: Option<Uuid>,
    /// Only read when editing.
    pub active: bool,
}

impl Default for ProductForm {
    fn default() -> Self {
        ProductForm {
            sku: String::new(),
            name: String::new(),
            kind: ProductKind::Resale,
            unit: String::new(),
            serial_tracked: false,
            revenue_category_id: None,
            active: true,
        }
    }
}

impl ProductForm {
    /// The form filled in with `product`, to edit it.
    pub fn from_dto(product: &ProductDto) -> ProductForm {
        ProductForm {
            sku: product.sku.clone().unwrap_or_default(),
            name: product.name.clone(),
            kind: product.kind,
            unit: product.unit.clone(),
            serial_tracked: product.serial_tracked,
            revenue_category_id: product.revenue_category_id,
            active: product.active,
        }
    }

    fn sku(&self, errors: &mut FormErrors) -> Option<String> {
        text_field(
            errors,
            "sku",
            &self.sku,
            MAX_SKU_CHARS,
            "sku_too_long",
            false,
        )
    }

    /// The request that adds the product, or the fields to fix.
    pub fn to_create(&self) -> Result<CreateProductRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let name = name_field(&mut errors, &self.name);
        let sku = self.sku(&mut errors);
        let unit = text_field(
            &mut errors,
            "unit",
            &self.unit,
            MAX_UNIT_CHARS,
            "unit_too_long",
            true,
        )
        .unwrap_or_default();
        if self.serial_tracked && self.kind == ProductKind::Service {
            errors.add("serial_tracked", "service_no_serial");
        }
        checked(
            errors,
            CreateProductRequest {
                sku,
                name,
                kind: self.kind,
                serial_tracked: self.serial_tracked,
                unit,
                revenue_category_id: self.revenue_category_id,
            },
        )
    }

    /// The request that changes `current` into this form, with only the fields that changed, or
    /// the fields to fix.
    pub fn to_update(&self, current: &ProductDto) -> Result<UpdateProductRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let name = name_field(&mut errors, &self.name);
        let sku = self.sku(&mut errors);
        checked(
            errors,
            UpdateProductRequest {
                name: changed(name, &current.name),
                sku: changed(sku, &current.sku),
                revenue_category_id: changed(
                    self.revenue_category_id,
                    &current.revenue_category_id,
                ),
                active: changed(self.active, &current.active),
            },
        )
    }
}

/// The units the product form offers besides free text: the ones that convert (spec §18, point 38).
pub fn unit_choices() -> Vec<&'static str> {
    Unit::ALL.iter().map(|unit| unit.symbol()).collect()
}

/// The unit of the product form after `kind` is chosen: the suggestion for that kind, or `current`
/// when `keep` is set because the user already gave one. A raw material is suggested in kilograms,
/// not grams: prices are whole cents per unit, too coarse per gram for goods bought in bulk (spec
/// §18, point 39). Goods for resale and services have no usual unit.
pub fn unit_for_kind(kind: ProductKind, current: &str, keep: bool) -> String {
    if keep {
        return current.to_owned();
    }
    match kind {
        ProductKind::RawMaterial => Unit::Kilogram.symbol(),
        ProductKind::FinishedGood => Unit::Piece.symbol(),
        ProductKind::Resale | ProductKind::Service => "",
    }
    .to_owned()
}

/// The category form. `level` is only read when creating.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryForm {
    pub name: String,
    pub level: CategoryLevel,
    /// Only read when editing.
    pub active: bool,
}

impl Default for CategoryForm {
    fn default() -> Self {
        CategoryForm {
            name: String::new(),
            level: CategoryLevel::Revenue,
            active: true,
        }
    }
}

impl CategoryForm {
    /// The form filled in with `category`, to edit it.
    pub fn from_dto(category: &CategoryDto) -> CategoryForm {
        CategoryForm {
            name: category.name.clone(),
            level: category.level,
            active: category.active,
        }
    }

    /// The request that adds the category, or the fields to fix.
    pub fn to_create(&self) -> Result<CreateCategoryRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let name = name_field(&mut errors, &self.name);
        checked(
            errors,
            CreateCategoryRequest {
                name,
                level: self.level,
            },
        )
    }

    /// The request with only the fields that changed, or the fields to fix.
    pub fn to_update(&self, current: &CategoryDto) -> Result<UpdateCategoryRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let name = name_field(&mut errors, &self.name);
        checked(
            errors,
            UpdateCategoryRequest {
                name: changed(name, &current.name),
                active: changed(self.active, &current.active),
            },
        )
    }
}

/// The contact form. `kind` is only read when creating; a blank tax id means none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactForm {
    pub name: String,
    pub kind: ContactKind,
    pub tax_id: String,
    /// Only read when editing.
    pub active: bool,
}

impl Default for ContactForm {
    fn default() -> Self {
        ContactForm {
            name: String::new(),
            kind: ContactKind::Customer,
            tax_id: String::new(),
            active: true,
        }
    }
}

impl ContactForm {
    /// The form filled in with `contact`, to edit it.
    pub fn from_dto(contact: &ContactDto) -> ContactForm {
        ContactForm {
            name: contact.name.clone(),
            kind: contact.kind,
            tax_id: contact.tax_id.clone().unwrap_or_default(),
            active: contact.active,
        }
    }

    fn tax_id(&self, errors: &mut FormErrors) -> Option<String> {
        text_field(
            errors,
            "tax_id",
            &self.tax_id,
            MAX_TAX_ID_CHARS,
            "tax_id_too_long",
            false,
        )
    }

    /// The request that adds the contact, or the fields to fix.
    pub fn to_create(&self) -> Result<CreateContactRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let name = name_field(&mut errors, &self.name);
        let tax_id = self.tax_id(&mut errors);
        checked(
            errors,
            CreateContactRequest {
                name,
                kind: self.kind,
                tax_id,
            },
        )
    }

    /// The request with only the fields that changed, or the fields to fix.
    pub fn to_update(&self, current: &ContactDto) -> Result<UpdateContactRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let name = name_field(&mut errors, &self.name);
        let tax_id = self.tax_id(&mut errors);
        checked(
            errors,
            UpdateContactRequest {
                name: changed(name, &current.name),
                tax_id: changed(tax_id, &current.tax_id),
                active: changed(self.active, &current.active),
            },
        )
    }
}

/// The money account form. `kind` and `currency` are only read when creating.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoneyAccountForm {
    pub name: String,
    pub kind: MoneyAccountKind,
    /// An ISO 4217 code such as `MXN`, any case.
    pub currency: String,
    /// Only read when editing.
    pub active: bool,
}

impl Default for MoneyAccountForm {
    fn default() -> Self {
        MoneyAccountForm {
            name: String::new(),
            kind: MoneyAccountKind::Cash,
            currency: String::new(),
            active: true,
        }
    }
}

impl MoneyAccountForm {
    /// The form filled in with `account`, to edit it.
    pub fn from_dto(account: &MoneyAccountDto) -> MoneyAccountForm {
        MoneyAccountForm {
            name: account.name.clone(),
            kind: account.kind,
            currency: account.currency.code().to_owned(),
            active: account.active,
        }
    }

    /// The request that adds the account, or the fields to fix.
    pub fn to_create(&self) -> Result<CreateMoneyAccountRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let name = name_field(&mut errors, &self.name);
        let code = self.currency.trim().to_uppercase();
        let currency = if code.is_empty() {
            errors.add("currency", "required");
            String::new()
        } else {
            match Currency::parse(&code) {
                Ok(currency) => currency.code().to_owned(),
                Err(_) => {
                    errors.add("currency", "invalid_currency");
                    String::new()
                }
            }
        };
        checked(
            errors,
            CreateMoneyAccountRequest {
                name,
                kind: self.kind,
                currency,
            },
        )
    }

    /// The request with only the fields that changed, or the fields to fix.
    pub fn to_update(
        &self,
        current: &MoneyAccountDto,
    ) -> Result<UpdateMoneyAccountRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let name = name_field(&mut errors, &self.name);
        checked(
            errors,
            UpdateMoneyAccountRequest {
                name: changed(name, &current.name),
                active: changed(self.active, &current.active),
            },
        )
    }
}

/// Adds a product; gives its id.
pub async fn create_product(client: &ApiClient, form: &ProductForm) -> Result<Uuid, SaveError> {
    let request = form.to_create().map_err(SaveError::Invalid)?;
    Ok(client.create_product(&request).await?.product.id)
}

/// Saves the changes of `form` to `current`. Nothing is sent when nothing changed.
pub async fn update_product(
    client: &ApiClient,
    current: &ProductDto,
    form: &ProductForm,
) -> Result<(), SaveError> {
    let request = form.to_update(current).map_err(SaveError::Invalid)?;
    let empty = request.name.is_none()
        && request.sku.is_none()
        && request.revenue_category_id.is_none()
        && request.active.is_none();
    if !empty {
        client.update_product(current.id, &request).await?;
    }
    Ok(())
}

/// Adds a category; gives its id.
pub async fn create_category(client: &ApiClient, form: &CategoryForm) -> Result<Uuid, SaveError> {
    let request = form.to_create().map_err(SaveError::Invalid)?;
    Ok(client.create_category(&request).await?.category.id)
}

/// Saves the changes of `form` to `current`. Nothing is sent when nothing changed.
pub async fn update_category(
    client: &ApiClient,
    current: &CategoryDto,
    form: &CategoryForm,
) -> Result<(), SaveError> {
    let request = form.to_update(current).map_err(SaveError::Invalid)?;
    if request.name.is_some() || request.active.is_some() {
        client.update_category(current.id, &request).await?;
    }
    Ok(())
}

/// Adds a contact; gives its id.
pub async fn create_contact(client: &ApiClient, form: &ContactForm) -> Result<Uuid, SaveError> {
    let request = form.to_create().map_err(SaveError::Invalid)?;
    Ok(client.create_contact(&request).await?.contact.id)
}

/// Saves the changes of `form` to `current`. Nothing is sent when nothing changed.
pub async fn update_contact(
    client: &ApiClient,
    current: &ContactDto,
    form: &ContactForm,
) -> Result<(), SaveError> {
    let request = form.to_update(current).map_err(SaveError::Invalid)?;
    if request.name.is_some() || request.tax_id.is_some() || request.active.is_some() {
        client.update_contact(current.id, &request).await?;
    }
    Ok(())
}

/// Adds a money account; gives its id.
pub async fn create_money_account(
    client: &ApiClient,
    form: &MoneyAccountForm,
) -> Result<Uuid, SaveError> {
    let request = form.to_create().map_err(SaveError::Invalid)?;
    Ok(client
        .create_money_account(&request)
        .await?
        .money_account
        .id)
}

/// Saves the changes of `form` to `current`. Nothing is sent when nothing changed.
pub async fn update_money_account(
    client: &ApiClient,
    current: &MoneyAccountDto,
    form: &MoneyAccountForm,
) -> Result<(), SaveError> {
    let request = form.to_update(current).map_err(SaveError::Invalid)?;
    if request.name.is_some() || request.active.is_some() {
        client.update_money_account(current.id, &request).await?;
    }
    Ok(())
}

/// A product in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductRow {
    pub id: Uuid,
    /// Empty when the product has none.
    pub sku: String,
    pub name: String,
    /// `Messages.label-text` key: `resale`, `raw_material`, `finished_good` or `service`.
    pub kind_label_key: &'static str,
    /// The stock now, such as `1,234.5`.
    pub on_hand: String,
    pub serial_tracked: bool,
    pub active: bool,
}

/// Writes `quantity` like an amount: thousands grouped with ",", up to 3 decimals and no
/// trailing zeros (`1234.5` is `1,234.5`).
pub fn format_quantity(quantity: Quantity) -> String {
    let text = quantity.to_string();
    let (sign, unsigned) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text.as_str()),
    };
    let (whole, fraction) = match unsigned.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    match fraction {
        Some(fraction) => format!("{sign}{grouped}.{fraction}"),
        None => format!("{sign}{grouped}"),
    }
}

/// The products for the list.
pub fn product_rows(products: &[ProductDto]) -> Listed<ProductRow> {
    Listed::split(
        products,
        |product| product.active,
        |product| ProductRow {
            id: product.id,
            sku: product.sku.clone().unwrap_or_default(),
            name: product.name.clone(),
            kind_label_key: product.kind.key(),
            on_hand: format_quantity(product.on_hand),
            serial_tracked: product.serial_tracked,
            active: product.active,
        },
    )
}

/// A category in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryRow {
    pub id: Uuid,
    pub name: String,
    /// `Messages.label-text` key of the income statement level, such as `revenue`.
    pub level_key: &'static str,
    pub active: bool,
}

/// The categories for the list.
pub fn category_rows(categories: &[CategoryDto]) -> Listed<CategoryRow> {
    Listed::split(
        categories,
        |category| category.active,
        |category| CategoryRow {
            id: category.id,
            name: category.name.clone(),
            level_key: category.level.key(),
            active: category.active,
        },
    )
}

/// A contact in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContactRow {
    pub id: Uuid,
    pub name: String,
    /// `Messages.label-text` key: `customer`, `supplier` or `both`.
    pub kind_label_key: &'static str,
    /// Empty when the contact has none.
    pub tax_id: String,
    pub active: bool,
}

/// The contacts for the list.
pub fn contact_rows(contacts: &[ContactDto]) -> Listed<ContactRow> {
    Listed::split(
        contacts,
        |contact| contact.active,
        |contact| ContactRow {
            id: contact.id,
            name: contact.name.clone(),
            kind_label_key: contact.kind.key(),
            tax_id: contact.tax_id.clone().unwrap_or_default(),
            active: contact.active,
        },
    )
}

/// A money account in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoneyAccountRow {
    pub id: Uuid,
    pub name: String,
    /// `Messages.label-text` key: `cash`, `bank`, `card` or `other`.
    pub kind_label_key: &'static str,
    /// The ISO code of the account's currency.
    pub currency: &'static str,
    /// What the account holds, in its own currency, such as `1,234.56`.
    pub balance: String,
    /// What the account holds, in the base currency.
    pub balance_base: String,
    pub active: bool,
}

/// The money accounts for the list; `base` is the business's base currency.
pub fn money_account_rows(accounts: &[MoneyAccountDto], base: Currency) -> Listed<MoneyAccountRow> {
    Listed::split(
        accounts,
        |account| account.active,
        |account| MoneyAccountRow {
            id: account.id,
            name: account.name.clone(),
            kind_label_key: account.kind.key(),
            currency: account.currency.code(),
            balance: format_amount(account.balance, account.currency),
            balance_base: format_amount(account.balance_base, base),
            active: account.active,
        },
    )
}

/// A unit of a serial-tracked product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SerialRow {
    pub id: Uuid,
    pub serial: String,
    /// What the unit cost, in the base currency.
    pub cost: String,
    /// `Messages.label-text` key: `in_stock`, `sold`, `returned`, `written_off` or `cancelled`.
    pub status_key: &'static str,
}

/// The units of the product `product_id`, by serial number; `base` is the base currency.
pub async fn list_serials(
    client: &ApiClient,
    product_id: Uuid,
    base: Currency,
) -> Result<Vec<SerialRow>, ClientError> {
    let response = client
        .serials(product_id, &SerialsQuery { status: None })
        .await?;
    Ok(response
        .serials
        .into_iter()
        .map(|unit| SerialRow {
            id: unit.id,
            serial: unit.serial,
            cost: format_amount(unit.cost, base),
            status_key: unit.status.key(),
        })
        .collect())
}

/// What a catalog screen loaded, kept to fill the edit form and to redraw the list in another
/// language.
#[derive(Debug, Default)]
pub(super) struct CatalogData {
    /// The catalog on screen; its items below are empty until its first load ends.
    shown: Option<Catalog>,
    products: Vec<ProductDto>,
    /// Every category; a product picks among the active `revenue` ones.
    categories: Vec<CategoryDto>,
    contacts: Vec<ContactDto>,
    money_accounts: Vec<MoneyAccountDto>,
    /// The ids behind the rows of the active and the inactive list, in order.
    active_ids: Vec<Uuid>,
    inactive_ids: Vec<Uuid>,
    /// The item selected in each list. Cleared whenever the rows are rebuilt, so an action never
    /// lands on a row the user did not pick.
    selected_active: Option<Uuid>,
    selected_inactive: Option<Uuid>,
    /// The categories the product form offers after "No category", in order.
    form_categories: Vec<Uuid>,
    /// The units shown in the serial numbers panel.
    serials: Vec<SerialRow>,
    /// The item being edited; `None` while adding one.
    editing: Option<Uuid>,
    /// The form as it opened, to know whether something is typed on it.
    opened: Fields,
    /// Counts loads; a load whose number is no longer current is dropped.
    generation: u64,
}

/// What the fields of the form hold, whatever catalog is shown.
#[derive(Debug, Default, PartialEq)]
struct Fields {
    texts: [SharedString; 5],
    kind_index: i32,
    category: Option<Uuid>,
    serial_tracked: bool,
    active: bool,
}

/// A catalog as the API gave it.
enum Loaded {
    Products(Vec<ProductDto>, Vec<CategoryDto>),
    Categories(Vec<CategoryDto>),
    Contacts(Vec<ContactDto>),
    MoneyAccounts(Vec<MoneyAccountDto>),
}

async fn load(client: &ApiClient, catalog: Catalog) -> Result<Loaded, ClientError> {
    Ok(match catalog {
        Catalog::Products => {
            let (products, categories) = tokio::try_join!(client.products(), client.categories())?;
            Loaded::Products(products.products, categories.categories)
        }
        Catalog::Categories => Loaded::Categories(client.categories().await?.categories),
        Catalog::Contacts => Loaded::Contacts(client.contacts().await?.contacts),
        Catalog::MoneyAccounts => {
            Loaded::MoneyAccounts(client.money_accounts().await?.money_accounts)
        }
    })
}

/// The `Messages.label-text` keys of the kinds a new item can take, in the order the form's
/// drop-down shows them. The drop-down is built from this list, so the index it gives back always
/// means the same kind here.
pub fn kind_keys(catalog: Catalog) -> Vec<&'static str> {
    match catalog {
        Catalog::Products => ProductKind::ALL.iter().map(ProductKind::key).collect(),
        Catalog::Categories => CategoryLevel::ALL.iter().map(CategoryLevel::key).collect(),
        Catalog::Contacts => ContactKind::ALL.iter().map(ContactKind::key).collect(),
        Catalog::MoneyAccounts => MoneyAccountKind::ALL
            .iter()
            .map(MoneyAccountKind::key)
            .collect(),
    }
}

/// What the form holds, read from the window.
enum Submitted {
    Product(ProductForm),
    Category(CategoryForm),
    Contact(ContactForm),
    MoneyAccount(MoneyAccountForm),
}

/// The item a form edits.
enum Current {
    Product(ProductDto),
    Category(CategoryDto),
    Contact(ContactDto),
    MoneyAccount(MoneyAccountDto),
}

/// The form on screen, as [`Controller::read_form`] finds it.
#[expect(
    clippy::large_enum_variant,
    reason = "read once per click on Save and moved straight into the request: boxing buys nothing"
)]
enum FormRead {
    /// Ready to send; `None` adds a new item.
    Ready(Submitted, Option<Current>),
    /// The item being edited is no longer in the list.
    Gone,
    /// No catalog is on screen.
    NoCatalog,
}

async fn submit(
    client: &ApiClient,
    form: Submitted,
    current: Option<Current>,
) -> Result<(), SaveError> {
    match (form, current) {
        (Submitted::Product(form), Some(Current::Product(current))) => {
            update_product(client, &current, &form).await
        }
        (Submitted::Product(form), _) => create_product(client, &form).await.map(drop),
        (Submitted::Category(form), Some(Current::Category(current))) => {
            update_category(client, &current, &form).await
        }
        (Submitted::Category(form), _) => create_category(client, &form).await.map(drop),
        (Submitted::Contact(form), Some(Current::Contact(current))) => {
            update_contact(client, &current, &form).await
        }
        (Submitted::Contact(form), _) => create_contact(client, &form).await.map(drop),
        (Submitted::MoneyAccount(form), Some(Current::MoneyAccount(current))) => {
            update_money_account(client, &current, &form).await
        }
        (Submitted::MoneyAccount(form), _) => create_money_account(client, &form).await.map(drop),
    }
}

/// A copy of a DTO: the API types do not derive `Clone`.
pub(super) fn copy<T: serde::Serialize + serde::de::DeserializeOwned>(value: &T) -> Option<T> {
    serde_json::to_value(value)
        .and_then(serde_json::from_value)
        .ok()
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn table(rows: Vec<Vec<SharedString>>) -> ModelRc<ModelRc<StandardListViewItem>> {
    model(
        rows.into_iter()
            .map(|cells| {
                model(
                    cells
                        .into_iter()
                        .map(StandardListViewItem::from)
                        .collect::<Vec<_>>(),
                )
            })
            .collect(),
    )
}

fn catalog_errors(errors: &FormErrors) -> CatalogErrors {
    let get = |field: &str| errors.0.get(field).cloned().unwrap_or_default().into();
    CatalogErrors {
        name: get("name"),
        sku: get("sku"),
        unit: get("unit"),
        serial_tracked: get("serial_tracked"),
        tax_id: get("tax_id"),
        currency: get("currency"),
        form: get("form"),
        form_detail: get("form_detail"),
    }
}

fn kind_index<T: PartialEq>(all: &[T], value: &T) -> i32 {
    all.iter()
        .position(|item| item == value)
        .and_then(|index| i32::try_from(index).ok())
        .unwrap_or(0)
}

fn pick<T: Copy>(all: &[T], index: i32) -> T {
    usize::try_from(index)
        .ok()
        .and_then(|index| all.get(index).copied())
        .unwrap_or(all[0])
}

impl Controller {
    pub(super) fn wire_catalogs(&self, app: &AppWindow) {
        let catalogs = app.global::<Catalogs>();
        let this = self.clone();
        catalogs.on_new_item(move || this.new_catalog_item());
        catalogs.set_unit_choices(model(
            unit_choices().into_iter().map(SharedString::from).collect(),
        ));
        let this = self.clone();
        catalogs.on_kind_chosen(move || this.suggest_unit());
        let this = self.clone();
        catalogs.on_select(move |inactive, row| this.select_catalog_row(inactive, row));
        let this = self.clone();
        catalogs.on_edit_item(move |inactive| this.edit_catalog_item(inactive));
        let this = self.clone();
        catalogs.on_save(move || this.save_catalog_item());
        let this = self.clone();
        catalogs.on_show_serials(move |inactive| this.show_serials(inactive));
    }

    /// The shell opened the screen `key`: a catalog screen loads its list, a sale or purchase
    /// screen its form's lists. Any other screen makes the loads still running stale, so they
    /// neither draw nor show an error.
    pub(super) fn navigate(&self, key: &str) {
        self.release_corrections();
        self.with_window(|app| {
            if key != Screen::Settlements.key() && doubt_toast_of(app, key) {
                app.set_toast_code("".into());
            }
            let catalogs = app.global::<Catalogs>();
            catalogs.set_form_open(false);
            catalogs.set_serials_open(false);
            catalogs.set_errors(CatalogErrors::default());
        });
        let screen = Screen::from_key(key);
        if screen.and_then(Catalog::of).is_none() {
            self.lock().catalogs.generation += 1;
        }
        if screen.and_then(DocumentKind::of).is_none() {
            self.leave_documents();
        }
        if screen != Some(Screen::Settlements) {
            self.leave_settlements();
        }
        if screen != Some(Screen::Adjustments) {
            self.leave_adjustments();
        }
        if screen != Some(Screen::Production) {
            self.leave_production();
        }
        if screen != Some(Screen::FixedAssets) {
            self.leave_fixed_assets();
        }
        if screen != Some(Screen::Opening) {
            self.leave_opening();
        }
        if screen != Some(Screen::Operations) {
            self.leave_operations();
        }
        if screen != Some(Screen::Dashboard) {
            self.leave_dashboard();
        }
        if screen != Some(Screen::Reports) {
            self.leave_reports();
        }
        if screen != Some(Screen::Settings) {
            self.leave_settings();
        }
        if screen != Some(Screen::Users) {
            self.leave_users();
        }
        self.open_catalog(key);
        self.open_documents(key);
        self.open_settlements(key);
        self.open_adjustments(key);
        self.open_production(key);
        self.open_fixed_assets(key);
        self.open_opening(key);
        self.open_operations(key);
        self.open_dashboard(key);
        self.open_reports(key);
        self.open_settings(key);
        self.open_users(key);
        self.with_window(|app| self.recheck_forms(app));
    }

    /// Loads the catalog of the screen `key`, if it shows one; while it loads, the previous
    /// catalog's rows are cleared so they are never shown under another title.
    pub(super) fn open_catalog(&self, key: &str) {
        let Some(catalog) = Screen::from_key(key).and_then(Catalog::of) else {
            return;
        };
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let (generation, switching) = {
            let mut inner = self.lock();
            let data = &mut inner.catalogs;
            data.generation += 1;
            let switching = data.shown != Some(catalog);
            if switching {
                *data = CatalogData {
                    shown: Some(catalog),
                    generation: data.generation,
                    ..CatalogData::default()
                };
            }
            (data.generation, switching)
        };
        if switching {
            self.with_window(|app| self.render_catalog(app));
        }
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                load(&client, catalog).await.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().catalogs.generation != generation {
                    return;
                }
                match result {
                    Ok(loaded) => {
                        {
                            let mut inner = this.lock();
                            let data = &mut inner.catalogs;
                            match loaded {
                                Loaded::Products(products, categories) => {
                                    data.products = products;
                                    data.categories = categories;
                                }
                                Loaded::Categories(categories) => data.categories = categories,
                                Loaded::Contacts(contacts) => data.contacts = contacts,
                                Loaded::MoneyAccounts(accounts) => data.money_accounts = accounts,
                            }
                        }
                        this.with_window(|app| this.render_catalog(app));
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Puts the loaded catalog on screen, translated into the current language: the lists (with
    /// no row selected), the kinds of the form, its categories (the chosen one kept by id) and
    /// the serial numbers panel.
    pub(super) fn render_catalog(&self, app: &AppWindow) {
        let base = self
            .lock()
            .session
            .as_ref()
            .map(|session| session.settings.base_currency);
        let messages = app.global::<Messages>();
        let label = |key: &str| messages.invoke_label_text(key.into());
        let yes_no = |value: bool| label(if value { "yes" } else { "no" });
        let catalogs = app.global::<Catalogs>();
        let chosen_category = self.chosen_category(app);
        let mut inner = self.lock();
        let data = &mut inner.catalogs;
        let Some(catalog) = data.shown else {
            return;
        };
        let (ids, rows): (Listed<Uuid>, Listed<Vec<SharedString>>) = match catalog {
            Catalog::Products => {
                let listed = product_rows(&data.products);
                let cells = |row: &ProductRow| {
                    vec![
                        row.sku.as_str().into(),
                        row.name.as_str().into(),
                        label(row.kind_label_key),
                        row.on_hand.as_str().into(),
                        yes_no(row.serial_tracked),
                    ]
                };
                split_rows(&listed, |row| row.id, cells)
            }
            Catalog::Categories => {
                let listed = category_rows(&data.categories);
                let cells =
                    |row: &CategoryRow| vec![row.name.as_str().into(), label(row.level_key)];
                split_rows(&listed, |row| row.id, cells)
            }
            Catalog::Contacts => {
                let listed = contact_rows(&data.contacts);
                let cells = |row: &ContactRow| {
                    vec![
                        row.name.as_str().into(),
                        label(row.kind_label_key),
                        row.tax_id.as_str().into(),
                    ]
                };
                split_rows(&listed, |row| row.id, cells)
            }
            Catalog::MoneyAccounts => {
                let Some(base) = base else {
                    return;
                };
                let listed = money_account_rows(&data.money_accounts, base);
                let cells = |row: &MoneyAccountRow| {
                    vec![
                        row.name.as_str().into(),
                        label(row.kind_label_key),
                        row.currency.into(),
                        row.balance.as_str().into(),
                        format!("{} {}", row.balance_base, base.code()).into(),
                    ]
                };
                split_rows(&listed, |row| row.id, cells)
            }
        };
        data.active_ids = ids.active;
        data.inactive_ids = ids.inactive;
        data.selected_active = None;
        data.selected_inactive = None;
        let kinds: Vec<SharedString> = kind_keys(catalog).into_iter().map(label).collect();
        let (names, index) = form_categories(data, chosen_category, &messages);
        let serials = serial_cells(&data.serials, &messages);
        drop(inner);
        catalogs.set_active_rows(table(rows.active));
        catalogs.set_inactive_rows(table(rows.inactive));
        catalogs.set_kind_names(model(kinds));
        catalogs.set_category_names(model(names));
        catalogs.set_category_index(index);
        catalogs.set_serial_rows(table(serials));
        clear_selection(&catalogs);
    }

    /// The category chosen in the product form, by id.
    fn chosen_category(&self, app: &AppWindow) -> Option<Uuid> {
        let index = app.global::<Catalogs>().get_category_index();
        let inner = self.lock();
        usize::try_from(index)
            .ok()
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| inner.catalogs.form_categories.get(index).copied())
    }

    /// Empties the catalog screens: after a sign-out.
    pub(super) fn reset_catalogs(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let generation = inner.catalogs.generation + 1;
            inner.catalogs = CatalogData {
                generation,
                ..CatalogData::default()
            };
        }
        let catalogs = app.global::<Catalogs>();
        catalogs.set_active_rows(ModelRc::default());
        catalogs.set_inactive_rows(ModelRc::default());
        catalogs.set_serial_rows(ModelRc::default());
        catalogs.set_category_names(ModelRc::default());
        catalogs.set_kind_names(ModelRc::default());
        catalogs.set_form_open(false);
        catalogs.set_serials_open(false);
        catalogs.set_show_inactive(false);
        catalogs.set_errors(CatalogErrors::default());
        clear_selection(&catalogs);
    }

    /// The user picked row `row` of a list (`-1`: none).
    fn select_catalog_row(&self, inactive: bool, row: i32) {
        let selected = {
            let mut inner = self.lock();
            let data = &mut inner.catalogs;
            let ids = if inactive {
                &data.inactive_ids
            } else {
                &data.active_ids
            };
            let id = usize::try_from(row)
                .ok()
                .and_then(|row| ids.get(row).copied());
            if inactive {
                data.selected_inactive = id;
            } else {
                data.selected_active = id;
            }
            id.is_some()
        };
        self.with_window(|app| {
            let catalogs = app.global::<Catalogs>();
            if inactive {
                catalogs.set_inactive_selected(selected);
            } else {
                catalogs.set_active_selected(selected);
            }
        });
    }

    fn selected(&self, inactive: bool) -> Option<Uuid> {
        let inner = self.lock();
        if inactive {
            inner.catalogs.selected_inactive
        } else {
            inner.catalogs.selected_active
        }
    }

    /// Fills the product form's category list, keeping `keep` (an id) chosen.
    fn show_form_categories(&self, app: &AppWindow, keep: Option<Uuid>) {
        let messages = app.global::<Messages>();
        let (names, index) = {
            let mut inner = self.lock();
            form_categories(&mut inner.catalogs, keep, &messages)
        };
        let catalogs = app.global::<Catalogs>();
        catalogs.set_category_names(model(names));
        catalogs.set_category_index(index);
    }

    fn new_catalog_item(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let base = {
            let mut inner = self.lock();
            inner.catalogs.editing = None;
            inner
                .session
                .as_ref()
                .map(|session| session.settings.base_currency.code())
                .unwrap_or_default()
        };
        self.show_form_categories(&app, None);
        let catalogs = app.global::<Catalogs>();
        catalogs.set_editing(false);
        catalogs.set_name("".into());
        catalogs.set_sku("".into());
        catalogs.set_unit_edited(false);
        catalogs.set_tax_id("".into());
        catalogs.set_currency(base.into());
        catalogs.set_kind_index(0);
        self.suggest_unit();
        catalogs.set_serial_tracked(false);
        catalogs.set_active(true);
        catalogs.set_errors(CatalogErrors::default());
        catalogs.set_serials_open(false);
        let opened = self.form_fields(&app);
        self.lock().catalogs.opened = opened;
        catalogs.set_form_open(true);
    }

    /// Suggests the unit of the chosen product kind, unless the user already gave one or the
    /// product exists: its unit cannot change.
    fn suggest_unit(&self) {
        self.with_window(|app| {
            let catalogs = app.global::<Catalogs>();
            let kind = pick(ProductKind::ALL, catalogs.get_kind_index());
            let keep = catalogs.get_editing() || catalogs.get_unit_edited();
            let unit = unit_for_kind(kind, &catalogs.get_unit(), keep);
            catalogs.set_unit(unit.into());
        });
    }

    /// Opens the form on the item selected in a list.
    fn edit_catalog_item(&self, inactive: bool) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let Some(id) = self.selected(inactive) else {
            return;
        };
        let catalogs = app.global::<Catalogs>();
        let mut inner = self.lock();
        let data = &mut inner.catalogs;
        let mut category = None;
        let (name, active) = match data.shown {
            Some(Catalog::Products) => {
                let Some(product) = data.products.iter().find(|p| p.id == id) else {
                    return;
                };
                let form = ProductForm::from_dto(product);
                catalogs.set_sku(form.sku.as_str().into());
                catalogs.set_unit(form.unit.as_str().into());
                catalogs.set_kind_index(kind_index(ProductKind::ALL, &form.kind));
                catalogs.set_serial_tracked(form.serial_tracked);
                category = form.revenue_category_id;
                (form.name, form.active)
            }
            Some(Catalog::Categories) => {
                let Some(category) = data.categories.iter().find(|c| c.id == id) else {
                    return;
                };
                let form = CategoryForm::from_dto(category);
                catalogs.set_kind_index(kind_index(CategoryLevel::ALL, &form.level));
                (form.name, form.active)
            }
            Some(Catalog::Contacts) => {
                let Some(contact) = data.contacts.iter().find(|c| c.id == id) else {
                    return;
                };
                let form = ContactForm::from_dto(contact);
                catalogs.set_kind_index(kind_index(ContactKind::ALL, &form.kind));
                catalogs.set_tax_id(form.tax_id.as_str().into());
                (form.name, form.active)
            }
            Some(Catalog::MoneyAccounts) => {
                let Some(account) = data.money_accounts.iter().find(|a| a.id == id) else {
                    return;
                };
                let form = MoneyAccountForm::from_dto(account);
                catalogs.set_kind_index(kind_index(MoneyAccountKind::ALL, &form.kind));
                catalogs.set_currency(form.currency.as_str().into());
                (form.name, form.active)
            }
            None => return,
        };
        data.editing = Some(id);
        drop(inner);
        self.show_form_categories(&app, category);
        catalogs.set_name(name.into());
        catalogs.set_active(active);
        catalogs.set_editing(true);
        catalogs.set_errors(CatalogErrors::default());
        catalogs.set_serials_open(false);
        let opened = self.form_fields(&app);
        self.lock().catalogs.opened = opened;
        catalogs.set_form_open(true);
    }

    fn form_fields(&self, app: &AppWindow) -> Fields {
        let catalogs = app.global::<Catalogs>();
        Fields {
            texts: [
                catalogs.get_name(),
                catalogs.get_sku(),
                catalogs.get_unit(),
                catalogs.get_tax_id(),
                catalogs.get_currency(),
            ],
            kind_index: catalogs.get_kind_index(),
            category: self.chosen_category(app),
            serial_tracked: catalogs.get_serial_tracked(),
            active: catalogs.get_active(),
        }
    }

    /// Whether the form is open and is not as it opened.
    pub(super) fn catalog_typed(&self, app: &AppWindow) -> bool {
        app.global::<Catalogs>().get_form_open()
            && self.form_fields(app) != self.lock().catalogs.opened
    }

    /// The form on screen and the item it edits, if any.
    fn read_form(&self, app: &AppWindow) -> FormRead {
        let catalogs = app.global::<Catalogs>();
        let name: String = catalogs.get_name().into();
        let active = catalogs.get_active();
        let kind = catalogs.get_kind_index();
        let category = self.chosen_category(app);
        let inner = self.lock();
        let data = &inner.catalogs;
        let editing = data.editing;
        let Some(shown) = data.shown else {
            return FormRead::NoCatalog;
        };
        let (form, found) = match shown {
            Catalog::Products => {
                let form = ProductForm {
                    sku: catalogs.get_sku().into(),
                    name,
                    kind: pick(ProductKind::ALL, kind),
                    unit: catalogs.get_unit().into(),
                    serial_tracked: catalogs.get_serial_tracked(),
                    revenue_category_id: category,
                    active,
                };
                let found = editing
                    .and_then(|id| data.products.iter().find(|p| p.id == id))
                    .and_then(copy)
                    .map(Current::Product);
                (Submitted::Product(form), found)
            }
            Catalog::Categories => {
                let form = CategoryForm {
                    name,
                    level: pick(CategoryLevel::ALL, kind),
                    active,
                };
                let found = editing
                    .and_then(|id| data.categories.iter().find(|c| c.id == id))
                    .and_then(copy)
                    .map(Current::Category);
                (Submitted::Category(form), found)
            }
            Catalog::Contacts => {
                let form = ContactForm {
                    name,
                    kind: pick(ContactKind::ALL, kind),
                    tax_id: catalogs.get_tax_id().into(),
                    active,
                };
                let found = editing
                    .and_then(|id| data.contacts.iter().find(|c| c.id == id))
                    .and_then(copy)
                    .map(Current::Contact);
                (Submitted::Contact(form), found)
            }
            Catalog::MoneyAccounts => {
                let form = MoneyAccountForm {
                    name,
                    kind: pick(MoneyAccountKind::ALL, kind),
                    currency: catalogs.get_currency().into(),
                    active,
                };
                let found = editing
                    .and_then(|id| data.money_accounts.iter().find(|a| a.id == id))
                    .and_then(copy)
                    .map(Current::MoneyAccount);
                (Submitted::MoneyAccount(form), found)
            }
        };
        match (editing, found) {
            (Some(_), None) => FormRead::Gone,
            (_, found) => FormRead::Ready(form, found),
        }
    }

    /// Sends the form. `busy` is set before anything is sent and checked first, so a second
    /// click while the first save runs sends nothing.
    fn save_catalog_item(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_write() {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let catalogs = app.global::<Catalogs>();
        let (form, current) = match self.read_form(&app) {
            FormRead::Ready(form, current) => (form, current),
            FormRead::Gone => {
                catalogs.set_errors(CatalogErrors {
                    form: "not_found".into(),
                    ..CatalogErrors::default()
                });
                return;
            }
            FormRead::NoCatalog => return,
        };
        catalogs.set_errors(CatalogErrors::default());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match submit(&client, form, current).await {
                    Ok(()) => Ok(()),
                    Err(SaveError::Invalid(errors)) => Err(Err(errors)),
                    Err(SaveError::Failed(error)) => Err(Ok(resolve_error(
                        &error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    ))),
                }
            },
            move |result: Result<(), Result<UiError, FormErrors>>| {
                if !this.is_current(shell) {
                    return;
                }
                this.with_window(|app| app.set_busy(false));
                match result {
                    Ok(()) => {
                        let key = this.with_catalogs(|catalogs| {
                            catalogs.set_form_open(false);
                        });
                        if let Some(key) = key {
                            this.open_catalog(&key);
                        }
                    }
                    Err(Err(errors)) => {
                        this.with_catalogs(|catalogs| catalogs.set_errors(catalog_errors(&errors)));
                    }
                    Err(Ok(error)) => this.fail(error),
                }
            },
        );
    }

    /// Runs `f` on the `Catalogs` global; gives the current screen's key.
    fn with_catalogs(&self, f: impl FnOnce(&Catalogs<'_>)) -> Option<String> {
        let app = self.window.upgrade()?;
        f(&app.global::<Catalogs>());
        Some(app.get_current_screen().into())
    }

    /// Opens the serial numbers panel for the product selected in a list.
    fn show_serials(&self, inactive: bool) {
        let Some(id) = self.selected(inactive) else {
            return;
        };
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let (name, base) = {
            let inner = self.lock();
            let Some(product) = inner.catalogs.products.iter().find(|p| p.id == id) else {
                return;
            };
            let Some(session) = inner.session.as_ref() else {
                return;
            };
            (product.name.clone(), session.settings.base_currency)
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let generation = self.lock().catalogs.generation;
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                list_serials(&client, id, base).await.map_err(|error| {
                    resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().catalogs.generation != generation {
                    return;
                }
                match result {
                    Ok(units) => this.with_window(|app| {
                        let messages = app.global::<Messages>();
                        let rows = serial_cells(&units, &messages);
                        this.lock().catalogs.serials = units;
                        let catalogs = app.global::<Catalogs>();
                        catalogs.set_serial_rows(table(rows));
                        catalogs.set_serials_product(name.into());
                        catalogs.set_form_open(false);
                        catalogs.set_serials_open(true);
                    }),
                    Err(error) => this.fail(error),
                }
            },
        );
    }
}

/// The categories the product form offers, after "No category": the active revenue ones, and
/// `keep` when it is not one of them (a category that was deactivated), marked "(inactive)" so
/// the user sees it and can still clear it. Gives the names and the index of `keep`.
fn form_categories(
    data: &mut CatalogData,
    keep: Option<Uuid>,
    messages: &Messages<'_>,
) -> (Vec<SharedString>, i32) {
    let revenue: Vec<&CategoryDto> = data
        .categories
        .iter()
        .filter(|category| category.active && category.level == CategoryLevel::Revenue)
        .collect();
    let mut ids: Vec<Uuid> = revenue.iter().map(|category| category.id).collect();
    let mut names: Vec<SharedString> = vec![messages.invoke_label_text("no_category".into())];
    names.extend(revenue.iter().map(|category| category.name.as_str().into()));
    if let Some(keep) = keep.filter(|id| !ids.contains(id)) {
        let name = data
            .categories
            .iter()
            .find(|category| category.id == keep)
            .map_or_else(|| keep.to_string(), |category| category.name.clone());
        ids.push(keep);
        names.push(messages.invoke_inactive_name(name.into()));
    }
    let index = keep
        .and_then(|keep| ids.iter().position(|id| *id == keep))
        .and_then(|index| i32::try_from(index + 1).ok())
        .unwrap_or(0);
    data.form_categories = ids;
    (names, index)
}

fn serial_cells(units: &[SerialRow], messages: &Messages<'_>) -> Vec<Vec<SharedString>> {
    units
        .iter()
        .map(|unit| {
            vec![
                unit.serial.as_str().into(),
                unit.cost.as_str().into(),
                messages.invoke_label_text(unit.status_key.into()),
            ]
        })
        .collect()
}

/// Clears the highlighted row of both lists and the actions that act on it.
fn clear_selection(catalogs: &Catalogs<'_>) {
    catalogs.set_selection_epoch(catalogs.get_selection_epoch().wrapping_add(1));
    catalogs.set_active_selected(false);
    catalogs.set_inactive_selected(false);
}

fn split_rows<R>(
    listed: &Listed<R>,
    id: impl Fn(&R) -> Uuid,
    cells: impl Fn(&R) -> Vec<SharedString>,
) -> (Listed<Uuid>, Listed<Vec<SharedString>>) {
    (
        Listed {
            active: listed.active.iter().map(&id).collect(),
            inactive: listed.inactive.iter().map(&id).collect(),
        },
        Listed {
            active: listed.active.iter().map(&cells).collect(),
            inactive: listed.inactive.iter().map(&cells).collect(),
        },
    )
}
