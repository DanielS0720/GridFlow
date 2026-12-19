//! The income-statement Sankey (spec §7.4, §8.3): which nodes and flows it has ([`SankeyModel`])
//! and where each one is drawn ([`layout`], [`SankeyGeometry`], [`SankeyGeometry::hit`]). Both
//! are computed once here and reused by the app, the SVG/PNG and the PDF.

#[cfg(test)]
mod fixtures;
mod hit;
mod layout;
mod model;

pub use hit::HitTarget;
pub use layout::{LabelAnchor, LabelBox, LayoutOptions, LinkBand, NodeBox, SankeyGeometry, layout};
pub use model::{
    GroupingOptions, SankeyGroup, SankeyLink, SankeyModel, SankeyNode, SankeyNodeId,
    SankeyNodeKind, from_statement, from_statement_grouped,
};
