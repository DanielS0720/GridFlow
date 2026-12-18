//! The income-statement Sankey (spec §7.4, §8.3): which nodes and flows it has. It is built
//! once here and reused by the app, the PNG and the PDF.

mod model;

pub use model::{
    SankeyLink, SankeyModel, SankeyNode, SankeyNodeId, SankeyNodeKind, from_statement,
};
