//! Closing GridFlow (spec §18, item 66): the window's close button, and on a Mac also Cmd+Q, Quit in
//! the Dock and the end of the session (`crate::mac_quit`).
//!
//! The forms live in memory only, so closing asks first when something typed is not saved, or when
//! nobody knows whether a form was recorded: that form holds the key that keeps it from being
//! recorded twice. With nothing to lose, nothing is asked. The updates panel names the same forms.

use gridflow_store::OperationKind;
use slint::ComponentHandle;

use super::{Controller, FormName, Screen};
use crate::{AppWindow, Closing, Messages, StartupScreen, Updates};

/// What a request to close the window leads to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MayClose {
    /// Nothing would be lost, or the user accepted it.
    Close,
    /// The local server is restarting, the mode is changing or an update is being installed.
    Wait,
    /// The user has to say whether what is typed can be lost.
    Ask,
}

impl Controller {
    pub(super) fn wire_closing(&self, app: &AppWindow) {
        let question = app.global::<Closing>();
        let this = self.clone();
        question.on_go_back(move || this.with_window(|app| this.withdraw_question(app)));
        let this = self.clone();
        question.on_confirm(move || this.close_and_lose());
    }

    /// The one rule about closing, whoever asks for it.
    pub(super) fn may_close(&self) -> MayClose {
        let Some(app) = self.window.upgrade() else {
            return MayClose::Close;
        };
        if self.restarting() {
            MayClose::Wait
        } else if self.lock().close_accepted || self.losses(&app).0.is_empty() {
            MayClose::Close
        } else {
            MayClose::Ask
        }
    }

    /// Somebody wants to close the app: whether it can close now. When it cannot, the window says
    /// why, or asks.
    pub fn request_close(&self) -> bool {
        match self.may_close() {
            MayClose::Close => true,
            MayClose::Wait => {
                self.wait_to_close();
                false
            }
            MayClose::Ask => {
                self.with_window(|app| {
                    self.ask_to_close(app);
                    // From the taskbar a minimized window can be closed too, and nobody would see
                    // it ask. Only here: the question never raises the window by itself.
                    app.window().set_minimized(false);
                });
                false
            }
        }
    }

    /// Shows the question. It takes the place of the one of the updates panel: there is never more
    /// than one.
    fn ask_to_close(&self, app: &AppWindow) {
        let updates = app.global::<Updates>();
        updates.set_losses("".into());
        if app.get_toast_code() == "wait_to_close" {
            app.set_toast_code("".into());
        }
        let (losses, doubt) = self.losses(app);
        let question = app.global::<Closing>();
        question.set_losses_doubt(doubt);
        question.set_losses(losses.into());
    }

    fn withdraw_question(&self, app: &AppWindow) {
        app.global::<Closing>().set_losses("".into());
    }

    /// Whether the question is on screen.
    pub(super) fn asks_to_close(app: &AppWindow) -> bool {
        !app.global::<Closing>().get_losses().is_empty()
    }

    /// The part of [`Controller::recheck_forms`] about the question: it names what would be lost
    /// now, and goes when a request that was running has recorded it.
    pub(super) fn recheck_closing(&self, app: &AppWindow) {
        if Self::asks_to_close(app) {
            self.ask_to_close(app);
        }
    }

    /// The user accepted to lose the forms that the question names. If they are others by now, it
    /// names those first.
    fn close_and_lose(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let question = app.global::<Closing>();
        let (losses, doubt) = self.losses(&app);
        let shown = question.get_losses() == losses && question.get_losses_doubt() == doubt;
        if !shown && !losses.is_empty() {
            self.ask_to_close(&app);
            return;
        }
        self.withdraw_question(&app);
        self.lock().close_accepted = true;
        if self.request_close() {
            self.close_window(&app);
        }
    }

    /// Closing the window ends the event loop, and the app then shuts down
    /// ([`Controller::finish`]).
    pub(super) fn close_window(&self, app: &AppWindow) {
        if let Err(error) = app.hide() {
            tracing::warn!(%error, "the window could not be closed");
        }
    }

    /// The names of the forms that closing GridFlow would lose, and whether one of them may
    /// already be recorded.
    pub(super) fn losses(&self, app: &AppWindow) -> (String, bool) {
        let mut forms: Vec<FormName> = self.typed_documents(app);
        forms.extend(self.typed_settlements(app));
        forms.extend(self.typed_assets(app));
        for (typed, screen, kind) in [
            (Self::adjustment_typed(app), Screen::Adjustments, None),
            (
                self.recipe_typed(app) || self.order_typed(app),
                Screen::Production,
                None,
            ),
            (self.opening_typed(app), Screen::Opening, None),
            (
                self.opening_cost_typed(app),
                Screen::Operations,
                Some(OperationKind::CostCorrection),
            ),
            (self.settings_typed(app), Screen::Settings, None),
            (Self::users_typed(app), Screen::Users, None),
        ] {
            if typed {
                forms.push((screen, kind));
            }
        }
        if self.catalog_typed(app) {
            forms.extend(Screen::from_key(&app.get_current_screen()).map(|screen| (screen, None)));
        }
        let (staged, cancelling) = {
            let operations = &self.lock().operations;
            (operations.staged_screens(), operations.may_be_cancelled())
        };
        forms.extend(staged.into_iter().map(|screen| (screen, None)));
        if cancelling {
            forms.push((Screen::Operations, Some(OperationKind::Cancellation)));
        }
        let doubtful = self.every_doubtful_form(app);
        let in_doubt = cancelling || !doubtful.is_empty();
        forms.extend(doubtful.iter().map(|form| (form.screen, form.kind)));
        let mut names = Self::form_names(app, forms);
        if Self::setup_typed(app) {
            if !names.is_empty() {
                names.push_str(", ");
            }
            names.push_str(&app.global::<Messages>().invoke_screen_title("setup".into()));
        }
        (names, in_doubt)
    }

    /// Whether the first-run form, if it is on view, has something typed.
    fn setup_typed(app: &AppWindow) -> bool {
        app.get_screen() == StartupScreen::Setup
            && [
                app.get_setup_business_name(),
                app.get_setup_username(),
                app.get_setup_display_name(),
                app.get_setup_password(),
                app.get_setup_password_again(),
                app.get_setup_code(),
            ]
            .iter()
            .any(|text| !text.trim().is_empty())
    }
}
