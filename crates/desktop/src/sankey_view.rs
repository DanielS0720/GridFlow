//! The income-statement Sankey as the app draws it (spec §8.3): the same geometry, colours, cut
//! names and amounts as the SVG/PNG/PDF of the API (§4), turned into pixels for Slint `Path`,
//! `Rectangle` and `Text` elements, and the hover text of what lies under the pointer.
//!
//! Pixels are `f32` because they are geometry only. Money never is: every amount and share comes
//! from the report's integers and is printed by the reports' own formatting.

use gridflow_api::reports::format;
use gridflow_api::reports::i18n::Lang;
use gridflow_api::reports::query::ImageSize;
use gridflow_api::reports::svg::{LINK_OPACITY, cut, kind_colour};
use gridflow_api::routes::reports::{IncomeStatementReport, kind_key};
use gridflow_core::sankey::{
    HitTarget, LABEL_CHAR_WIDTH, LabelAnchor, SankeyGeometry, SankeyGroup, SankeyLink, SankeyModel,
    SankeyNode, SankeyNodeId, SankeyNodeKind, fit_label_widths, label_width, layout,
};
use gridflow_core::{CoreError, Currency, margin_bp};
use slint::Color;

use crate::controller::parse_brand_color;

/// Why a report's Sankey cannot be drawn at a size.
#[derive(Debug, thiserror::Error)]
pub enum ViewError {
    #[error("the report's currency {0:?} is not known")]
    Currency(String),
    #[error("the Sankey node {0:?} is not known")]
    UnknownNode(String),
    #[error("the Sankey node {id:?} is of kind {kind:?}, which does not match its id")]
    Kind { id: String, kind: String },
    /// A column has more nodes than the height leaves room for.
    #[error("a column of the Sankey has more nodes than {height} px hold")]
    TooManyCategories { height: u32 },
    /// The size is unusable (such as zero) or the model is broken.
    #[error("the Sankey cannot be laid out: {0}")]
    Layout(#[from] CoreError),
}

/// A link band: its closed SVG path in pixels, its colour and opacity.
#[derive(Debug, Clone, PartialEq)]
pub struct BandItem {
    pub path: String,
    pub color: Color,
    pub opacity: f32,
}

/// A node rectangle, in pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct NodeItem {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub color: Color,
}

/// A node's label: `x` is where the text starts (or ends, with `end_anchor`), `y` the centre of
/// the block of its two lines, in pixels. A label that is not `visible` would collide with its
/// neighbours or run into the next column: it is only shown on hover (D7-C).
#[derive(Debug, Clone, PartialEq)]
pub struct LabelItem {
    pub x: f32,
    pub y: f32,
    pub end_anchor: bool,
    /// The node's name, cut to 40 characters as in the SVG.
    pub name: String,
    pub amount: String,
    pub visible: bool,
}

/// What the pointer is over: a node (its full name) or a band (`source → target`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tooltip {
    pub title: String,
    pub amount: String,
    /// The share of the period's revenue with one decimal (`25.0%`); `None` when revenue is not
    /// positive.
    pub share_of_revenue: Option<String>,
    /// The categories an "Otros" node holds and their amounts, largest first (D7); empty for
    /// anything else.
    pub members: Vec<(String, String)>,
}

/// The Sankey of a report laid out at a size, ready for the Slint elements.
#[derive(Debug, Clone)]
pub struct SankeyScene {
    pub width: f32,
    pub height: f32,
    pub bands: Vec<BandItem>,
    pub nodes: Vec<NodeItem>,
    pub labels: Vec<LabelItem>,
    /// How far apart the layout keeps two visible labels, in pixels: the height of a label's
    /// block on screen.
    pub label_height: f32,
    model: SankeyModel,
    geometry: SankeyGeometry,
    /// The full name of each node, in node order.
    names: Vec<String>,
    /// The names of each "Otros" node's members, in the order of its group's members.
    member_names: Vec<Vec<String>>,
    revenue: i64,
    currency: Currency,
    lang: Lang,
}

/// Centi-pixels as pixels.
fn px(centi: i64) -> f32 {
    centi as f32 / 100.0
}

/// Pixels as centi-pixels; a point off any picture (not finite) is far outside.
fn centi(px: f32) -> i64 {
    if px.is_finite() {
        (px * 100.0) as i64
    } else {
        i64::MIN
    }
}

fn colour(kind: SankeyNodeKind) -> Color {
    parse_brand_color(kind_colour(kind)).unwrap_or_default()
}

fn node_id(key: &str) -> Result<SankeyNodeId, ViewError> {
    SankeyNodeId::from_key(key).ok_or_else(|| ViewError::UnknownNode(key.to_owned()))
}

/// The core model behind a report's Sankey, with the full names the report gives.
struct Rebuilt {
    model: SankeyModel,
    /// The name of each node, in node order.
    names: Vec<String>,
    /// The names of each group's members, in the order of its members.
    member_names: Vec<Vec<String>>,
}

/// The core model behind `report.sankey`, the full names of its nodes and of its groups'
/// members.
fn model_of(report: &IncomeStatementReport) -> Result<Rebuilt, ViewError> {
    let dto = &report.sankey;
    let mut nodes = Vec::with_capacity(dto.nodes.len());
    for node in &dto.nodes {
        let id = node_id(&node.id)?;
        let kind = id.kind();
        if kind_key(kind) != node.kind {
            return Err(ViewError::Kind {
                id: node.id.clone(),
                kind: node.kind.clone(),
            });
        }
        nodes.push(SankeyNode {
            id,
            kind,
            column: node.column,
            value: node.value,
        });
    }
    let links = dto
        .links
        .iter()
        .map(|link| SankeyLink {
            source: link.source,
            target: link.target,
            value: link.value,
        })
        .collect();
    let mut groups = Vec::with_capacity(dto.groups.len());
    let mut member_names = Vec::with_capacity(dto.groups.len());
    for group in &dto.groups {
        let mut members = Vec::with_capacity(group.members.len());
        for member in &group.members {
            members.push((node_id(&member.id)?, member.value));
        }
        groups.push(SankeyGroup {
            node: group.node,
            members,
        });
        member_names.push(group.members.iter().map(|m| m.label.clone()).collect());
    }
    let names = dto.nodes.iter().map(|node| node.label.clone()).collect();
    Ok(Rebuilt {
        model: SankeyModel {
            nodes,
            links,
            groups,
        },
        names,
        member_names,
    })
}

impl SankeyScene {
    /// Lays out the Sankey of `report` on a canvas of `width_px` × `height_px`, with the
    /// `LayoutOptions` the SVG endpoint uses for that size (`ImageSize::layout`), so the bands
    /// are the very paths of the SVG (§4). Colours are the fixed meaning colours (§8.4), names
    /// are cut as in the SVG and amounts printed as in the reports.
    ///
    /// A report with no Sankey (an empty month, or one whose Sankey is unavailable) is a scene
    /// with no bands, nodes or labels.
    pub fn build(
        report: &IncomeStatementReport,
        width_px: u32,
        height_px: u32,
    ) -> Result<SankeyScene, ViewError> {
        let currency = Currency::parse(&report.currency)
            .map_err(|_| ViewError::Currency(report.currency.clone()))?;
        let Rebuilt {
            model,
            names,
            member_names,
        } = model_of(report)?;
        let options = ImageSize {
            width: width_px,
            height: height_px,
        }
        .layout();
        if model.largest_column() > options.max_column_nodes() {
            return Err(ViewError::TooManyCategories { height: height_px });
        }
        let mut geometry = layout(&model, &options)?;
        let lang = report.lang;
        let texts: Vec<(String, String)> = model
            .nodes
            .iter()
            .zip(&names)
            .map(|(node, name)| (cut(name), format::money(node.value, currency, lang)))
            .collect();
        let widths: Vec<i64> = texts
            .iter()
            .map(|(name, amount)| label_width(&[name, amount], LABEL_CHAR_WIDTH))
            .collect();
        fit_label_widths(&mut geometry, &widths, &options)?;
        let opacity = LINK_OPACITY.parse().unwrap_or(1.0);
        let bands = model
            .links
            .iter()
            .zip(&geometry.links)
            .map(|(link, band)| BandItem {
                path: band.path.clone(),
                color: colour(model.nodes[link.source].kind),
                opacity,
            })
            .collect();
        let nodes = model
            .nodes
            .iter()
            .zip(&geometry.nodes)
            .map(|(node, b)| NodeItem {
                x: px(b.x),
                y: px(b.y),
                w: px(b.w),
                h: px(b.h),
                color: colour(node.kind),
            })
            .collect();
        let labels = geometry
            .labels
            .iter()
            .zip(texts)
            .map(|(label, (name, amount))| LabelItem {
                x: px(label.x),
                y: px(label.y),
                end_anchor: label.anchor == LabelAnchor::End,
                name,
                amount,
                visible: label.visible,
            })
            .collect();
        Ok(SankeyScene {
            width: px(geometry.width),
            height: px(geometry.height),
            bands,
            nodes,
            labels,
            label_height: px(options.label_height),
            revenue: report.statement.revenue.total,
            model,
            geometry,
            names,
            member_names,
            currency,
            lang,
        })
    }

    fn money(&self, amount: i64) -> String {
        format::money(amount, self.currency, self.lang)
    }

    fn share(&self, amount: i64) -> Option<String> {
        margin_bp(amount, self.revenue).map(format::percent_bp)
    }

    /// What lies under the point `(x_px, y_px)` of the scene, through `SankeyGeometry::hit`: a
    /// node (which wins over a band) by its full name, with the members of an "Otros" node; or
    /// a band as `source → target`. `None` on empty canvas.
    pub fn hover(&self, x_px: f32, y_px: f32) -> Option<Tooltip> {
        match self.geometry.hit(centi(x_px), centi(y_px))? {
            HitTarget::Node(index) => {
                let node = self.model.nodes.get(index)?;
                let members = self
                    .model
                    .groups
                    .iter()
                    .zip(&self.member_names)
                    .find(|(group, _)| group.node == index)
                    .map(|(group, names)| {
                        group
                            .members
                            .iter()
                            .zip(names)
                            .map(|((_, value), name)| (name.clone(), self.money(*value)))
                            .collect()
                    })
                    .unwrap_or_default();
                Some(Tooltip {
                    title: self.names.get(index)?.clone(),
                    amount: self.money(node.value),
                    share_of_revenue: self.share(node.value),
                    members,
                })
            }
            HitTarget::Link(index) => {
                let link = self.model.links.get(index)?;
                let source = self.names.get(link.source)?;
                let target = self.names.get(link.target)?;
                Some(Tooltip {
                    title: format!("{source} → {target}"),
                    amount: self.money(link.value),
                    share_of_revenue: self.share(link.value),
                    members: Vec::new(),
                })
            }
        }
    }
}
