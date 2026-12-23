use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use gridflow_api::migrate::MigrateProgress;
use gridflow_store::{OperationKind, ProductKind, Role};
use slint::{ComponentHandle, Model, SharedString};
use uuid::Uuid;

use super::Screen;
use super::catalogs::{MoneyAccountForm, update_money_account};
use super::documents::DocumentKind;
use super::retry_tests::{
    Desk, document_error, post_document_form, post_settlement_form, settlement_error,
};
use super::users::{UserForm, change_role, create_user};
use crate::files::FilePicker;
use crate::prefs::Mode;
use crate::ui_common::{on_ui_thread, visible_text, wait_for, wait_until};
use crate::{
    Adjustments, AppWindow, Credits, Documents, FixedAssets, Maintenance, OpeningWizard,
    Operations, Orders, Reports, Settings, Settlements, StartupScreen, Users,
};

pub(super) const PASSWORD: &str = "correct horse battery";
const WAITING: &str = "Your corrected operation is waiting. This is another one you had not recorded, so it was left as it is: record it or clear it, and the corrected one opens here.";

impl Desk {
    fn shop() -> Desk {
        let desk = Desk::new();
        desk.product("Afilado", ProductKind::Service);
        desk.account("Caja");
        desk
    }

    fn expire(&self) {
        self.run(self.client.logout()).unwrap();
        self.app.invoke_refresh();
        wait_for(&self.app, StartupScreen::Login);
        assert_eq!(self.app.get_login_notice(), "session_ended");
        assert!(!self.app.get_busy());
    }

    fn sign_in(&self, username: &str) {
        self.app.set_login_username(username.into());
        self.app.set_login_password(PASSWORD.into());
        self.app.invoke_submit_login();
        wait_for(&self.app, StartupScreen::Ready);
        self.through.set_token(self.client.token());
        let mut inner = self.controller.lock();
        inner.session.as_mut().unwrap().client = self.through.clone();
    }

    fn colleague(&self, username: &str, role: Role) -> Uuid {
        let form = UserForm {
            username: username.into(),
            display_name: username.into(),
            password: PASSWORD.into(),
            password_again: PASSWORD.into(),
            role,
        };
        self.run(create_user(&self.client, &form)).unwrap().id
    }

    fn correct(&self, memo: &'static str) {
        self.ask_to_correct(memo);
        let operations = self.app.global::<Operations>();
        assert_eq!(operations.get_confirming(), "correct");
        operations.invoke_confirm();
        wait_until(&self.app, |app| {
            !app.get_busy() && app.get_current_screen() != "operations"
        });
    }

    fn retry_last(&self, press: impl Fn(&AppWindow)) {
        self.proxy.take_posts();
        self.post(press);
        let posts = self.proxy.take_posts();
        assert!(posts.len() == 1 && posts[0].replayed, "{posts:?}");
    }

    fn holds(&self, text: &str) -> bool {
        let inner = self.controller.lock();
        [
            format!("{:?}", inner.documents),
            format!("{:?}", inner.settlements),
            format!("{:?}", inner.operations),
        ]
        .iter()
        .any(|data| data.contains(text))
    }

    fn type_transfer(&self, memo: &str) {
        let settlements = self.app.global::<Settlements>();
        settlements.set_mode_index(2);
        settlements.invoke_edited("mode".into());
        settlements.set_date("2026-01-21".into());
        settlements.set_to_account_index(1);
        settlements.set_amount("50.00".into());
        settlements.set_memo(memo.into());
        settlements.invoke_edited("to_account".into());
    }

    fn contribute(&self, memo: &str) {
        let settlements = self.app.global::<Settlements>();
        settlements.set_mode_index(3);
        settlements.invoke_edited("mode".into());
        settlements.set_date("2026-01-22".into());
        settlements.set_amount("10.00".into());
        settlements.set_memo(memo.into());
        self.post(post_settlement_form);
        assert_eq!(settlement_error(&self.app), "");
        assert_eq!(settlements.get_memo(), "");
    }

    fn open_settlements_with_accounts(&self) {
        self.open_settlements_with_accounts_of(2);
    }

    fn open_settlements_with_accounts_of(&self, count: usize) {
        self.open("settlements");
        wait_until(&self.app, move |app| {
            app.global::<Settlements>().get_account_names().row_count() == count
        });
    }

    fn open_settlements_with_one_item(&self) {
        self.open("settlements");
        wait_until(&self.app, |app| {
            app.global::<Settlements>().get_items().row_count() == 1
        });
    }

    fn open_assets(&self) {
        self.open("fixed_assets");
        wait_until(&self.app, |app| {
            app.global::<FixedAssets>().get_category_names().row_count() == 5
        });
    }

    fn type_asset(&self, name: &str) {
        let assets = self.app.global::<FixedAssets>();
        assets.set_date("2026-01-12".into());
        assets.set_in_service_date("2026-01-12".into());
        assets.set_name(name.into());
        assets.set_memo(name.into());
        assets.set_subtotal("300,000.00".into());
    }

    fn type_disposal(&self, asset: &str, memo: &str) {
        let assets = self.app.global::<FixedAssets>();
        let index = assets
            .get_asset_names()
            .iter()
            .position(|name| name == asset);
        assets.set_mode_index(1);
        assets.set_disposal_date("2026-01-20".into());
        assets.set_outcome_index(1);
        assets.set_asset_index(index.unwrap() as i32);
        assets.set_disposal_memo(memo.into());
        assets.invoke_edited("mode".into());
    }
}

fn price(app: &AppWindow) -> SharedString {
    let line = app.global::<Documents>().get_lines().row_data(0);
    line.map(|line| line.unit_price).unwrap_or_default()
}

fn post_asset_form(app: &AppWindow) {
    app.global::<FixedAssets>().invoke_post();
}

#[test]
fn typed_sale_survives_an_expired_session() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let documents = desk.app.global::<Documents>();
        desk.open_documents("expenses");
        documents.invoke_edit_line(0, "description".into(), "Renta".into());
        desk.type_sale("1,800.00");
        documents.set_memo("Ana".into());
        let sent = desk.send_and_hold(post_document_form);
        desk.expire();
        sent.send(()).unwrap();
        desk.app.invoke_switch_language("es".into());
        desk.app.invoke_switch_language("en".into());
        desk.sign_in("daniel");
        assert_eq!(desk.app.get_current_screen(), "sales");
        assert_eq!(documents.get_memo(), "Ana");
        assert_eq!(price(&desk.app), "1,800.00");
        assert_eq!(document_error(&desk.app), "unconfirmed");
        desk.post(post_document_form);
        assert_eq!(document_error(&desk.app), "");
        desk.replayed();
        assert_eq!(desk.recorded(OperationKind::Sale), 1);

        desk.type_sale("90.00");
        desk.expire();
        desk.sign_in("daniel");
        assert_eq!(price(&desk.app), "90.00");
        assert_eq!(document_error(&desk.app), "");
        desk.post(post_document_form);
        assert_eq!(desk.recorded(OperationKind::Sale), 2);
        desk.open_documents("expenses");
        let line = documents.get_lines().row_data(0).unwrap();
        assert_eq!(line.description, "Renta");
        desk.controller.shutdown();
    });
}

#[test]
fn every_form_off_screen_survives_an_expired_session() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        desk.account("Banco");
        desk.open("adjustments");
        app.global::<Adjustments>().set_memo("Merma".into());
        desk.open("production");
        app.global::<Orders>().set_memo("Pan".into());
        desk.open("opening");
        app.global::<OpeningWizard>().set_memo("Apertura".into());
        desk.open_assets();
        desk.type_asset("Horno");
        desk.lose(post_asset_form, |app| {
            app.global::<FixedAssets>().get_errors().form
        });
        desk.open_settlements_with_accounts();
        desk.type_transfer("Traspaso");
        desk.open("dashboard");
        desk.expire();
        assert_eq!(app.get_toast_code(), "");
        desk.sign_in("daniel");
        assert_eq!(app.get_toast_code(), "unconfirmed_forms");
        assert_eq!(
            app.get_toast_detail(),
            "Fixed assets (Fixed asset purchase)"
        );
        desk.open("adjustments");
        assert_eq!(app.global::<Adjustments>().get_memo(), "Merma");
        desk.open("production");
        assert_eq!(app.global::<Orders>().get_memo(), "Pan");
        desk.open("opening");
        assert_eq!(app.global::<OpeningWizard>().get_memo(), "Apertura");
        desk.open("settlements");
        let settlements = app.global::<Settlements>();
        assert_eq!(settlements.get_memo(), "Traspaso");
        assert_eq!(settlements.get_to_account_index(), 1);
        desk.open("fixed_assets");
        assert_eq!(app.get_toast_code(), "");
        desk.post(post_asset_form);
        desk.replayed();
        assert_eq!(desk.recorded(OperationKind::AssetPurchase), 1);
        desk.controller.shutdown();
    });
}

#[test]
fn another_user_does_not_see_the_form() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        let service = desk.product("Pintura", ProductKind::Service);
        desk.document(DocumentKind::Sale, service, "1", "Beto");
        desk.colleague("ana", Role::Bookkeeper);
        let documents = app.global::<Documents>();
        desk.open_documents("sales");
        documents.set_memo("Secreto".into());
        desk.correct("Beto");
        wait_until(app, |app| {
            app.global::<Documents>().get_correction_waiting()
        });
        desk.open_documents("purchases");
        documents.set_memo("Secreto".into());
        desk.open("settlements");
        app.global::<Settlements>().set_memo("Secreto".into());
        desk.type_sale("77.00");
        desk.proxy.take_posts();
        let sent = desk.send_and_hold(post_document_form);

        desk.expire();
        assert!(desk.holds("Secreto") && desk.holds("Beto"));
        desk.sign_in("ana");
        assert!(!desk.holds("Secreto") && !desk.holds("Beto"));
        assert_eq!(app.get_current_screen(), "dashboard");
        assert_eq!(desk.controller.pending_correction(), None);
        assert!(!documents.get_correction_waiting());
        assert_eq!(documents.get_product_names().row_count(), 0);
        assert_eq!(documents.get_recent_rows().row_count(), 0);
        assert_eq!(app.global::<Operations>().get_rows().row_count(), 0);
        sent.send(()).unwrap();
        for screen in ["sales", "purchases", "settlements"] {
            desk.open(screen);
            assert_eq!(documents.get_memo(), "", "{screen}");
            assert_eq!(price(app), "", "{screen}");
            assert_eq!(document_error(app), "", "{screen}");
        }
        assert_eq!(app.global::<Settlements>().get_memo(), "");
        wait_until(app, |app| {
            app.global::<Settlements>().get_items().row_count() == 1
        });
        assert_eq!(app.get_toast_code(), "");
        assert_eq!(app.get_warnings().row_count(), 0);
        assert!(!app.get_busy());

        desk.expire();
        desk.sign_in("daniel");
        desk.open("sales");
        assert_eq!(documents.get_memo(), "");
        desk.controller.shutdown();
    });
}

#[test]
fn the_same_name_on_another_file_does_not_see_the_form() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        desk.type_sale("1,800.00");
        desk.expire();
        let database = desk.dir.path().join("other.db");
        desk.controller.connect(Mode::Local { database });
        wait_for(app, StartupScreen::Setup);
        app.set_setup_business_name("Otra".into());
        app.set_setup_base_currency("MXN".into());
        app.set_setup_username("daniel".into());
        app.set_setup_display_name("Daniel".into());
        app.set_setup_password(PASSWORD.into());
        app.set_setup_password_again(PASSWORD.into());
        app.invoke_submit_setup();
        wait_for(app, StartupScreen::Ready);
        assert_eq!(app.get_current_screen(), "dashboard");
        desk.open("sales");
        assert_eq!(price(app), "");

        app.global::<Documents>().set_memo("Ana".into());
        desk.open("purchases");
        assert!(desk.holds("Ana"));
        desk.controller.lock().forms_owner = None;
        desk.controller.end_session();
        assert!(!desk.holds("Ana"));
        desk.controller.shutdown();
    });
}

#[test]
fn signing_out_discards_the_forms() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        desk.type_sale("1,800.00");
        desk.lose(post_document_form, document_error);
        desk.app.invoke_logout();
        wait_for(&desk.app, StartupScreen::Login);
        assert!(!desk.holds("unconfirmed"));
        desk.sign_in("daniel");
        assert_eq!(desk.app.get_current_screen(), "dashboard");
        assert_eq!(desk.app.get_toast_code(), "");
        desk.open("sales");
        assert_eq!(price(&desk.app), "");
        assert_eq!(document_error(&desk.app), "");
        desk.controller.shutdown();
    });
}

#[test]
fn passwords_typed_do_not_survive_an_expired_session() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let users = desk.app.global::<Users>();
        let tab = desk.app.global::<Maintenance>();
        let settings = desk.app.global::<Settings>();
        users.set_new_password("secret".into());
        users.set_new_password_again("secret".into());
        users.set_reset_password("secret".into());
        users.set_reset_password_again("secret".into());
        tab.set_pg_url("postgres://user:secret@host/db".into());
        settings.set_token("secret".into());
        desk.expire();
        for left in [
            users.get_new_password(),
            users.get_new_password_again(),
            users.get_reset_password(),
            users.get_reset_password_again(),
            tab.get_pg_url(),
            settings.get_token(),
            desk.app.get_login_password(),
        ] {
            assert_eq!(left, "");
        }
        desk.controller.shutdown();
    });
}

#[test]
fn a_user_back_with_less_access_cannot_send_the_form() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        let service = desk.product("Pintura", ProductKind::Service);
        desk.document(DocumentKind::Sale, service, "1", "Beto");
        let ana = desk.colleague("ana", Role::Bookkeeper);
        app.invoke_logout();
        wait_for(app, StartupScreen::Login);
        desk.sign_in("ana");
        desk.correct("Beto");
        wait_until(app, |app| app.global::<Documents>().get_memo() == "Beto");
        desk.lose(post_document_form, document_error);
        desk.expire();
        let owner = desk.client.clone();
        desk.run(owner.login("daniel", PASSWORD)).unwrap();
        desk.run(change_role(&owner, ana, Role::Viewer)).unwrap();
        owner.set_token(None);

        desk.sign_in("ana");
        desk.proxy.take_posts();
        assert_eq!(app.get_current_screen(), "dashboard");
        assert_eq!(app.get_toast_code(), "");
        post_document_form(app);
        assert!(!app.get_busy());
        desk.open("operations");
        let operations = app.global::<Operations>();
        assert_eq!(operations.get_pending_correction(), "");
        operations.invoke_open_pending();
        assert_eq!(app.get_current_screen(), "operations");
        assert!(desk.proxy.take_posts().is_empty());
        desk.controller.shutdown();
    });
}

#[test]
fn a_kept_form_says_what_it_could_not_keep() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        desk.account("Banco");
        let documents = app.global::<Documents>();
        desk.type_sale("1,800.00");
        documents.set_payment_index(0);
        documents.set_account_index(1);
        documents.invoke_header_edited("account".into());
        let accounts = desk.run(desk.client.money_accounts()).unwrap();
        let chosen = documents.get_account_names().row_data(1).unwrap();
        desk.expire();
        let owner = desk.client.clone();
        desk.run(owner.login("daniel", PASSWORD)).unwrap();
        let account = accounts
            .money_accounts
            .iter()
            .find(|account| chosen.starts_with(account.name.as_str()))
            .unwrap();
        let off = MoneyAccountForm {
            name: account.name.clone(),
            kind: account.kind,
            currency: account.currency.code().into(),
            active: false,
        };
        desk.run(update_money_account(&owner, account, &off))
            .unwrap();
        desk.sign_in("daniel");
        wait_until(app, |app| app.get_warnings().row_count() == 1);
        let warning = app.get_warnings().row_data(0).unwrap();
        assert_eq!(warning.code, "form_changed");
        assert_eq!(documents.get_account_names().row_count(), 1);
        assert_eq!(price(app), "1,800.00");
        desk.controller.shutdown();
    });
}

#[test]
fn corrected_sale_waits_for_the_typed_one() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        app.show().unwrap();
        let service = desk.product("Pintura", ProductKind::Service);
        desk.document(DocumentKind::Sale, service, "1", "Ana");
        let documents = app.global::<Documents>();
        let waits = |app: &AppWindow| app.global::<Documents>().get_correction_waiting();
        desk.type_sale("1,800.00");
        desk.lose(post_document_form, document_error);
        desk.correct("Ana");
        wait_until(app, waits);
        assert!(visible_text(app, WAITING));
        assert_eq!(price(app), "1,800.00");
        assert_eq!(document_error(app), "unconfirmed");
        assert_eq!(desk.controller.pending_correction(), Some(Screen::Sales));
        desk.retry_last(post_document_form);
        wait_until(app, |app| app.global::<Documents>().get_memo() == "Ana");
        assert!(!waits(app) && !visible_text(app, WAITING));

        documents.invoke_clear();
        assert_eq!(desk.controller.pending_correction(), None);
        desk.document(DocumentKind::Sale, service, "2", "Beto");
        documents.set_memo("Otra".into());
        desk.open_documents("purchases");
        documents.set_memo("Compra".into());
        desk.correct("Beto");
        wait_until(app, waits);
        assert_eq!(documents.get_memo(), "Otra");
        documents.invoke_clear();
        assert!(!waits(app));
        wait_until(app, |app| app.global::<Documents>().get_memo() == "Beto");
        desk.open("purchases");
        assert_eq!(documents.get_memo(), "Compra");
        desk.controller.shutdown();
    });
}

#[test]
fn corrected_sale_waits_for_an_unanswered_discount() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        let service = desk.product("Pintura", ProductKind::Service);
        desk.document(DocumentKind::Sale, service, "3", "Ana");
        desk.document(DocumentKind::Sale, service, "1", "Beto");
        let credits = app.global::<Credits>();
        let documents = app.global::<Documents>();
        let post = |app: &AppWindow| app.global::<Credits>().invoke_post();
        let error = |app: &AppWindow| app.global::<Credits>().get_errors().form;
        let start = |memo: &'static str| {
            let row_of = move |app: &AppWindow| {
                let rows = app.global::<Documents>().get_recent_rows();
                rows.iter()
                    .position(|cells| cells.row_data(3).is_some_and(|cell| cell.text == memo))
            };
            wait_until(app, move |app| row_of(app).is_some());
            documents.invoke_select_recent(row_of(app).unwrap() as i32);
            documents.invoke_start_credit("discount".into());
            wait_until(app, |app| !app.get_busy());
            assert_eq!(credits.get_mode(), "discount");
        };
        desk.open("sales");
        start("Ana");
        credits.invoke_edit_line(0, "amount".into(), "20.00".into());
        desk.lose(post, error);
        desk.open("purchases");
        assert_eq!(credits.get_mode(), "");
        desk.correct("Beto");
        wait_until(app, |app| {
            app.global::<Documents>().get_correction_waiting()
        });
        assert_eq!(credits.get_mode(), "discount");
        assert_eq!(error(app), "unconfirmed");
        credits.invoke_close();
        wait_until(app, |app| app.global::<Documents>().get_memo() == "Beto");
        documents.invoke_clear();
        start("Ana");
        assert_eq!(error(app), "unconfirmed");
        assert_eq!(credits.get_lines().row_data(0).unwrap().amount, "20.00");
        let epoch = documents.get_selection_epoch();
        desk.retry_last(post);
        assert_eq!(desk.recorded(OperationKind::SaleDiscount), 1);
        wait_until(app, move |app| {
            app.global::<Documents>().get_selection_epoch() != epoch
        });
        start("Ana");
        assert_eq!(credits.get_lines().row_data(0).unwrap().amount, "");
        desk.controller.shutdown();
    });
}

#[test]
fn changing_the_kind_keeps_an_unanswered_document() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        let documents = app.global::<Documents>();
        desk.type_sale("1,800.00");
        desk.lose(post_document_form, document_error);
        desk.open_documents("expenses");
        assert_eq!(document_error(app), "");
        assert_eq!(price(app), "");
        documents.invoke_choose_line(0, "category".into(), 1);
        documents.invoke_edit_line(0, "description".into(), "Renta".into());
        documents.invoke_edit_line(0, "unit_price".into(), "500.00".into());
        documents.set_payment_index(1);
        documents.invoke_header_edited("payment".into());
        let sent = desk.send_and_hold(post_document_form);
        desk.open("sales");
        assert_eq!(price(app), "1,800.00");
        assert_eq!(document_error(app), "unconfirmed");
        desk.release(sent);
        assert_eq!(app.get_toast_detail(), "expenses");
        desk.post(post_document_form);
        assert_eq!(document_error(app), "");
        desk.open("expenses");
        assert_eq!(app.get_toast_code(), "");
        assert_eq!(price(app), "500.00");
        assert_eq!(document_error(app), "unconfirmed");
        desk.post(post_document_form);
        let posts = desk.proxy.take_posts();
        assert_eq!(posts.len(), 4, "{posts:?}");
        assert!(posts[2].replayed && posts[2].key == posts[0].key);
        assert!(posts[3].replayed && posts[3].key == posts[1].key);
        assert_eq!(desk.recorded(OperationKind::Sale), 1);
        assert_eq!(desk.recorded(OperationKind::Expense), 1);
        desk.controller.shutdown();
    });
}

#[test]
fn changing_the_movement_keeps_an_unanswered_one() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        desk.account("Banco");
        let service = desk.product("Pintura", ProductKind::Service);
        desk.document(DocumentKind::Sale, service, "3", "");
        let settlements = app.global::<Settlements>();
        desk.open_settlements_with_one_item();
        settlements.set_date("2026-01-20".into());
        settlements.invoke_edit_item(0, "300.00".into());
        desk.lose(post_settlement_form, settlement_error);
        desk.type_transfer("Traspaso");
        assert_eq!(settlement_error(app), "");
        assert_eq!(settlements.get_items().row_count(), 0);
        let sent = desk.send_and_hold(post_settlement_form);
        settlements.set_mode_index(0);
        settlements.invoke_edited("mode".into());
        assert_eq!(settlement_error(app), "unconfirmed");
        let item = settlements.get_items().row_data(0).unwrap();
        assert_eq!(item.amount, "300.00");
        desk.release(sent);
        assert_eq!(app.get_toast_code(), "unconfirmed_kept");
        desk.post(post_settlement_form);
        assert_eq!(settlement_error(app), "");
        assert_eq!(app.get_toast_code(), "unconfirmed_kept");

        desk.open("dashboard");
        desk.open("settlements");
        assert_eq!(settlements.get_mode(), "transfer");
        assert_eq!(settlements.get_memo(), "Traspaso");
        assert_eq!(settlement_error(app), "unconfirmed");
        assert_eq!(app.get_toast_code(), "");
        desk.post(post_settlement_form);
        let posts = desk.proxy.take_posts();
        assert_eq!(posts.len(), 4, "{posts:?}");
        assert!(posts[2].replayed && posts[2].key == posts[0].key);
        assert!(posts[3].replayed && posts[3].key == posts[1].key);
        assert_eq!(desk.recorded(OperationKind::Collection), 1);
        assert_eq!(desk.recorded(OperationKind::Transfer), 1);
        desk.controller.shutdown();
    });
}

#[test]
fn corrected_settlement_waits_for_the_one_on_the_form() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        app.show().unwrap();
        desk.account("Banco");
        let settlements = app.global::<Settlements>();
        let waits = |app: &AppWindow| app.global::<Settlements>().get_correction_waiting();
        desk.open_settlements_with_accounts();
        desk.contribute("Ana");
        desk.contribute("Beto");

        settlements.set_memo("Escrito".into());
        desk.correct("Ana");
        wait_until(app, waits);
        assert!(visible_text(app, WAITING));
        assert_eq!(settlements.get_memo(), "Escrito");
        settlements.invoke_clear();
        wait_until(app, |app| app.global::<Settlements>().get_memo() == "Ana");
        assert!(!waits(app));

        desk.type_transfer("Traspaso");
        assert_eq!(
            desk.controller.pending_correction(),
            Some(Screen::Settlements)
        );
        desk.open("operations");
        app.global::<Operations>().invoke_open_pending();
        assert_eq!(settlements.get_memo(), "Ana");
        settlements.invoke_clear();
        assert_eq!(desk.controller.pending_correction(), None);

        settlements.set_mode_index(2);
        settlements.invoke_edited("mode".into());
        assert_eq!(settlements.get_memo(), "Traspaso");
        desk.lose(post_settlement_form, settlement_error);
        desk.correct("Beto");
        wait_until(app, waits);
        assert_eq!(settlements.get_mode(), "transfer");
        assert_eq!(settlement_error(app), "unconfirmed");
        desk.retry_last(post_settlement_form);
        wait_until(app, |app| app.global::<Settlements>().get_memo() == "Beto");
        assert_eq!(settlements.get_mode(), "owner_contribution");
        assert_eq!(desk.recorded(OperationKind::Transfer), 1);
        desk.controller.shutdown();
    });
}

#[test]
fn corrected_asset_forms_wait_for_the_ones_on_screen() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        app.show().unwrap();
        let assets = app.global::<FixedAssets>();
        let waits = |app: &AppWindow| app.global::<FixedAssets>().get_correction_waiting();
        desk.open_assets();
        for (count, name) in ["Horno", "Mesa", "Silla"].into_iter().enumerate() {
            desk.type_asset(name);
            desk.post(post_asset_form);
            wait_until(app, move |app| {
                app.global::<FixedAssets>().get_asset_rows().row_count() == count + 1
            });
        }
        desk.type_disposal("Horno", "Venta");
        desk.post(post_asset_form);
        wait_until(app, |app| {
            app.global::<FixedAssets>().get_asset_names().row_count() == 3
        });

        desk.type_disposal("Mesa", "Baja");
        desk.lose(post_asset_form, |app| {
            app.global::<FixedAssets>().get_disposal_errors().form
        });
        desk.correct("Venta");
        wait_until(app, waits);
        assert!(visible_text(app, WAITING));
        assert!(assets.get_disposing());
        assert_eq!(assets.get_disposal_memo(), "Baja");
        assert_eq!(assets.get_disposal_errors().form, "unconfirmed");
        desk.retry_last(post_asset_form);
        wait_until(app, |app| {
            app.global::<FixedAssets>().get_disposal_memo() == "Venta"
        });
        assert!(!waits(app));
        assert_eq!(desk.recorded(OperationKind::AssetDisposal), 2);
        assets.invoke_clear();

        assets.set_mode_index(0);
        assets.invoke_edited("mode".into());
        desk.type_asset("Laptop");
        assets.set_mode_index(1);
        assets.invoke_edited("mode".into());
        desk.correct("Silla");
        wait_until(app, waits);
        assert!(!assets.get_disposing());
        assert_eq!(assets.get_name(), "Laptop");
        assets.invoke_clear();
        wait_until(app, |app| app.global::<FixedAssets>().get_name() == "Silla");
        assert!(!waits(app));
        desk.controller.shutdown();
    });
}

#[test]
fn a_correction_being_sent_survives_an_expired_session() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        let service = desk.product("Pintura", ProductKind::Service);
        desk.document(DocumentKind::Sale, service, "1", "Ana");
        let confirm = |app: &AppWindow| app.global::<Operations>().invoke_confirm();
        desk.ask_to_correct("Ana");
        let sent = desk.send_and_hold(confirm);
        desk.expire();
        sent.send(()).unwrap();
        desk.sign_in("daniel");
        wait_until(app, |app| {
            app.global::<Operations>().get_errors().form == "cancel_unconfirmed"
        });
        app.global::<Operations>().invoke_ask("correct".into());
        desk.post(confirm);
        desk.replayed();
        wait_until(app, |app| app.global::<Documents>().get_memo() == "Ana");
        assert_eq!(desk.recorded(OperationKind::Cancellation), 1);
        desk.controller.shutdown();
    });
}

struct GatedPicker {
    path: PathBuf,
    calls: AtomicUsize,
    gate: Mutex<Receiver<()>>,
}

impl GatedPicker {
    fn answer(&self) -> Option<PathBuf> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.gate.lock().unwrap().recv().ok()?;
        Some(self.path.clone())
    }
}

impl FilePicker for GatedPicker {
    fn save(&self, _: &str) -> Option<PathBuf> {
        self.answer()
    }

    fn open_image(&self) -> Option<PathBuf> {
        self.answer()
    }

    fn open_database(&self) -> Option<PathBuf> {
        None
    }
}

impl Desk {
    fn gated_picker(&self, name: &str) -> (Arc<GatedPicker>, Sender<()>) {
        let (open, gate) = channel();
        let picker = Arc::new(GatedPicker {
            path: self.dir.path().join(name),
            calls: AtomicUsize::new(0),
            gate: Mutex::new(gate),
        });
        self.controller.set_file_picker(picker.clone());
        (picker, open)
    }

    fn wait_asked(&self, picker: &Arc<GatedPicker>) {
        let picker = picker.clone();
        wait_until(&self.app, move |_| picker.calls.load(Ordering::SeqCst) == 1);
    }

    fn open_reports(&self) {
        self.open("reports");
        wait_until(&self.app, |app| app.global::<Reports>().get_loaded());
    }

    fn wait_dropped(&self, picker: &Arc<GatedPicker>) {
        let picker = picker.clone();
        wait_until(&self.app, move |_| Arc::strong_count(&picker) == 3);
    }

    fn switch_off(&self, name: &str) {
        let accounts = self.run(self.client.money_accounts()).unwrap();
        let account = accounts
            .money_accounts
            .iter()
            .find(|account| account.name == name)
            .unwrap();
        let off = MoneyAccountForm {
            name: account.name.clone(),
            kind: account.kind,
            currency: account.currency.code().into(),
            active: false,
        };
        self.run(update_money_account(&self.client, account, &off))
            .unwrap();
    }
}

#[test]
fn a_download_of_another_session_is_never_offered_nor_saved() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        let reports = app.global::<Reports>();
        desk.colleague("ana", Role::Owner);
        desk.open_reports();
        let (picker, open) = desk.gated_picker("abierto.pdf");
        reports.invoke_download_pdf();
        desk.wait_asked(&picker);
        app.invoke_refresh();
        wait_until(app, |app| !app.get_busy());
        open.send(()).unwrap();
        wait_until(app, |app| !app.global::<Reports>().get_downloading());
        assert!(picker.path.exists(), "a refresh is the same session");

        let (picker, open) = desk.gated_picker("ajeno.pdf");
        reports.invoke_download_pdf();
        desk.wait_asked(&picker);
        desk.expire();
        desk.sign_in("ana");
        open.send(()).unwrap();
        wait_until(app, |app| !app.global::<Reports>().get_downloading());
        assert!(!picker.path.exists());

        desk.open_reports();
        let (picker, open) = desk.gated_picker("tarde.pdf");
        open.send(()).unwrap();
        let release = desk.proxy.hold_get("pdf");
        reports.invoke_download_pdf();
        let proxy = desk.proxy.clone();
        wait_until(app, move |_| proxy.holding_get());
        desk.expire();
        desk.sign_in("daniel");
        release.send(()).unwrap();
        wait_until(app, |app| !app.global::<Reports>().get_downloading());
        assert_eq!(picker.calls.load(Ordering::SeqCst), 0);
        assert!(!picker.path.exists());
        assert_eq!(app.get_toast_code(), "");
        desk.controller.shutdown();
    });
}

#[test]
fn a_backup_and_a_logo_of_another_session_are_dropped() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        desk.colleague("ana", Role::Owner);
        let logo = desk.dir.path().join("logo.svg");
        std::fs::write(&logo, r#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="4"><rect width="4" height="4"/></svg>"#).unwrap();

        let (picker, open) = desk.gated_picker("logo.svg");
        app.global::<Settings>().invoke_choose_logo();
        desk.wait_asked(&picker);
        desk.expire();
        desk.sign_in("ana");
        open.send(()).unwrap();
        desk.wait_dropped(&picker);
        let (picker, open) = desk.gated_picker("copia.db");
        app.global::<Maintenance>().invoke_backup();
        desk.wait_asked(&picker);
        desk.expire();
        desk.sign_in("daniel");
        open.send(()).unwrap();
        desk.wait_dropped(&picker);
        assert!(!picker.path.exists());
        assert_eq!(app.global::<Maintenance>().get_backup_status(), "");
        let profile = desk.run(desk.client.business_profile()).unwrap();
        assert!(!profile.has_logo);
        desk.controller.shutdown();
    });
}

#[test]
fn progress_of_another_session_is_not_shown() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let tab = desk.app.global::<Maintenance>();
        desk.colleague("ana", Role::Owner);
        let before = desk.controller.lock().shell_generation;
        desk.controller.show_backup_saving(before);
        assert_eq!(tab.get_backup_status(), "saving");
        desk.controller
            .show_move_progress(before, MigrateProgress::BackingUp);
        assert_ne!(tab.get_move_step(), "");
        desk.expire();
        desk.sign_in("ana");
        assert_eq!(tab.get_backup_status(), "");
        desk.controller.show_backup_saving(before);
        desk.controller
            .show_move_progress(before, MigrateProgress::BackingUp);
        assert_eq!(tab.get_backup_status(), "");
        assert_eq!(tab.get_move_step(), "");
        desk.controller.shutdown();
    });
}

#[test]
fn every_form_in_doubt_is_named_after_an_expired_session() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        desk.account("Banco");
        let service = desk.product("Pintura", ProductKind::Service);
        desk.document(DocumentKind::Sale, service, "3", "Ana");
        let credits = app.global::<Credits>();
        let discount = || {
            wait_until(app, |app| {
                app.global::<Documents>().get_recent_rows().row_count() == 1
            });
            app.global::<Documents>().invoke_select_recent(0);
            app.global::<Documents>()
                .invoke_start_credit("discount".into());
            wait_until(app, |app| !app.get_busy());
            assert_eq!(credits.get_mode(), "discount");
        };
        desk.open("sales");
        discount();
        credits.invoke_edit_line(0, "amount".into(), "20.00".into());
        desk.lose(
            |app| app.global::<Credits>().invoke_post(),
            |app| app.global::<Credits>().get_errors().form,
        );
        credits.invoke_close();
        let settlements = app.global::<Settlements>();
        desk.open_settlements_with_one_item();
        settlements.set_date("2026-01-20".into());
        settlements.invoke_edit_item(0, "100.00".into());
        desk.lose(post_settlement_form, settlement_error);
        desk.type_transfer("Traspaso");

        desk.expire();
        desk.sign_in("daniel");
        assert_eq!(settlements.get_mode(), "transfer");
        assert_eq!(app.get_toast_code(), "unconfirmed_forms");
        assert_eq!(
            app.get_toast_detail(),
            "Sales (Sale discount), Collections and payments (Collection)"
        );
        settlements.set_mode_index(0);
        settlements.invoke_edited("mode".into());
        assert_eq!(settlement_error(app), "unconfirmed");
        assert_eq!(app.get_toast_detail(), "Sales (Sale discount)");
        desk.open("sales");
        assert_eq!(
            app.get_toast_detail(),
            "Sales (Sale discount), Collections and payments (Collection)"
        );
        discount();
        assert_eq!(credits.get_errors().form, "unconfirmed");
        assert_eq!(
            app.get_toast_detail(),
            "Collections and payments (Collection)"
        );
        desk.open("settlements");
        assert_eq!(app.get_toast_detail(), "Sales (Sale discount)");
        app.invoke_switch_language("es".into());
        assert_eq!(app.get_toast_detail(), "Ventas (Descuento sobre venta)");
        app.invoke_switch_language("en".into());
        app.set_toast_code("".into());
        desk.open("dashboard");
        assert_eq!(app.get_toast_code(), "");
        desk.controller.shutdown();
    });
}

fn document_rate(app: &AppWindow) -> SharedString {
    app.global::<Documents>().get_rate()
}

fn settlement_rate(app: &AppWindow) -> SharedString {
    app.global::<Settlements>().get_rate()
}

#[test]
fn a_restored_document_updates_only_a_suggested_rate() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        desk.proxy.suggest_rates();
        let documents = app.global::<Documents>();
        let date = |date: &str| {
            documents.set_date(date.into());
            documents.invoke_header_edited("date".into());
        };
        desk.type_sale("100.00");
        documents.set_currency("USD".into());
        documents.invoke_header_edited("currency".into());
        wait_until(app, |app| document_rate(app) == "18.100000");
        desk.open("expenses");
        desk.open("sales");
        assert_eq!(document_rate(app), "18.100000");
        date("2026-01-11");
        wait_until(app, |app| document_rate(app) == "18.110000");
        desk.open("dashboard");
        desk.open("sales");
        date("2026-01-12");
        wait_until(app, |app| document_rate(app) == "18.120000");

        documents.set_rate("17.50".into());
        documents.invoke_header_edited("rate".into());
        desk.open("expenses");
        desk.open("sales");
        desk.open("dashboard");
        desk.open("sales");
        date("2026-01-13");
        assert_eq!(document_rate(app), "17.50");
        desk.controller.shutdown();
    });
}

#[test]
fn a_restored_settlement_updates_only_a_suggested_rate() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        desk.proxy.suggest_rates();
        desk.account_in("Dólares", "USD");
        let settlements = app.global::<Settlements>();
        let choose = |index: i32| {
            settlements.set_mode_index(index);
            settlements.invoke_edited("mode".into());
        };
        let reopen = || {
            desk.open("dashboard");
            settlements.set_account_names(Default::default());
            desk.open_settlements_with_accounts();
        };
        let date = |date: &str| {
            settlements.set_date(date.into());
            settlements.invoke_edited("date".into());
        };
        desk.open_settlements_with_accounts();
        choose(3);
        let names = settlements.get_account_names();
        let index = names.iter().position(|name| name.starts_with("Dólares"));
        settlements.set_account_index(index.unwrap() as i32);
        settlements.set_amount("10.00".into());
        settlements.invoke_edited("account".into());
        date("2026-01-10");
        wait_until(app, |app| settlement_rate(app) == "18.100000");
        choose(2);
        choose(3);
        assert_eq!(settlement_rate(app), "18.100000");
        date("2026-01-11");
        wait_until(app, |app| settlement_rate(app) == "18.110000");
        reopen();
        date("2026-01-12");
        wait_until(app, |app| settlement_rate(app) == "18.120000");

        settlements.set_rate("17.50".into());
        settlements.invoke_edited("rate".into());
        choose(2);
        choose(3);
        reopen();
        date("2026-01-13");
        assert_eq!(settlement_rate(app), "17.50");
        desk.controller.shutdown();
    });
}

#[test]
fn a_typed_form_that_comes_back_changed_is_not_called_corrected() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        desk.account("Banco");
        let documents = app.global::<Documents>();
        let settlements = app.global::<Settlements>();
        let warned = |app: &AppWindow| {
            let warnings = app.get_warnings();
            let codes: Vec<_> = warnings.iter().map(|warning| warning.code).collect();
            app.set_warnings(Default::default());
            codes
        };
        desk.type_sale("100.00");
        documents.set_payment_index(0);
        let names = documents.get_account_names();
        let index = names.iter().position(|name| name.starts_with("Caja"));
        documents.set_account_index(index.unwrap() as i32);
        documents.invoke_header_edited("account".into());
        desk.open_settlements_with_accounts();
        desk.type_transfer("Traspaso");
        settlements.set_mode_index(3);
        settlements.invoke_edited("mode".into());
        desk.switch_off("Caja");
        desk.open("expenses");
        wait_until(app, |app| {
            app.global::<Documents>().get_account_names().row_count() == 1
        });
        desk.open("sales");
        assert_eq!(warned(app), ["form_changed"]);
        desk.open("settlements");
        wait_until(app, |app| {
            app.global::<Settlements>().get_account_names().row_count() == 1
        });
        settlements.set_mode_index(2);
        settlements.invoke_edited("mode".into());
        assert_eq!(warned(app), ["form_changed"]);
        desk.controller.shutdown();
    });
}

#[test]
fn the_reminder_drops_a_form_when_its_answer_arrives() {
    on_ui_thread(|| {
        let desk = Desk::shop();
        let app = &desk.app;
        desk.open_settlements_with_accounts_of(1);
        let settlements = app.global::<Settlements>();
        settlements.set_mode_index(3);
        settlements.invoke_edited("mode".into());
        settlements.set_date("2026-01-22".into());
        settlements.set_amount("10.00".into());
        desk.lose(post_settlement_form, settlement_error);
        desk.type_sale("90.00");
        desk.lose(post_document_form, document_error);
        desk.open("dashboard");
        desk.expire();
        desk.sign_in("daniel");
        let both = "Sales, Collections and payments (Owner contribution)";
        assert_eq!(app.get_toast_code(), "unconfirmed_forms");
        assert_eq!(app.get_toast_detail(), both);

        desk.open_documents("sales");
        let sent = desk.proxy.hold_next();
        post_document_form(app);
        desk.open("dashboard");
        app.set_toast_detail(both.into());
        app.set_toast_code("unconfirmed_forms".into());
        sent.send(()).unwrap();
        wait_until(app, |app| !app.get_busy());
        wait_until(app, |app| {
            app.get_toast_detail() == "Collections and payments (Owner contribution)"
        });
        assert_eq!(app.get_toast_code(), "unconfirmed_forms");

        desk.open("settlements");
        app.set_toast_detail("settlements".into());
        app.set_toast_code("unconfirmed_kept".into());
        desk.post(post_settlement_form);
        wait_until(app, |app| app.get_toast_code() == "");
        desk.controller.shutdown();
    });
}
