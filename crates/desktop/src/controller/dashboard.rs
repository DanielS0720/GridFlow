//! The dashboard (spec §8.3, §11): the month's KPIs against the previous month, each change
//! green when it is better and red when it is worse, and the month's Sankey, laid out at the
//! widget's size and redrawn (debounced) when it changes, with the hover text of what lies under
//! the pointer.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use chrono::{Datelike, NaiveDate};
use gridflow_api::reports::Note;
use gridflow_api::reports::format;
use gridflow_api::reports::i18n::{Lang, text};
use gridflow_api::reports::query::{Compare, PeriodKind, ReportQuery};
use gridflow_api::routes::reports::{Better, IncomeStatementReport, kpi_change};
use gridflow_client::{ApiClient, ClientError};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::{Controller, Screen, resolve_error};
use crate::help::HelpTopic;
use crate::sankey_view::{SankeyScene, ViewError};
use crate::{AppWindow, BandItem, Dashboard, KpiCard, LabelItem, MemberRow, NodeItem};

/// How long the Sankey waits after the last size change before it is laid out again.
pub const RESIZE_DEBOUNCE: Duration = Duration::from_millis(100);

/// With `GRIDFLOW_TRACE_TIMING=1`, the dashboard prints to stderr how long it took from opening
/// the screen to the first frame with the Sankey (`dashboard_ready_ms=<n>`) and from the last
/// size change to the first frame with the Sankey laid out again (`dashboard_resize_ms=<n>`).
pub const TRACE_TIMING_ENV: &str = "GRIDFLOW_TRACE_TIMING";

fn trace_timing() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var(TRACE_TIMING_ENV).is_ok_and(|value| value.trim() == "1"))
}

thread_local! {
    /// The timing that the next frame completes: its name and when it started (UI thread).
    static PENDING_FRAME: Cell<Option<(&'static str, Instant)>> = const { Cell::new(None) };
}

/// A frame was drawn: prints the timing it completes, if any (see [`TRACE_TIMING_ENV`]).
pub(crate) fn frame_rendered() {
    if let Some((name, started)) = PENDING_FRAME.take() {
        eprintln!("{name}={}", started.elapsed().as_millis());
    }
}

/// The Sankey is on screen: the timing `name` that began at `started` ends with the next frame,
/// or now when the renderer does not report frames (the software renderer).
fn trace_frame(name: &'static str, started: Instant) {
    if crate::frames_observed() {
        PENDING_FRAME.set(Some((name, started)));
    } else {
        eprintln!("{name}={}", started.elapsed().as_millis());
    }
}

/// A KPI card, ready to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KpiView {
    /// `revenue`, `gross_profit`, `operating_profit` or `net_profit`.
    pub key: String,
    pub label: String,
    pub amount: String,
    /// The amount is below zero (a loss).
    pub negative: bool,
    /// The share of revenue with one decimal; `None` for revenue and without revenue.
    pub margin: Option<String>,
    /// Against the previous month: a signed percentage, `0.0%`, or `—` without a comparable
    /// amount.
    pub change: String,
    /// `▲`, `▼`, `–` (prints as 0.0 %) or empty (no comparable amount).
    pub trend: &'static str,
    /// `good` (green), `bad` (red) or `flat`.
    pub tone: &'static str,
    /// The help topic of the figure; `None` for revenue.
    pub topic: Option<HelpTopic>,
}

/// What the dashboard shows.
#[derive(Debug, Clone)]
pub struct DashboardView {
    pub kpis: Vec<KpiView>,
    /// The month's report: the Sankey is laid out from it at the widget's size.
    pub scene_report: IncomeStatementReport,
    /// The texts of the report's notes, in the report's language.
    pub notes: Vec<String>,
}

impl DashboardView {
    /// Why the Sankey area shows a message instead of a diagram; see [`sankey_message`].
    pub fn sankey_message(&self) -> Option<&'static str> {
        sankey_message(&self.scene_report)
    }
}

/// Why a report's Sankey area shows a message instead of a diagram: `unavailable` (a section
/// total is negative), `no_data` (nothing was recorded in the period), or `None`.
pub fn sankey_message(report: &IncomeStatementReport) -> Option<&'static str> {
    if report
        .notes
        .iter()
        .any(|key| key == Note::SankeyUnavailable.key())
    {
        Some("unavailable")
    } else if report.sankey.nodes.is_empty() {
        Some("no_data")
    } else {
        None
    }
}

fn topic(key: &str) -> Option<HelpTopic> {
    match key {
        "gross_profit" => Some(HelpTopic::GrossProfit),
        "operating_profit" => Some(HelpTopic::OperatingProfit),
        "net_profit" => Some(HelpTopic::NetProfit),
        _ => None,
    }
}

/// The KPI cards of `report`, compared with its previous period. Every KPI is revenue or a
/// profit, so a rise is better (green), as in the API's `kpi_cards`.
pub fn kpi_views(report: &IncomeStatementReport) -> Vec<KpiView> {
    let currency = gridflow_core::Currency::parse(&report.currency).ok();
    report
        .kpis
        .iter()
        .map(|kpi| {
            let change = kpi
                .previous
                .as_ref()
                .map(|change| kpi_change(change, String::new(), Better::Higher));
            KpiView {
                key: kpi.key.clone(),
                label: kpi.label.clone(),
                amount: currency
                    .map(|currency| format::money(kpi.amount, currency, report.lang))
                    .unwrap_or_default(),
                negative: kpi.amount < 0,
                margin: kpi.margin_bp.map(format::percent_bp),
                change: change
                    .as_ref()
                    .map_or_else(|| "—".to_owned(), |change| change.change.clone()),
                trend: change.as_ref().map_or("", |change| change.arrow),
                tone: change.as_ref().map_or("flat", |change| change.tone),
                topic: topic(&kpi.key),
            }
        })
        .collect()
}

/// The query of the dashboard: the calendar month of `today`, compared with the previous one,
/// in `lang`.
pub fn month_query(today: NaiveDate, lang: Lang) -> ReportQuery {
    ReportQuery {
        period: Some(PeriodKind::Month),
        year: Some(today.year()),
        month: Some(today.month()),
        compare: Some(Compare::Previous),
        lang: Some(lang),
        ..ReportQuery::default()
    }
}

/// Reads the income statement of the month of `today` against the previous month, in `lang`,
/// and makes the dashboard of it. An empty month and a loss month are dashboards too.
pub async fn dashboard(
    client: &ApiClient,
    today: NaiveDate,
    lang: Lang,
) -> Result<DashboardView, ClientError> {
    let report = client.income_statement(&month_query(today, lang)).await?;
    let notes = report
        .notes
        .iter()
        .filter_map(|key| Note::from_key(key))
        .map(|note| text(report.lang, note.label()).to_owned())
        .collect();
    Ok(DashboardView {
        kpis: kpi_views(&report),
        scene_report: report,
        notes,
    })
}

/// What the dashboard loaded.
#[derive(Debug, Default)]
pub(super) struct DashboardData {
    /// The dashboard was opened since the last sign-in.
    shown: bool,
    /// Counts loads: an older one is dropped.
    generation: u64,
    view: Option<DashboardView>,
    /// The size of the Sankey widget, in whole pixels.
    size: (u32, u32),
    scene: Option<SankeyScene>,
    /// With [`TRACE_TIMING_ENV`]: when the screen was opened, until its Sankey is on screen.
    opened_at: Option<Instant>,
    /// With [`TRACE_TIMING_ENV`]: the last size change, until the Sankey is laid out again.
    resized_at: Option<Instant>,
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// The bands, nodes and labels of `scene` as the Slint models of `SankeyView`.
pub(super) fn scene_items(
    scene: &SankeyScene,
) -> (ModelRc<BandItem>, ModelRc<NodeItem>, ModelRc<LabelItem>) {
    let bands = scene
        .bands
        .iter()
        .map(|band| BandItem {
            path: band.path.as_str().into(),
            color: band.color,
            opacity: band.opacity,
        })
        .collect();
    let nodes = scene
        .nodes
        .iter()
        .map(|node| NodeItem {
            x: node.x,
            y: node.y,
            w: node.w,
            h: node.h,
            color: node.color,
        })
        .collect();
    let labels = scene
        .labels
        .iter()
        .map(|label| LabelItem {
            x: label.x,
            y: label.y,
            end_anchor: label.end_anchor,
            name: label.name.as_str().into(),
            amount: label.amount.as_str().into(),
            visible: label.visible,
        })
        .collect();
    (model(bands), model(nodes), model(labels))
}

/// The members of an "Otros" node in the hover text.
pub(super) fn tooltip_members(members: Vec<(String, String)>) -> ModelRc<MemberRow> {
    model(
        members
            .into_iter()
            .map(|(name, amount)| MemberRow {
                name: name.into(),
                amount: amount.into(),
            })
            .collect(),
    )
}

pub(super) fn today_date() -> NaiveDate {
    chrono::Local::now().date_naive()
}

/// The language of the UI as a report language.
fn ui_lang(app: &AppWindow) -> Lang {
    if app.get_language() == "es" {
        Lang::Es
    } else {
        Lang::En
    }
}

/// Whole pixels of a widget side; nothing for a side that has no room yet.
pub(super) fn whole_px(length: f32) -> u32 {
    if length.is_finite() && length >= 1.0 {
        length.min(u32::MAX as f32) as u32
    } else {
        0
    }
}

impl Controller {
    pub(super) fn wire_dashboard(&self, app: &AppWindow) {
        let dashboard = app.global::<Dashboard>();
        let this = self.clone();
        dashboard.on_hover(move |x, y| this.hover_dashboard(x, y));
        // The timer lives on the UI thread with the callback; each size change restarts it.
        let timer = Rc::new(slint::Timer::default());
        let this = self.clone();
        dashboard.on_resized(move |width, height| {
            let size = (whole_px(width), whole_px(height));
            if trace_timing() {
                this.lock().dashboard.resized_at = Some(Instant::now());
            }
            let this = this.clone();
            timer.start(slint::TimerMode::SingleShot, RESIZE_DEBOUNCE, move || {
                this.resize_dashboard(size);
            });
        });
    }

    /// The shell opened the screen `key`: the dashboard reads the month again (other screens may
    /// have recorded operations).
    pub(super) fn open_dashboard(&self, key: &str) {
        if Screen::from_key(key) != Some(Screen::Dashboard) {
            return;
        }
        {
            let mut inner = self.lock();
            inner.dashboard.shown = true;
            if trace_timing() {
                inner.dashboard.opened_at = Some(Instant::now());
            }
        }
        self.load_dashboard();
    }

    /// Another screen opened: a load still running is dropped.
    pub(super) fn leave_dashboard(&self) {
        self.lock().dashboard.generation += 1;
        self.with_window(|app| app.global::<Dashboard>().set_tooltip_visible(false));
    }

    /// Empties the dashboard: after a sign-out.
    pub(super) fn reset_dashboard(&self, app: &AppWindow) {
        {
            let mut inner = self.lock();
            let data = &mut inner.dashboard;
            *data = DashboardData {
                generation: data.generation + 1,
                size: data.size,
                ..DashboardData::default()
            };
        }
        let dashboard = app.global::<Dashboard>();
        dashboard.set_loaded(false);
        dashboard.set_period("".into());
        dashboard.set_kpis(ModelRc::default());
        dashboard.set_notes(ModelRc::default());
        dashboard.set_message("".into());
        self.render_scene(app);
    }

    /// The language changed: the dashboard is read again in it (its names come from the report).
    pub(super) fn render_dashboard(&self, app: &AppWindow) {
        let shown = self.lock().dashboard.shown;
        if shown && Screen::from_key(&app.get_current_screen()) == Some(Screen::Dashboard) {
            self.load_dashboard();
        }
    }

    fn load_dashboard(&self) {
        let Some((client, mode, shell)) = self.signed_in() else {
            return;
        };
        let Some(lang) = self.window.upgrade().map(|app| ui_lang(&app)) else {
            return;
        };
        let generation = {
            let mut inner = self.lock();
            inner.dashboard.generation += 1;
            inner.dashboard.generation
        };
        let secrets = self.secrets();
        let used_token = client.token();
        let this = self.clone();
        self.bridge.spawn_ui(
            async move {
                dashboard(&client, today_date(), lang)
                    .await
                    .map_err(|error| {
                        resolve_error(&error, used_token.as_deref(), secrets.as_ref(), &mode)
                    })
            },
            move |result| {
                if !this.is_current(shell) || this.lock().dashboard.generation != generation {
                    return;
                }
                match result {
                    Ok(view) => {
                        this.lock().dashboard.view = Some(view);
                        this.with_window(|app| this.show_dashboard(app));
                    }
                    Err(error) => this.fail(error),
                }
            },
        );
    }

    /// Puts the KPIs and the notes on screen and lays the Sankey out at the widget's size.
    fn show_dashboard(&self, app: &AppWindow) {
        let dashboard = app.global::<Dashboard>();
        let (cards, notes, period, message) = {
            let inner = self.lock();
            let Some(view) = inner.dashboard.view.as_ref() else {
                return;
            };
            let cards: Vec<KpiCard> = view
                .kpis
                .iter()
                .map(|kpi| KpiCard {
                    key: kpi.key.as_str().into(),
                    label: kpi.label.as_str().into(),
                    amount: kpi.amount.as_str().into(),
                    negative: kpi.negative,
                    margin: kpi.margin.clone().unwrap_or_default().into(),
                    change: kpi.change.as_str().into(),
                    trend: kpi.trend.into(),
                    tone: kpi.tone.into(),
                    topic: kpi.topic.map(HelpTopic::key).unwrap_or_default().into(),
                })
                .collect();
            let notes: Vec<SharedString> = view.notes.iter().map(|n| n.as_str().into()).collect();
            (
                cards,
                notes,
                view.scene_report.period.label.clone(),
                view.sankey_message().unwrap_or_default(),
            )
        };
        dashboard.set_period(period.into());
        dashboard.set_kpis(model(cards));
        dashboard.set_notes(model(notes));
        dashboard.set_message(message.into());
        dashboard.set_loaded(true);
        self.rebuild_scene(app);
    }

    /// The Sankey widget has a new size: the scene is laid out again (called once the size
    /// stopped changing for [`RESIZE_DEBOUNCE`]).
    fn resize_dashboard(&self, size: (u32, u32)) {
        {
            let mut inner = self.lock();
            if inner.dashboard.size == size {
                inner.dashboard.resized_at = None;
                return;
            }
            inner.dashboard.size = size;
        }
        self.with_window(|app| self.rebuild_scene(app));
    }

    /// Lays the month's Sankey out at the widget's size. It runs on the UI thread: a typical
    /// month takes well under a millisecond (about 50 µs in a debug build, Task 28 report).
    /// A size too small for the diagram says so instead.
    fn rebuild_scene(&self, app: &AppWindow) {
        let started = Instant::now();
        let message = {
            let mut inner = self.lock();
            let data = &mut inner.dashboard;
            let (width, height) = data.size;
            data.scene = None;
            match data.view.as_ref() {
                None => "",
                Some(view) => match view.sankey_message() {
                    Some(message) => message,
                    None if width == 0 || height == 0 => "",
                    None => match SankeyScene::build(&view.scene_report, width, height) {
                        Ok(scene) => {
                            data.scene = Some(scene);
                            ""
                        }
                        Err(ViewError::TooManyCategories { .. }) => "too_small",
                        Err(error) => {
                            tracing::warn!(%error, "the Sankey could not be laid out");
                            "too_small"
                        }
                    },
                },
            }
        };
        tracing::debug!(elapsed = ?started.elapsed(), "Sankey scene built");
        app.global::<Dashboard>().set_message(message.into());
        self.render_scene(app);
        if trace_timing() {
            let mut inner = self.lock();
            let data = &mut inner.dashboard;
            if data.scene.is_some() {
                let opened = data.opened_at.take();
                let resized = data.resized_at.take();
                drop(inner);
                match (opened, resized) {
                    (Some(opened), _) => trace_frame("dashboard_ready_ms", opened),
                    (None, Some(resized)) => trace_frame("dashboard_resize_ms", resized),
                    (None, None) => {}
                }
            }
        }
    }

    /// Puts the scene (or nothing) on screen and hides the tooltip.
    fn render_scene(&self, app: &AppWindow) {
        let dashboard = app.global::<Dashboard>();
        dashboard.set_tooltip_visible(false);
        let inner = self.lock();
        let Some(scene) = inner.dashboard.scene.as_ref() else {
            drop(inner);
            dashboard.set_scene_width(0.0);
            dashboard.set_scene_height(0.0);
            dashboard.set_bands(ModelRc::default());
            dashboard.set_nodes(ModelRc::default());
            dashboard.set_labels(ModelRc::default());
            return;
        };
        let (bands, nodes, labels) = scene_items(scene);
        let (width, height, label_height) = (scene.width, scene.height, scene.label_height);
        drop(inner);
        dashboard.set_scene_width(width);
        dashboard.set_scene_height(height);
        dashboard.set_label_height(label_height);
        dashboard.set_bands(bands);
        dashboard.set_nodes(nodes);
        dashboard.set_labels(labels);
    }

    /// The pointer moved over the Sankey: shows what lies under it, or nothing.
    fn hover_dashboard(&self, x: f32, y: f32) {
        let tooltip = self
            .lock()
            .dashboard
            .scene
            .as_ref()
            .and_then(|scene| scene.hover(x, y));
        self.with_window(|app| {
            let dashboard = app.global::<Dashboard>();
            let Some(tooltip) = tooltip else {
                dashboard.set_tooltip_visible(false);
                return;
            };
            dashboard.set_tooltip_title(tooltip.title.into());
            dashboard.set_tooltip_amount(tooltip.amount.into());
            dashboard.set_tooltip_share(tooltip.share_of_revenue.unwrap_or_default().into());
            dashboard.set_tooltip_members(tooltip_members(tooltip.members));
            dashboard.set_tooltip_x(x);
            dashboard.set_tooltip_y(y);
            dashboard.set_tooltip_visible(true);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pending_timing_ends_with_the_next_frame_only() {
        PENDING_FRAME.set(Some(("dashboard_ready_ms", Instant::now())));
        frame_rendered();
        assert!(PENDING_FRAME.take().is_none());
        frame_rendered();
        assert!(PENDING_FRAME.take().is_none());
    }

    #[test]
    fn without_frame_reports_a_timing_ends_at_once() {
        assert!(!crate::frames_observed());
        trace_frame("dashboard_resize_ms", Instant::now());
        assert!(PENDING_FRAME.take().is_none());
    }
}
