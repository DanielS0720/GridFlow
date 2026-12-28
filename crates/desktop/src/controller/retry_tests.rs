use std::cell::Cell;

use gridflow_client::ApiClient;
use gridflow_core::Currency;
use gridflow_store::{ContactKind, MoneyAccountKind, OperationKind, ProductKind};
use slint::{ComponentHandle, Model, SharedString};
use uuid::Uuid;

use super::Controller;
use super::assets::{OpeningForm, OpeningStockForm, post_opening};
use super::catalogs::{
    ContactForm, MoneyAccountForm, ProductForm, create_contact, create_money_account,
    create_product,
};
use super::documents::{
    DocumentForm, DocumentKind, DraftKey, LineForm, PaymentForm, TaxChoice, post_document, today,
};
use super::tests::{GateStore, signed_in_app};
use crate::ui_common::{on_ui_thread, press, visible_text, wait_until};
use crate::ui_proxy::Proxy;
use crate::{
    Adjustments, AppWindow, Catalogs, Credits, Documents, FixedAssets, Forms, OpeningCost,
    OpeningWizard, Operations, Orders, Recipes, Settlements,
};

const UNKNOWN: &str =
    "We do not know if it was recorded. Post it again: it will not be recorded twice.";
const REUSED: &str =
    "This operation was already recorded with the earlier data. Look for it in Operations.";

pub(super) struct Desk {
    pub(super) dir: tempfile::TempDir,
    pub(super) app: AppWindow,
    pub(super) controller: Controller,
    pub(super) client: ApiClient,
    pub(super) through: ApiClient,
    pub(super) proxy: Proxy,
    contacts: Cell<usize>,
}

impl Desk {
    pub(super) fn new() -> Desk {
        let (dir, app, controller) = signed_in_app(GateStore::new());
        let client = controller.client().unwrap();
        let (through, proxy) = controller.bridge.block_on(Proxy::before(&client));
        controller.lock().session.as_mut().unwrap().client = through.clone();
        Desk {
            dir,
            app,
            controller,
            client,
            through,
            proxy,
            contacts: Cell::new(0),
        }
    }

    pub(super) fn run<T>(&self, work: impl Future<Output = T>) -> T {
        self.controller.bridge.block_on(work)
    }

    pub(super) fn open(&self, screen: &str) {
        self.app.set_current_screen(screen.into());
        self.app.invoke_navigate(screen.into());
    }

    pub(super) fn product(&self, name: &str, kind: ProductKind) -> Uuid {
        let form = ProductForm {
            name: name.into(),
            unit: "pza".into(),
            kind,
            ..ProductForm::default()
        };
        self.run(create_product(&self.client, &form)).unwrap()
    }

    pub(super) fn account(&self, name: &str) {
        self.account_in(name, "MXN");
    }

    pub(super) fn account_in(&self, name: &str, currency: &str) {
        let form = MoneyAccountForm {
            name: name.into(),
            kind: MoneyAccountKind::Cash,
            currency: currency.into(),
            active: true,
        };
        self.run(create_money_account(&self.client, &form)).unwrap();
    }

    pub(super) fn new_supplier(&self) -> usize {
        let count = self.contacts.get() + 1;
        self.contacts.set(count);
        let form = ContactForm {
            name: format!("Proveedor {count}"),
            kind: ContactKind::Supplier,
            ..ContactForm::default()
        };
        self.run(create_contact(&self.client, &form)).unwrap();
        count
    }

    pub(super) fn document(&self, kind: DocumentKind, product: Uuid, quantity: &str, memo: &str) {
        let form = DocumentForm {
            kind,
            date: "2026-01-04".into(),
            contact_id: None,
            currency: "MXN".into(),
            rate: String::new(),
            memo: memo.into(),
            payment: PaymentForm::Credit {
                due_date: String::new(),
            },
            lines: vec![LineForm {
                product_id: Some(product),
                quantity: quantity.into(),
                unit_price: "100.00".into(),
                tax: TaxChoice::Exempt,
                serials: Vec::new(),
            }],
        };
        self.run(async {
            let products = self.client.products().await.unwrap().products;
            let base = Currency::parse("MXN").unwrap();
            post_document(&self.client, DraftKey::new(), &form, base, &products, &[])
                .await
                .unwrap();
        });
    }

    pub(super) fn recorded(&self, kind: OperationKind) -> usize {
        let query = serde_json::from_value(serde_json::json!({})).unwrap();
        let operations = self.run(self.client.operations(&query)).unwrap().operations;
        operations.iter().filter(|item| item.kind == kind).count()
    }

    pub(super) fn post(&self, press: impl Fn(&AppWindow)) {
        press(&self.app);
        assert!(self.app.get_busy());
        wait_until(&self.app, |app| !app.get_busy());
    }

    pub(super) fn lose(
        &self,
        press: impl Fn(&AppWindow),
        error: impl Fn(&AppWindow) -> SharedString,
    ) {
        self.proxy.lose_next();
        self.post(press);
        assert_eq!(error(&self.app), "unconfirmed");
        assert_eq!(self.app.get_toast_code(), "");
    }

    fn retry(
        &self,
        kind: OperationKind,
        press: impl Fn(&AppWindow),
        error: impl Fn(&AppWindow) -> SharedString,
        reloaded: impl Fn(&AppWindow) -> bool + 'static,
    ) {
        let before = self.recorded(kind);
        self.lose(&press, &error);
        wait_until(&self.app, reloaded);
        self.refuse(503, &press, &error);
        self.post(&press);
        assert_eq!(error(&self.app), "", "{kind:?}");
        self.replayed();
        assert_eq!(self.recorded(kind), before + 1, "{kind:?}");
    }

    fn refuse(
        &self,
        status: u16,
        press: impl Fn(&AppWindow),
        error: impl Fn(&AppWindow) -> SharedString,
    ) {
        self.proxy.refuse_next(status);
        self.post(press);
        assert_eq!(error(&self.app), "unconfirmed", "after {status}");
        assert_ne!(self.app.get_toast_code(), "");
        self.app.set_toast_code("".into());
    }

    pub(super) fn send_and_hold(
        &self,
        press: impl Fn(&AppWindow),
    ) -> tokio::sync::oneshot::Sender<()> {
        self.proxy.lose_next();
        let before = self.proxy.answered();
        let release = self.proxy.hold_next();
        press(&self.app);
        let proxy = self.proxy.clone();
        wait_until(&self.app, move |_| proxy.answered() == before + 1);
        assert!(self.app.get_busy());
        release
    }

    pub(super) fn release(&self, release: tokio::sync::oneshot::Sender<()>) {
        release.send(()).unwrap();
        wait_until(&self.app, |app| !app.get_busy());
    }

    pub(super) fn replayed(&self) {
        let posts = self.proxy.take_posts();
        assert_eq!(posts.len(), 2, "{posts:?}");
        assert_eq!(
            (&posts[0].path, &posts[0].key),
            (&posts[1].path, &posts[1].key)
        );
        assert!(!posts[0].replayed && posts[1].replayed, "{posts:?}");
    }

    pub(super) fn open_documents(&self, screen: &str) {
        self.open(screen);
        wait_until(&self.app, |app| {
            app.global::<Documents>().get_account_names().row_count() > 0
        });
    }

    pub(super) fn type_sale(&self, price: &str) {
        self.open_documents("sales");
        let documents = self.app.global::<Documents>();
        documents.set_date("2026-01-10".into());
        documents.set_payment_index(1);
        documents.invoke_header_edited("payment".into());
        documents.invoke_choose_line(0, "product".into(), 1);
        documents.invoke_edit_line(0, "quantity".into(), "1".into());
        documents.invoke_edit_line(0, "unit_price".into(), price.into());
    }

    pub(super) fn ask_to_correct(&self, memo: &'static str) {
        let row_of = move |app: &AppWindow| {
            let rows = app.global::<Operations>().get_rows();
            rows.iter()
                .position(|cells| cells.row_data(4).is_some_and(|cell| cell.text == memo))
        };
        self.open("operations");
        wait_until(&self.app, move |app| row_of(app).is_some());
        let operations = self.app.global::<Operations>();
        operations.invoke_select_row(row_of(&self.app).unwrap() as i32);
        wait_until(&self.app, move |app| {
            let operations = app.global::<Operations>();
            operations.get_has_detail() && operations.get_memo() == memo
        });
        operations.invoke_ask("correct".into());
    }
}

pub(super) fn post_document_form(app: &AppWindow) {
    app.global::<Documents>().invoke_post();
}

pub(super) fn document_error(app: &AppWindow) -> SharedString {
    app.global::<Documents>().get_errors().form
}

fn no_reload(_: &AppWindow) -> bool {
    true
}

#[test]
fn every_document_form_keeps_its_key() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let drill = desk.product("Taladro", ProductKind::Resale);
        desk.account("Caja");
        desk.document(DocumentKind::Purchase, drill, "9", "");
        desk.document(DocumentKind::Sale, drill, "3", "");
        let documents = desk.app.global::<Documents>();

        desk.type_sale("150.00");
        desk.retry(
            OperationKind::Sale,
            post_document_form,
            document_error,
            no_reload,
        );
        assert_eq!(documents.get_lines().row_data(0).unwrap().quantity, "");

        wait_until(&desk.app, |app| {
            app.global::<Documents>().get_recent_rows().row_count() == 2
        });
        for mode in ["return", "discount"] {
            documents.invoke_select_recent(1);
            documents.invoke_start_credit(mode.into());
            wait_until(&desk.app, |app| !app.get_busy());
            let credits = desk.app.global::<Credits>();
            assert_eq!(credits.get_mode(), mode);
            credits.invoke_edit_line(0, "amount".into(), "1".into());
            desk.retry(
                if mode == "return" {
                    OperationKind::CustomerReturn
                } else {
                    OperationKind::SaleDiscount
                },
                |app| app.global::<Credits>().invoke_post(),
                |app| app.global::<Credits>().get_errors().form,
                no_reload,
            );
            assert_eq!(credits.get_mode(), "");
            let epoch = documents.get_selection_epoch();
            wait_until(&desk.app, move |app| {
                let documents = app.global::<Documents>();
                documents.get_selection_epoch() != epoch || !documents.get_row_selected()
            });
        }

        desk.open_documents("expenses");
        documents.set_date("2026-01-11".into());
        documents.invoke_choose_line(0, "category".into(), 1);
        documents.invoke_edit_line(0, "description".into(), "Renta".into());
        documents.invoke_edit_line(0, "unit_price".into(), "500.00".into());
        desk.retry(
            OperationKind::Expense,
            post_document_form,
            document_error,
            no_reload,
        );
        desk.controller.shutdown();
    });
}

#[test]
fn every_other_form_keeps_its_key_through_its_reload() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let app = &desk.app;
        desk.account("Caja");
        desk.account("Banco");

        desk.open("opening");
        wait_until(app, |app| {
            app.global::<OpeningWizard>()
                .get_account_names()
                .row_count()
                == 3
        });
        let wizard = app.global::<OpeningWizard>();
        wizard.set_date("2025-12-31".into());
        wizard.invoke_choose_line("money".into(), 0, "account".into(), 1);
        wizard.invoke_edit_line("money".into(), 0, "amount".into(), "15,000.00".into());
        let suppliers = desk.new_supplier();
        desk.retry(
            OperationKind::Opening,
            |app| app.global::<OpeningWizard>().invoke_post(),
            |app| app.global::<OpeningWizard>().get_errors().form,
            move |app| {
                let names = app.global::<OpeningWizard>().get_contact_names();
                names.row_count() == suppliers + 1
            },
        );
        assert!(wizard.get_posted());

        let egg = desk.product("Huevo", ProductKind::RawMaterial);
        desk.product("Pastel", ProductKind::FinishedGood);
        desk.document(DocumentKind::Purchase, egg, "30", "");
        let service = desk.product("Afilado", ProductKind::Service);
        desk.document(DocumentKind::Sale, service, "3", "");

        desk.open("adjustments");
        wait_until(app, |app| {
            app.global::<Adjustments>().get_product_names().row_count() == 3
        });
        let adjustments = app.global::<Adjustments>();
        adjustments.set_date("2026-01-10".into());
        let names = adjustments.get_product_names();
        let index = names.iter().position(|name| name.starts_with("Huevo"));
        adjustments.invoke_choose_product(0, index.unwrap() as i32);
        adjustments.invoke_edit_line(0, "quantity".into(), "2".into());
        desk.retry(
            OperationKind::InventoryAdjustment,
            |app| app.global::<Adjustments>().invoke_post(),
            |app| app.global::<Adjustments>().get_errors().form,
            |app| app.global::<Adjustments>().get_recent_rows().row_count() == 1,
        );
        assert_eq!(adjustments.get_posted_cost(), "200.00");

        desk.open("production");
        wait_until(app, |app| {
            app.global::<Orders>().get_loaded() && app.global::<Recipes>().get_loaded()
        });
        let orders = app.global::<Orders>();
        orders.set_product_index(1);
        orders.invoke_choose_product();
        orders.set_date("2026-01-11".into());
        orders.set_quantity("1".into());
        orders.invoke_quantity_edited();
        let names = orders.get_input_names();
        let index = names.iter().position(|name| name.starts_with("Huevo"));
        let mut line = orders.get_lines().row_data(0).unwrap();
        line.product_index = index.unwrap() as i32;
        orders.get_lines().set_row_data(0, line);
        orders.invoke_choose_input(0);
        let mut line = orders.get_lines().row_data(0).unwrap();
        line.quantity = "3".into();
        orders.get_lines().set_row_data(0, line);
        orders.invoke_line_edited(0);
        desk.retry(
            OperationKind::Production,
            |app| app.global::<Orders>().invoke_post(),
            |app| app.global::<Orders>().get_errors().form,
            |app| app.global::<Orders>().get_rows().row_count() == 1,
        );
        assert_eq!(orders.get_posted_quantity(), "1 pza");

        desk.open("fixed_assets");
        let assets = app.global::<FixedAssets>();
        wait_until(app, |app| {
            app.global::<FixedAssets>().get_contact_names().row_count() == 2
        });
        assets.set_date("2026-01-12".into());
        assets.set_in_service_date("2026-01-12".into());
        assets.set_name("Camioneta".into());
        assets.set_subtotal("300,000.00".into());
        desk.retry(
            OperationKind::AssetPurchase,
            |app| app.global::<FixedAssets>().invoke_post(),
            |app| app.global::<FixedAssets>().get_errors().form,
            |app| app.global::<FixedAssets>().get_asset_rows().row_count() == 1,
        );
        assets.set_mode_index(1);
        assets.invoke_edited("mode".into());
        assets.set_disposal_date("2026-01-20".into());
        assets.set_outcome_index(1);
        assets.set_asset_index(1);
        assets.invoke_edited("outcome".into());
        let suppliers = desk.new_supplier();
        desk.retry(
            OperationKind::AssetDisposal,
            |app| app.global::<FixedAssets>().invoke_post(),
            |app| app.global::<FixedAssets>().get_disposal_errors().form,
            move |app| app.global::<FixedAssets>().get_contact_names().row_count() == suppliers + 1,
        );
        assert_eq!(assets.get_result_asset(), "Camioneta");
        wait_until(app, |app| {
            app.global::<FixedAssets>().get_asset_names().row_count() == 1
        });

        desk.open("settlements");
        let settlements = app.global::<Settlements>();
        wait_until(app, |app| {
            app.global::<Settlements>().get_items().row_count() == 1
        });
        settlements.set_date("2026-01-20".into());
        settlements.invoke_edit_item(0, "300.00".into());
        desk.retry(
            OperationKind::Collection,
            |app| app.global::<Settlements>().invoke_post(),
            |app| app.global::<Settlements>().get_errors().form,
            |app| app.global::<Settlements>().get_recent_rows().row_count() == 1,
        );
        wait_until(app, |app| {
            app.global::<Settlements>().get_items().row_count() == 0
        });
        settlements.set_mode_index(2);
        settlements.invoke_edited("mode".into());
        settlements.set_date("2026-01-21".into());
        settlements.set_to_account_index(1);
        settlements.set_amount("50.00".into());
        settlements.invoke_edited("to_account".into());
        desk.retry(
            OperationKind::Transfer,
            |app| app.global::<Settlements>().invoke_post(),
            |app| app.global::<Settlements>().get_errors().form,
            |app| app.global::<Settlements>().get_recent_rows().row_count() == 1,
        );

        desk.account_in("Dólares", "USD");
        settlements.set_mode_index(3);
        settlements.invoke_edited("mode".into());
        wait_until(app, |app| {
            app.global::<Settlements>().get_account_names().row_count() == 3
        });
        let names = settlements.get_account_names();
        let index = names.iter().position(|name| name.starts_with("Dólares"));
        settlements.set_account_index(index.unwrap() as i32);
        settlements.invoke_edited("account".into());
        settlements.set_date("2026-01-22".into());
        settlements.set_amount("10.00".into());
        settlements.set_rate("18.50".into());
        {
            let rate = &mut desk.controller.lock().settlements.rate;
            let ticket = rate.ask().ticket;
            assert!(rate.accept(ticket, ""));
        }
        desk.retry(
            OperationKind::OwnerContribution,
            |app| app.global::<Settlements>().invoke_post(),
            |app| app.global::<Settlements>().get_errors().form,
            |app| app.global::<Settlements>().get_recent_rows().row_count() == 1,
        );
        desk.controller.shutdown();
    });
}

#[test]
fn collection_with_a_lost_answer_survives_leaving_its_screen() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let service = desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        desk.document(DocumentKind::Sale, service, "3", "");
        let settlements = desk.app.global::<Settlements>();
        let post = |app: &AppWindow| app.global::<Settlements>().invoke_post();
        let error = |app: &AppWindow| app.global::<Settlements>().get_errors().form;
        let one_recent =
            |app: &AppWindow| app.global::<Settlements>().get_recent_rows().row_count() == 1;
        desk.open("settlements");
        wait_until(&desk.app, |app| {
            app.global::<Settlements>().get_items().row_count() == 1
        });
        settlements.set_date("2026-01-20".into());
        settlements.invoke_edit_item(0, "300.00".into());
        desk.lose(post, error);
        desk.open("sales");
        desk.open("settlements");
        wait_until(&desk.app, one_recent);
        assert_eq!(
            settlements.get_items().row_data(0).unwrap().amount,
            "300.00"
        );

        settlements.invoke_clear();
        wait_until(&desk.app, |app| {
            app.global::<Settlements>().get_items().row_count() == 0
        });
        desk.controller.shutdown();
    });
}

#[test]
fn a_refusal_of_the_data_does_not_settle_the_earlier_try() {
    on_ui_thread(|| {
        let desk = Desk::new();
        desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        desk.app.show().unwrap();
        desk.type_sale("1,800.00");
        desk.lose(post_document_form, document_error);
        for _ in 0..2 {
            desk.proxy.refuse_next(422);
            desk.post(post_document_form);
            assert_eq!(document_error(&desk.app), "unconfirmed_refused");
        }
        assert!(visible_text(
            &desk.app,
            "The server did not accept the data: date: out of range. We still do not know if your earlier try was recorded: fix the data here and post it again, and it will not be recorded twice. If you type it on an empty form, it could be."
        ));
        desk.post(post_document_form);
        assert_eq!(document_error(&desk.app), "");
        desk.replayed();
        assert_eq!(desk.recorded(OperationKind::Sale), 1);

        desk.type_sale("90.00");
        desk.proxy.refuse_next(422);
        desk.post(post_document_form);
        assert_eq!(document_error(&desk.app), "validation_error");
        desk.controller.shutdown();
    });
}

#[test]
fn edited_form_points_at_operations_until_it_is_cleared() {
    on_ui_thread(|| {
        let desk = Desk::new();
        desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        let documents = desk.app.global::<Documents>();
        desk.app.show().unwrap();
        desk.type_sale("1,800.00");
        desk.lose(post_document_form, document_error);
        assert!(visible_text(&desk.app, UNKNOWN));
        assert!(!visible_text(&desk.app, "Open Operations"));

        documents.invoke_edit_line(0, "unit_price".into(), "1,900.00".into());
        for _ in 0..2 {
            desk.post(post_document_form);
            assert_eq!(document_error(&desk.app), "idempotency_key_reused");
        }
        assert!(visible_text(&desk.app, REUSED));
        assert_eq!(desk.recorded(OperationKind::Sale), 1);
        press(&desk.app, "Open Operations");
        assert_eq!(desk.app.get_current_screen(), "operations");
        wait_until(&desk.app, |app| {
            app.global::<Operations>().get_rows().row_count() == 1
        });

        desk.open("sales");
        assert_eq!(
            documents.get_lines().row_data(0).unwrap().unit_price,
            "1,900.00"
        );
        documents.invoke_edit_line(0, "unit_price".into(), "1,800.00".into());
        desk.post(post_document_form);
        assert_eq!(document_error(&desk.app), "");
        assert_eq!(desk.recorded(OperationKind::Sale), 1);
        desk.controller.shutdown();
    });
}

#[test]
fn clearing_the_form_makes_a_new_key() {
    on_ui_thread(|| {
        let desk = Desk::new();
        desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        desk.type_sale("1,800.00");
        desk.lose(post_document_form, document_error);
        desk.app.global::<Documents>().invoke_clear();
        desk.type_sale("1,800.00");
        desk.post(post_document_form);
        let posts = desk.proxy.take_posts();
        assert_ne!(posts[0].key, posts[1].key);
        assert_eq!(desk.recorded(OperationKind::Sale), 2);

        desk.type_sale("1,800.00");
        desk.proxy.lose_next();
        post_document_form(&desk.app);
        desk.open("expenses");
        wait_until(&desk.app, |app| !app.get_busy());
        assert_eq!(desk.app.get_toast_code(), "unconfirmed_kept");
        assert_eq!(document_error(&desk.app), "");
        desk.controller.shutdown();
    });
}

#[test]
fn unanswered_cancellation_opens_the_corrected_form_when_retried() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let service = desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        desk.document(DocumentKind::Sale, service, "3", "Ana");
        desk.document(DocumentKind::Sale, service, "1", "Beto");
        let operations = desk.app.global::<Operations>();
        let confirm = |app: &AppWindow| app.global::<Operations>().invoke_confirm();

        desk.ask_to_correct("Ana");
        desk.proxy.lose_next();
        desk.post(confirm);
        assert_eq!(operations.get_errors().form, "cancel_unconfirmed");
        assert_eq!(desk.app.get_current_screen(), "operations");
        assert_eq!(operations.get_blocked(), "");

        desk.ask_to_correct("Beto");
        assert_eq!(operations.get_errors().form, "");
        desk.open("sales");
        desk.ask_to_correct("Ana");
        assert_eq!(operations.get_confirming(), "correct");
        desk.post(confirm);
        desk.replayed();
        assert_eq!(desk.recorded(OperationKind::Cancellation), 1);
        wait_until(&desk.app, |app| {
            app.get_current_screen() == "sales" && app.global::<Documents>().get_memo() == "Ana"
        });

        desk.lose(post_document_form, document_error);
        desk.open_documents("expenses");
        desk.open("sales");
        wait_until(&desk.app, |app| {
            app.global::<Documents>().get_memo() == "Ana"
        });
        assert_eq!(document_error(&desk.app), "unconfirmed");
        desk.post(post_document_form);
        desk.replayed();
        assert_eq!(desk.recorded(OperationKind::Sale), 3);
        assert_eq!(desk.controller.pending_correction(), None);
        desk.controller.shutdown();
    });
}

pub(super) fn settlement_error(app: &AppWindow) -> SharedString {
    app.global::<Settlements>().get_errors().form
}

pub(super) fn post_settlement_form(app: &AppWindow) {
    app.global::<Settlements>().invoke_post();
}

#[test]
fn collection_reloaded_while_it_is_sent_is_retried_as_it_was() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let service = desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        desk.document(DocumentKind::Sale, service, "3", "");
        let settlements = desk.app.global::<Settlements>();
        desk.open("settlements");
        wait_until(&desk.app, |app| {
            app.global::<Settlements>().get_items().row_count() == 1
        });
        settlements.set_date("2026-01-20".into());
        settlements.invoke_edit_item(0, "200.00".into());
        let release = desk.send_and_hold(post_settlement_form);
        desk.open("sales");
        desk.open("settlements");
        wait_until(&desk.app, |app| {
            app.global::<Settlements>().get_recent_rows().row_count() == 1
        });
        desk.release(release);
        assert_eq!(settlement_error(&desk.app), "unconfirmed");
        assert_eq!(desk.app.get_toast_code(), "");
        desk.post(post_settlement_form);
        assert_eq!(settlement_error(&desk.app), "");
        desk.replayed();
        assert_eq!(desk.recorded(OperationKind::Collection), 1);
        wait_until(&desk.app, |app| {
            let item = app.global::<Settlements>().get_items().row_data(0);
            item.is_some_and(|item| item.outstanding == "100.00")
        });
        desk.controller.shutdown();
    });
}

#[test]
fn disposal_reloaded_while_it_is_sent_is_retried_as_it_was() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let app = &desk.app;
        let assets = app.global::<FixedAssets>();
        let post = |app: &AppWindow| app.global::<FixedAssets>().invoke_post();
        desk.open("fixed_assets");
        wait_until(app, |app| {
            app.global::<FixedAssets>().get_category_names().row_count() == 5
        });
        assets.set_date("2026-01-12".into());
        assets.set_in_service_date("2026-01-12".into());
        assets.set_name("Camioneta".into());
        assets.set_subtotal("300,000.00".into());
        desk.post(post);
        desk.proxy.take_posts();
        wait_until(app, |app| {
            app.global::<FixedAssets>().get_asset_names().row_count() == 2
        });
        assets.set_mode_index(1);
        assets.set_disposal_date("2026-01-20".into());
        assets.set_outcome_index(1);
        assets.set_asset_index(1);
        assets.invoke_edited("mode".into());
        let release = desk.send_and_hold(post);
        desk.open("sales");
        let suppliers = desk.new_supplier();
        desk.open("fixed_assets");
        wait_until(app, move |app| {
            app.global::<FixedAssets>().get_contact_names().row_count() == suppliers + 1
        });
        desk.release(release);
        assert_eq!(assets.get_disposal_errors().form, "unconfirmed");
        assets.set_mode_index(0);
        assets.invoke_edited("mode".into());
        assets.set_mode_index(1);
        assets.invoke_edited("mode".into());
        assert_eq!(assets.get_disposal_errors().form, "unconfirmed");
        desk.post(post);
        assert_eq!(assets.get_disposal_errors().form, "");
        assert_eq!(assets.get_result_asset(), "Camioneta");
        desk.replayed();
        assert_eq!(desk.recorded(OperationKind::AssetDisposal), 1);
        desk.controller.shutdown();
    });
}

#[test]
fn lost_answer_of_a_form_off_screen_sends_the_user_back_to_it() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let service = desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        desk.document(DocumentKind::Sale, service, "3", "");
        desk.app.show().unwrap();
        desk.open("settlements");
        wait_until(&desk.app, |app| {
            app.global::<Settlements>().get_items().row_count() == 1
        });
        let settlements = desk.app.global::<Settlements>();
        settlements.set_date("2026-01-20".into());
        settlements.invoke_edit_item(0, "300.00".into());
        let release = desk.send_and_hold(post_settlement_form);
        desk.open_documents("sales");
        desk.release(release);
        assert_eq!(desk.app.get_toast_code(), "unconfirmed_kept");
        assert!(!visible_text(&desk.app, UNKNOWN));
        assert!(visible_text(
            &desk.app,
            "We do not know if it was recorded. Go back to Collections and payments and post it again: it will not be recorded twice."
        ));
        desk.open("dashboard");
        assert_eq!(desk.app.get_toast_code(), "unconfirmed_kept");
        desk.open("settlements");
        assert_eq!(desk.app.get_toast_code(), "");
        assert_eq!(settlement_error(&desk.app), "unconfirmed");
        desk.post(post_settlement_form);
        desk.replayed();
        assert_eq!(desk.app.get_toast_code(), "");

        desk.app.set_toast_detail("settlements".into());
        desk.app.set_toast_code("period_closed".into());
        desk.open("sales");
        desk.open("settlements");
        assert_eq!(desk.app.get_toast_code(), "period_closed");
        desk.controller.shutdown();
    });
}

#[test]
fn doubt_stays_on_the_form_until_the_server_settles_it() {
    on_ui_thread(|| {
        let desk = Desk::new();
        desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        let documents = desk.app.global::<Documents>();
        desk.type_sale("1,800.00");
        desk.lose(post_document_form, document_error);
        desk.refuse(503, post_document_form, document_error);
        desk.refuse(429, post_document_form, document_error);
        documents.invoke_edit_line(0, "quantity".into(), "".into());
        desk.post(post_document_form);
        let line = documents.get_lines().row_data(0).unwrap();
        assert_eq!(line.quantity_error, "required");
        assert_eq!(document_error(&desk.app), "unconfirmed");

        documents.invoke_edit_line(0, "quantity".into(), "2".into());
        desk.post(post_document_form);
        assert_eq!(document_error(&desk.app), "idempotency_key_reused");
        documents.invoke_edit_line(0, "quantity".into(), "".into());
        desk.post(post_document_form);
        assert_eq!(document_error(&desk.app), "idempotency_key_reused");
        documents.invoke_edit_line(0, "quantity".into(), "1".into());
        desk.post(post_document_form);
        assert_eq!(document_error(&desk.app), "");
        assert_eq!(desk.recorded(OperationKind::Sale), 1);
        desk.controller.shutdown();
    });
}

#[test]
fn late_answer_leaves_another_asset_on_the_form_alone() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let assets = desk.app.global::<FixedAssets>();
        let post = |app: &AppWindow| app.global::<FixedAssets>().invoke_post();
        desk.open("fixed_assets");
        wait_until(&desk.app, |app| {
            app.global::<FixedAssets>().get_category_names().row_count() == 5
        });
        for lost in [true, false] {
            assets.set_date("2026-01-12".into());
            assets.set_in_service_date("2026-01-12".into());
            assets.set_name("Camioneta".into());
            assets.set_subtotal("300,000.00".into());
            let release = desk.send_and_hold(post);
            if !lost {
                desk.proxy.answer_next();
            }
            desk.controller.lock().fixed_assets.purchase_key.renew();
            assets.set_name("Laptop".into());
            desk.release(release);
            assert_eq!(assets.get_name(), "Laptop");
            assert_eq!(assets.get_errors().form, "");
            let toast = if lost { "unconfirmed_gone" } else { "" };
            assert_eq!(desk.app.get_toast_code(), toast);
            desk.app.set_toast_code("".into());
            desk.proxy.take_posts();
        }
        wait_until(&desk.app, |app| {
            app.global::<FixedAssets>().get_asset_rows().row_count() == 2
        });
        desk.controller.shutdown();
    });
}

#[test]
fn toast_of_a_parked_sale_stays_until_its_screen_opens() {
    on_ui_thread(|| {
        let desk = Desk::new();
        desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        desk.type_sale("1,800.00");
        let release = desk.send_and_hold(post_document_form);
        desk.open("dashboard");
        desk.release(release);
        assert_eq!(desk.app.get_toast_code(), "unconfirmed_kept");
        desk.open("expenses");
        assert_eq!(desk.app.get_toast_code(), "unconfirmed_kept");
        desk.open("sales");
        assert_eq!(desk.app.get_toast_code(), "");
        assert_eq!(document_error(&desk.app), "unconfirmed");
        desk.controller.shutdown();
    });
}

#[test]
fn toast_of_an_unanswered_cancellation_goes_once_it_is_answered() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let service = desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        desk.document(DocumentKind::Sale, service, "3", "Ana");
        let operations = desk.app.global::<Operations>();
        let confirm = |app: &AppWindow| app.global::<Operations>().invoke_confirm();
        desk.ask_to_correct("Ana");
        operations.invoke_ask("cancel".into());
        let release = desk.send_and_hold(confirm);
        desk.open("sales");
        desk.release(release);
        assert_eq!(desk.app.get_toast_code(), "cancel_unconfirmed");
        desk.open("operations");
        wait_until(&desk.app, |app| {
            app.global::<Operations>().get_errors().form == "cancel_unconfirmed"
        });
        operations.invoke_ask("cancel".into());
        desk.post(confirm);
        desk.replayed();
        assert_eq!(desk.app.get_toast_code(), "");
        desk.controller.shutdown();
    });
}

impl Desk {
    fn load_opening_of(&self, products: &[Uuid]) {
        let form = OpeningForm {
            date: "2025-12-31".into(),
            memo: "Apertura".into(),
            money: Vec::new(),
            stock: products
                .iter()
                .map(|id| OpeningStockForm {
                    product_id: Some(*id),
                    quantity: "10".into(),
                    cost: "10.00".into(),
                    serials: Vec::new(),
                })
                .collect(),
            open_items: Vec::new(),
            assets: Vec::new(),
        };
        self.run(async {
            let products = self.client.products().await.unwrap().products;
            let base = Currency::parse("MXN").unwrap();
            post_opening(&self.client, DraftKey::new(), &form, base, &[], &products)
                .await
                .unwrap();
        });
    }

    fn start_opening_cost(&self) {
        self.open("operations");
        wait_until(&self.app, |app| {
            app.global::<Operations>().get_rows().row_count() > 0
        });
        let operations = self.app.global::<Operations>();
        let last = operations.get_rows().row_count() - 1;
        operations.invoke_select_row(last as i32);
        wait_until(&self.app, |app| {
            app.global::<Operations>().get_corrects_cost()
        });
        self.app.global::<OpeningCost>().invoke_start();
        assert!(self.app.global::<OpeningCost>().get_open());
    }
}

fn post_opening_cost_form(app: &AppWindow) {
    app.global::<OpeningCost>().invoke_post();
}

fn opening_cost_error(app: &AppWindow) -> SharedString {
    app.global::<OpeningCost>().get_errors().form
}

#[test]
fn the_opening_cost_form_keeps_its_key() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let flour = desk.product("Harina", ProductKind::Resale);
        desk.load_opening_of(&[flour]);
        let start = today();
        desk.start_opening_cost();
        let screen = desk.app.global::<OpeningCost>();
        screen.invoke_edit_cost(0, "180.00".into());
        desk.retry(
            OperationKind::CostCorrection,
            post_opening_cost_form,
            opening_cost_error,
            |app| app.global::<Operations>().get_rows().row_count() == 2,
        );
        assert!(!screen.get_open());
        let recorded = screen.get_recorded();
        assert!(recorded == start || recorded == today());

        desk.start_opening_cost();
        wait_until(&desk.app, |app| {
            let line = app.global::<OpeningCost>().get_lines().row_data(0);
            line.is_some_and(|line| line.current == "180.00")
        });
        screen.invoke_edit_cost(0, "200.00".into());
        desk.lose(post_opening_cost_form, opening_cost_error);
        screen.invoke_edit_cost(0, "250.00".into());
        desk.post(post_opening_cost_form);
        assert_eq!(opening_cost_error(&desk.app), "idempotency_key_reused");
        desk.app.global::<Forms>().invoke_open_operations();
        assert!(!screen.get_open());
        screen.invoke_start();
        assert_eq!(opening_cost_error(&desk.app), "idempotency_key_reused");
        wait_until(&desk.app, |app| {
            app.global::<Operations>().get_rows().row_count() == 3
        });
        screen.invoke_clear();
        assert_eq!(opening_cost_error(&desk.app), "");
        assert_eq!(screen.get_lines().row_data(0).unwrap().cost, "");
        desk.controller.shutdown();
    });
}

#[test]
fn an_opening_cost_answered_on_another_screen() {
    on_ui_thread(|| {
        let desk = Desk::new();
        let flour = desk.product("Harina", ProductKind::Resale);
        desk.load_opening_of(&[flour]);
        desk.start_opening_cost();
        let screen = desk.app.global::<OpeningCost>();
        screen.invoke_edit_cost(0, "180.00".into());

        let release = desk.send_and_hold(post_opening_cost_form);
        desk.open("products");
        desk.release(release);
        assert_eq!(desk.app.get_toast_code(), "unconfirmed_kept");
        assert_eq!(desk.app.get_toast_detail(), "operations");
        desk.open("operations");
        assert_eq!(desk.app.get_toast_code(), "");
        assert_eq!(opening_cost_error(&desk.app), "unconfirmed");
        assert_eq!(screen.get_lines().row_data(0).unwrap().cost, "180.00");

        desk.proxy.take_posts();
        let release = desk.proxy.hold_next();
        post_opening_cost_form(&desk.app);
        let proxy = desk.proxy.clone();
        wait_until(&desk.app, move |_| proxy.answered() == 1);
        let catalogs = desk.app.global::<Catalogs>();
        let epoch = catalogs.get_selection_epoch();
        desk.open("products");
        wait_until(&desk.app, move |app| {
            app.global::<Catalogs>().get_selection_epoch() != epoch
        });
        assert_eq!(catalogs.get_active_rows().row_count(), 1);
        let epoch = catalogs.get_selection_epoch();
        desk.release(release);
        assert_eq!(desk.app.get_toast_code(), "");
        wait_until(&desk.app, move |app| {
            app.global::<Catalogs>().get_selection_epoch() != epoch
        });
        desk.open("operations");
        assert!(!screen.get_open());
        assert_eq!(desk.recorded(OperationKind::CostCorrection), 1);
        desk.controller.shutdown();
    });
}
