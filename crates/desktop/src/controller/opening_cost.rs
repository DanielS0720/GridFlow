//! "Correct opening cost" (owner decision D2-A), on the operations screen, over the active
//! opening: the right total cost of each stock line, or of each serial unit still in stock, and
//! what that makes what is left worth. What was already sold keeps its cost.
//!
//! The form stays, with its idempotency key, while the user looks at something else, until it is
//! recorded, cleared or the opening is cancelled. Its lines are read again with the opening,
//! except while its correction may be recorded: a retry has to send the same thing.

use chrono::{Local, NaiveDate};
use gridflow_api::ops::cost_correction::{CostCorrectionLine, CostCorrectionRequest};
use gridflow_api::routes::purchases::PostedOperationResponse;
use gridflow_client::{ApiClient, ClientError};
use gridflow_core::{Currency, Quantity, Sign, format_amount, share};
use gridflow_store::{OperationKind, OperationStatus};
use slint::{ComponentHandle, Model};
use uuid::Uuid;

use super::catalogs::format_quantity;
use super::documents::{
    DraftKey, FormKey, PostError, date_field, left_behind, line_key, memo_field, model,
    not_recorded, on_form_line, refusal,
};
use super::operations::LoadedOperation;
use super::startup::FormErrors;
use super::{Controller, Screen, UiError, parse_money};
use crate::help::HelpTopic;
use crate::{AppWindow, OpeningCost, OpeningCostErrors, OpeningCostLine, Operations};

/// The API's message when every line already has the cost it states: it has no code of its own.
const UNCHANGED_MESSAGE: &str = "no line changes the cost of what is left";

/// The goods of one line of the opening, or one of its serial units still in stock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningStock {
    pub line_no: i32,
    pub product: String,
    /// The product's unit of measure.
    pub unit: String,
    /// The unit in stock, for a serial-tracked product; `None` when none of the line is left.
    pub serial: Option<String>,
    pub loaded: Quantity,
    /// What `loaded` cost as it was loaded, in the base currency like every amount here.
    pub loaded_base: i64,
    pub left: Quantity,
    /// What `left` costs now.
    pub cost_base: i64,
}

impl OpeningStock {
    /// The goods `loaded` brought in, in the order of its lines: one per line, or one per unit in
    /// stock of a serial-tracked product. Empty unless it is the active opening.
    fn of(loaded: &LoadedOperation) -> Vec<OpeningStock> {
        let detail = &loaded.detail;
        if detail.header.kind != OperationKind::Opening
            || detail.header.status != OperationStatus::Active
        {
            return Vec::new();
        }
        let mut stock = Vec::new();
        for line in &detail.lines {
            let (Some(product_id), Some(quantity)) = (line.product_id, line.quantity) else {
                continue;
            };
            let product = loaded.products.iter().find(|item| item.id == product_id);
            let whole = OpeningStock {
                line_no: line.line_no,
                product: line.description.clone(),
                unit: product.map(|item| item.unit.clone()).unwrap_or_default(),
                serial: None,
                loaded: quantity,
                loaded_base: line.subtotal_base,
                left: Quantity::ZERO,
                cost_base: 0,
            };
            let before = stock.len();
            for left in &detail.stock_left {
                if left.line_no == line.line_no {
                    stock.push(OpeningStock {
                        serial: left.serial.clone(),
                        // A unit is loaded and left whole.
                        loaded: left.serial.as_ref().map_or(quantity, |_| left.quantity),
                        loaded_base: left.loaded_base,
                        left: left.quantity,
                        cost_base: left.cost_base,
                        ..whole.clone()
                    });
                }
            }
            if stock.len() == before {
                stock.push(whole);
            }
        }
        stock
    }

    /// The product, with the serial number of a unit.
    pub fn name(&self) -> String {
        match &self.serial {
            Some(serial) => format!("{} ({serial})", self.product),
            None => self.product.clone(),
        }
    }

    /// Nothing is left, so there is no cost to correct.
    pub fn used_up(&self) -> bool {
        !self.left.is_positive()
    }

    fn is(&self, other: &OpeningStock) -> bool {
        self.line_no == other.line_no && self.serial == other.serial
    }

    fn with_unit(&self, quantity: Quantity) -> String {
        format!("{} {}", format_quantity(quantity), self.unit)
            .trim_end()
            .to_owned()
    }
}

/// A line of the form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningCostLineForm {
    pub stock: OpeningStock,
    /// What the whole line (or the unit) should have cost, as typed; blank leaves it as it is.
    pub cost: String,
}

impl OpeningCostLineForm {
    fn is_blank(&self) -> bool {
        self.cost.trim().is_empty()
    }

    /// What is left will cost, worked out as the API does: the same as now for a blank line. The
    /// error is a `Messages.field-error` code.
    pub fn new_value(&self, base: Currency) -> Result<i64, &'static str> {
        if self.is_blank() || self.stock.used_up() {
            return Ok(self.stock.cost_base);
        }
        let cost = parse_money(&self.cost, base, Sign::NonNegative)?;
        share(cost, self.stock.left, self.stock.loaded).map_err(|_| "too_large")
    }
}

/// The correction, as typed. The errors of a line are keyed `lines[i].cost`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpeningCostForm {
    /// `YYYY-MM-DD`: the day the new costs count from.
    pub date: String,
    pub memo: String,
    pub lines: Vec<OpeningCostLineForm>,
}

impl OpeningCostForm {
    /// A blank form about the goods of `loaded`, dated `today` or the first day the API takes when
    /// that is later. `None` unless `loaded` is the active opening and it loaded goods.
    pub fn of(loaded: &LoadedOperation, today: NaiveDate) -> Option<OpeningCostForm> {
        let stock = OpeningStock::of(loaded);
        if stock.is_empty() {
            return None;
        }
        let first_open = loaded.closed_through.and_then(|closed| closed.succ_opt());
        let date = today
            .max(loaded.detail.header.date)
            .max(first_open.unwrap_or(today));
        Some(OpeningCostForm {
            date: date.to_string(),
            memo: String::new(),
            lines: stock
                .into_iter()
                .map(|stock| OpeningCostLineForm {
                    stock,
                    cost: String::new(),
                })
                .collect(),
        })
    }

    /// Takes what is left of the goods from `loaded`, the opening read again, and keeps what was
    /// typed on the lines that still have some.
    pub fn refresh(&mut self, loaded: &LoadedOperation) {
        let typed = std::mem::take(&mut self.lines);
        self.lines = OpeningStock::of(loaded)
            .into_iter()
            .map(|stock| OpeningCostLineForm {
                cost: typed
                    .iter()
                    .find(|line| line.stock.is(&stock) && !stock.used_up())
                    .map(|line| line.cost.clone())
                    .unwrap_or_default(),
                stock,
            })
            .collect();
    }

    /// What is left of every line is worth now; `None` when it does not add up.
    pub fn value_left(&self) -> Option<i64> {
        self.lines
            .iter()
            .try_fold(0_i64, |total, line| total.checked_add(line.stock.cost_base))
    }

    /// What it will be worth; `None` while a cost cannot be read.
    pub fn new_value_left(&self, base: Currency) -> Option<i64> {
        self.lines.iter().try_fold(0_i64, |total, line| {
            total.checked_add(line.new_value(base).ok()?)
        })
    }

    /// The lines that are sent, with their place on the form.
    fn sent(&self) -> impl Iterator<Item = (usize, &OpeningCostLineForm)> {
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, line)| !line.is_blank())
    }

    /// The request, or what to fix: a missing or wrong `date`, the `memo`, a cost that is not an
    /// amount of zero or more, or no cost at all (`lines`).
    pub fn to_request(&self, base: Currency) -> Result<CostCorrectionRequest, FormErrors> {
        let mut errors = FormErrors::default();
        let date = date_field(&mut errors, "date", &self.date, true);
        let memo = memo_field(&mut errors, &self.memo);
        let mut lines = Vec::new();
        for (index, line) in self.sent() {
            match parse_money(&line.cost, base, Sign::NonNegative) {
                Ok(cost_base) => lines.push(CostCorrectionLine {
                    opening_line_no: line.stock.line_no,
                    serial: line.stock.serial.clone(),
                    cost_base,
                }),
                Err(code) => errors.add(line_key(index, "cost"), code),
            }
        }
        if self.sent().next().is_none() {
            errors.add("lines", "nothing_entered");
        }
        match date {
            Some(date) if errors.is_empty() => Ok(CostCorrectionRequest { date, memo, lines }),
            _ => Err(errors),
        }
    }

    /// A refusal of the API, in the words of this form: on the line it names, and on the date when
    /// another one would do.
    fn refused(&self, error: ClientError) -> PostError {
        let error = on_form_line(error, self.sent().map(|(index, _)| index));
        let named = match &error {
            ClientError::Api {
                details: Some(details),
                ..
            } => Some(details.line),
            _ => None,
        };
        let api = match refusal(error) {
            PostError::Invalid(api) => api,
            failed => return failed,
        };
        let code = api.get("form").unwrap_or_default();
        let detail = api.get("form_detail").unwrap_or_default();
        let mut errors = FormErrors::default();
        // The goods of the line it names, with the serial number of a unit.
        let name = named
            .and_then(|index| self.lines.get(index))
            .map(|line| line.stock.name())
            .unwrap_or_default();
        let goods_and_date = format!("{name} · {}", self.date.trim());
        let (shown, detail, help) = match code {
            "insufficient_stock_at_date" | "serial_unavailable_at_date" => {
                errors.add("date", "later_date");
                (
                    "cost_moved_later",
                    goods_and_date.as_str(),
                    Some(HelpTopic::OpeningCost),
                )
            }
            "layer_consumed" => {
                if let Some(index) = named {
                    errors.add(line_key(index, "cost"), "nothing_left");
                }
                (
                    "cost_nothing_left",
                    name.as_str(),
                    Some(HelpTopic::OpeningCost),
                )
            }
            "period_closed" => {
                errors.add("date", "period_closed");
                (code, "", Some(HelpTopic::PeriodClose))
            }
            "validation_error" if detail == UNCHANGED_MESSAGE => {
                ("cost_unchanged", "", Some(HelpTopic::OpeningCost))
            }
            "validation_error" if detail.contains("opening balance") => {
                errors.add("date", "before_opening");
                (code, detail, Some(HelpTopic::Opening))
            }
            "no_opening" => (code, "", Some(HelpTopic::Opening)),
            _ => (code, detail, None),
        };
        errors.add("form", shown);
        errors.add("form_detail", detail);
        if let Some(topic) = help {
            errors.add("form_help", topic.key());
        }
        PostError::Invalid(errors)
    }
}

/// Checks and records the correction `form`, with its costs in `base`.
pub async fn post_opening_cost(
    client: &ApiClient,
    key: DraftKey,
    form: &OpeningCostForm,
    base: Currency,
) -> Result<PostedOperationResponse, PostError> {
    let request = form.to_request(base).map_err(PostError::Invalid)?;
    client
        .correct_opening_cost(key.uuid(), &request)
        .await
        .map_err(|error| form.refused(error))
}

/// The correction on the form.
#[derive(Debug, Default)]
pub(super) struct OpeningCostData {
    /// The opening it is about and its lines; the date and the memo are on screen.
    form: Option<(Uuid, OpeningCostForm)>,
    key: FormKey,
}

impl OpeningCostData {
    /// Whether nobody knows if the correction was recorded.
    pub(super) fn in_doubt(&self) -> bool {
        self.form.is_some() && self.key.unanswered()
    }
}

fn form_errors(errors: &FormErrors) -> OpeningCostErrors {
    let get = |field: &str| errors.get(field).unwrap_or_default().into();
    OpeningCostErrors {
        date: get("date"),
        memo: get("memo"),
        lines: get("lines"),
        form: get("form"),
        form_detail: get("form_detail"),
        form_help: get("form_help"),
    }
}

impl Controller {
    pub(super) fn wire_opening_cost(&self, app: &AppWindow) {
        let screen = app.global::<OpeningCost>();
        let this = self.clone();
        screen.on_start(move || this.start_opening_cost());
        let this = self.clone();
        screen.on_leave(move || this.hide_opening_cost());
        let this = self.clone();
        screen.on_edit_cost(move |row, text| this.edit_opening_cost(row, &text));
        let this = self.clone();
        screen.on_clear(move || this.with_window(|app| this.new_opening_cost(app)));
        let this = self.clone();
        screen.on_post(move || this.post_opening_cost());
    }

    /// The session ended by itself: the form stays, and no answer will come for it.
    pub(super) fn suspend_opening_cost(&self, app: &AppWindow) {
        let errors = self.lock().opening_cost.key.interrupted();
        if let Some(errors) = errors {
            app.global::<OpeningCost>().set_errors(form_errors(&errors));
        }
    }

    /// Empties the form: after a sign-out.
    pub(super) fn reset_opening_cost(&self, app: &AppWindow) {
        self.lock().opening_cost = OpeningCostData::default();
        let screen = app.global::<OpeningCost>();
        screen.set_open(false);
        screen.set_date("".into());
        screen.set_memo("".into());
        screen.set_errors(OpeningCostErrors::default());
        screen.set_lines(Default::default());
    }

    /// Whether something is typed on the form, whatever its date.
    pub(super) fn opening_cost_typed(&self, app: &AppWindow) -> bool {
        let inner = self.lock();
        let form = inner.opening_cost.form.as_ref();
        form.is_some_and(|(_, form)| {
            form.sent().next().is_some()
                || !app.global::<OpeningCost>().get_memo().trim().is_empty()
        })
    }

    /// Shows the list and the operation again; the form keeps what was typed.
    pub(super) fn hide_opening_cost(&self) {
        self.with_window(|app| app.global::<OpeningCost>().set_open(false));
    }

    /// "Correct opening cost" was pressed on the opening shown: its form opens, as it was left if
    /// it was already in use.
    fn start_opening_cost(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_administer() {
            return;
        }
        let Some(opening) = self.opening_shown() else {
            return;
        };
        let kept = {
            let inner = self.lock();
            let form = inner.opening_cost.form.as_ref();
            form.is_some_and(|(id, _)| *id == opening)
        };
        if !kept {
            self.new_opening_cost(&app);
        }
        app.global::<Operations>().set_confirming("".into());
        app.global::<Operations>().set_result("".into());
        app.global::<OpeningCost>().set_recorded("".into());
        app.global::<OpeningCost>().set_open(true);
        self.refresh_doubt_toast(&app);
    }

    /// The opening on the operations screen, while its cost can be corrected.
    fn opening_shown(&self) -> Option<Uuid> {
        let inner = self.lock();
        let view = inner.operations.shown_view()?;
        view.corrects_cost.then_some(view.id)
    }

    /// Puts a blank form about the opening shown, with a new key.
    fn new_opening_cost(&self, app: &AppWindow) {
        let today = Local::now().date_naive();
        let date = {
            let mut inner = self.lock();
            let Some(loaded) = inner.operations.shown_operation() else {
                return;
            };
            let Some(form) = OpeningCostForm::of(&loaded, today) else {
                return;
            };
            let date = form.date.clone();
            inner.opening_cost.key.renew();
            inner.opening_cost.form = Some((loaded.detail.header.id, form));
            date
        };
        let screen = app.global::<OpeningCost>();
        screen.set_date(date.into());
        screen.set_memo("".into());
        self.show_opening_cost_errors(app, &FormErrors::default());
    }

    /// The opening `loaded` was read again: the form about it takes what is left now. One whose
    /// opening is not active any more is dropped.
    pub(super) fn refresh_opening_cost(&self, loaded: &LoadedOperation) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        let on_view = app.global::<OpeningCost>().get_lines();
        let errors = {
            let mut inner = self.lock();
            let data = &mut inner.opening_cost;
            let Some((id, form)) = &mut data.form else {
                return;
            };
            if *id != loaded.detail.header.id || data.key.unsettled() {
                return;
            }
            let before: Vec<_> = form
                .lines
                .iter()
                .zip(on_view.iter())
                .filter(|(_, row)| !row.error.is_empty())
                .map(|(line, row)| (line.stock.clone(), row.error))
                .collect();
            form.refresh(loaded);
            let mut errors = FormErrors::default();
            for (index, line) in form.lines.iter().enumerate() {
                let kept = before.iter().find(|(stock, _)| stock.is(&line.stock));
                if let Some((_, code)) = kept.filter(|_| !line.stock.used_up()) {
                    errors.add(line_key(index, "cost"), code);
                }
            }
            (!form.lines.is_empty()).then_some(errors)
        };
        match errors {
            Some(errors) => self.render_opening_cost(&app, &errors),
            None => self.reset_opening_cost(&app),
        }
    }

    /// Puts the lines on screen, with their `errors`.
    fn render_opening_cost(&self, app: &AppWindow, errors: &FormErrors) {
        let Some(base) = self.base_currency() else {
            return;
        };
        let screen = app.global::<OpeningCost>();
        let lines: Vec<OpeningCostLine> = {
            let inner = self.lock();
            let Some((_, form)) = &inner.opening_cost.form else {
                return;
            };
            form.lines
                .iter()
                .enumerate()
                .map(|(index, line)| {
                    let key = line_key(index, "cost");
                    line_row(line, base, errors.get(&key).unwrap_or_default())
                })
                .collect()
        };
        screen.set_currency(base.code().into());
        screen.set_has_units(lines.iter().any(|line| line.unit));
        screen.set_lines(model(lines));
        self.render_opening_cost_totals(app);
    }

    fn render_opening_cost_totals(&self, app: &AppWindow) {
        let Some(base) = self.base_currency() else {
            return;
        };
        let inner = self.lock();
        let Some((_, form)) = &inner.opening_cost.form else {
            return;
        };
        let text = |value: Option<i64>| {
            value.map_or_else(|| "—".to_owned(), |value| format_amount(value, base))
        };
        let screen = app.global::<OpeningCost>();
        screen.set_value_left(text(form.value_left()).into());
        screen.set_new_value_left(text(form.new_value_left(base)).into());
    }

    /// A cost was typed on line `row`.
    fn edit_opening_cost(&self, row: i32, text: &str) {
        let (Some(app), Some(base), Ok(index)) = (
            self.window.upgrade(),
            self.base_currency(),
            usize::try_from(row),
        ) else {
            return;
        };
        let shown = {
            let mut inner = self.lock();
            let form = inner.opening_cost.form.as_mut();
            let Some(line) = form.and_then(|(_, form)| form.lines.get_mut(index)) else {
                return;
            };
            line.cost = text.to_owned();
            line_row(line, base, "")
        };
        app.global::<OpeningCost>()
            .get_lines()
            .set_row_data(index, shown);
        self.render_opening_cost_totals(&app);
    }

    /// Shows `errors` on the form, with what was typed.
    fn show_opening_cost_errors(&self, app: &AppWindow, errors: &FormErrors) {
        app.global::<OpeningCost>().set_errors(form_errors(errors));
        self.render_opening_cost(app, errors);
    }

    /// Records the correction on the form. `busy` guards a second click. Once recorded, the form
    /// closes and the list and the opening are read again, or the stock on view if the user went
    /// to another screen. A refusal shows on the form and reads the opening again too, as what is
    /// left of it may be other than what the form says.
    fn post_opening_cost(&self) {
        let Some(app) = self.window.upgrade() else {
            return;
        };
        if app.get_busy() || !app.get_can_administer() {
            return;
        }
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let Some(base) = self.base_currency() else {
            return;
        };
        let screen = app.global::<OpeningCost>();
        let (key, form) = {
            let mut inner = self.lock();
            let data = &mut inner.opening_cost;
            let Some((_, form)) = &mut data.form else {
                return;
            };
            form.date = screen.get_date().into();
            form.memo = screen.get_memo().into();
            (data.key.send(), form.clone())
        };
        self.show_opening_cost_errors(&app, &FormErrors::default());
        app.set_busy(true);
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                match post_opening_cost(&client, key, &form, base).await {
                    Ok(posted) => Ok(posted),
                    Err(error) => Err(not_recorded(
                        error,
                        used_token.as_deref(),
                        secrets.as_ref(),
                        &mode,
                    )),
                }
            },
            move |result: Result<PostedOperationResponse, Result<UiError, FormErrors>>| {
                if !this.is_current(shell) {
                    return;
                }
                let Some(app) = this.window.upgrade() else {
                    return;
                };
                app.set_busy(false);
                let on_screen =
                    Screen::from_key(&app.get_current_screen()) == Some(Screen::Operations);
                match result {
                    Ok(posted) => {
                        this.reset_opening_cost(&app);
                        app.global::<OpeningCost>()
                            .set_recorded(posted.operation.header.date.to_string().into());
                        this.stock_changed(&app);
                    }
                    Err(Err(errors)) => {
                        let errors = this.lock().opening_cost.key.refused(errors);
                        let answered = errors.get("form").is_some();
                        if errors.get("form") == Some("no_opening") {
                            this.reset_opening_cost(&app);
                            this.show_operation_errors(&app, &errors);
                        } else {
                            this.show_opening_cost_errors(&app, &errors);
                        }
                        if !on_screen {
                            this.fail(left_behind(&errors, Some(Screen::Operations)));
                        } else if answered {
                            this.load_operations(true);
                        }
                    }
                    Err(Ok(error)) => {
                        let errors = this.lock().opening_cost.key.failed();
                        this.show_opening_cost_errors(&app, &errors);
                        this.fail(error);
                    }
                }
            },
        );
    }

    /// The stock is worth something else: the screen on view that shows it is read again. The
    /// others are read when they open.
    fn stock_changed(&self, app: &AppWindow) {
        let key = app.get_current_screen();
        match Screen::from_key(&key) {
            Some(Screen::Operations) => self.load_operations(true),
            Some(Screen::Products) => self.open_catalog(&key),
            Some(Screen::Reports) => self.open_reports(&key),
            _ => {}
        }
    }
}

fn line_row(line: &OpeningCostLineForm, base: Currency, error: &str) -> OpeningCostLine {
    let stock = &line.stock;
    let new_value = line.new_value(base);
    OpeningCostLine {
        name: stock.name().into(),
        loaded: stock.with_unit(stock.loaded).into(),
        loaded_cost: format_amount(stock.loaded_base, base).into(),
        left: stock.with_unit(stock.left).into(),
        current: format_amount(stock.cost_base, base).into(),
        cost: line.cost.as_str().into(),
        new_value: new_value
            .map_or_else(|_| "—".to_owned(), |value| format_amount(value, base))
            .into(),
        unit: stock.serial.is_some(),
        used_up: stock.used_up(),
        error: error.into(),
    }
}
