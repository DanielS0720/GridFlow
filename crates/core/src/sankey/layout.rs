use super::SankeyModel;
use crate::CoreError;

/// The canvas and node sizes of a Sankey, in centi-pixels (1/100 px).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutOptions {
    pub width: i64,
    pub height: i64,
    pub node_width: i64,
    /// The vertical space between two nodes of a column.
    pub node_gap: i64,
}

impl Default for LayoutOptions {
    /// 1200 × 600 px, nodes 18 px wide and 16 px apart.
    fn default() -> Self {
        LayoutOptions {
            width: 120_000,
            height: 60_000,
            node_width: 1_800,
            node_gap: 1_600,
        }
    }
}

impl LayoutOptions {
    /// The most nodes one column can hold: the gaps between them must leave some of the height
    /// for the nodes themselves, `node_gap × (n - 1) < height`. [`layout`] refuses a model with a
    /// column of more nodes with [`CoreError::InvalidAmount`]; see
    /// [`SankeyModel::largest_column`]. Without a gap there is no limit (`usize::MAX`); with no
    /// height there is no room at all (0). The default 1200 × 600 px takes 38.
    pub fn max_column_nodes(&self) -> usize {
        if self.height <= 0 {
            return 0;
        }
        if self.node_gap <= 0 {
            return usize::MAX;
        }
        usize::try_from((self.height - 1) / self.node_gap + 1).unwrap_or(usize::MAX)
    }
}

/// Where a node is drawn, in centi-pixels. `node` is its index in [`SankeyModel::nodes`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeBox {
    pub node: usize,
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// Where a link is drawn, in centi-pixels. `link` is its index in [`SankeyModel::links`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkBand {
    pub link: usize,
    pub x0: i64,
    pub y0_top: i64,
    pub y0_bottom: i64,
    pub x1: i64,
    pub y1_top: i64,
    pub y1_bottom: i64,
    /// The closed SVG path of the band, every number in px with two decimals.
    pub path: String,
}

/// The picture of a [`SankeyModel`], computed once so that the app, the SVG/PNG and the PDF all
/// draw the same thing. `nodes[i].node == i` and `links[i].link == i`; links are drawn in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SankeyGeometry {
    pub width: i64,
    pub height: i64,
    pub nodes: Vec<NodeBox>,
    pub links: Vec<LinkBand>,
}

/// `numerator / denominator` rounded half away from zero. `denominator` must be positive.
fn divide_half_away(numerator: i128, denominator: i128) -> i128 {
    let quotient = numerator / denominator;
    let remainder = numerator % denominator;
    if remainder.abs() * 2 >= denominator {
        quotient + numerator.signum()
    } else {
        quotient
    }
}

fn to_i64(value: i128) -> Result<i64, CoreError> {
    i64::try_from(value).map_err(|_| CoreError::Overflow)
}

/// `(x0 + x1) / 2`, half away from zero when the sum is odd: the x of the curve's control points.
pub(super) fn mid_x(x0: i64, x1: i64) -> Result<i64, CoreError> {
    to_i64(divide_half_away(i128::from(x0) + i128::from(x1), 2))
}

/// The one scale of the picture: `num / den` centi-pixels per unit of value.
#[derive(Debug, Clone, Copy)]
struct Scale {
    num: i128,
    den: i128,
}

impl Scale {
    /// `value × num / den`, half away from zero.
    fn apply(self, value: i128) -> Result<i64, CoreError> {
        let scaled = value.checked_mul(self.num).ok_or(CoreError::Overflow)?;
        to_i64(divide_half_away(scaled, self.den))
    }
}

/// The nodes of each column, as model indices in model order. The result has one entry per
/// column from 0 to the highest column of the model, so an empty column keeps its slot.
fn group_by_column(model: &SankeyModel) -> Vec<Vec<usize>> {
    let columns = model
        .nodes
        .iter()
        .map(|node| usize::from(node.column) + 1)
        .max()
        .unwrap_or(0);
    let mut grouped = vec![Vec::new(); columns];
    for (index, node) in model.nodes.iter().enumerate() {
        grouped[usize::from(node.column)].push(index);
    }
    grouped
}

/// The tightest column sets the scale: `k = min over columns of (height - gaps) / Σ values`,
/// compared exactly by cross-multiplying. A column with no room left for its nodes (the gaps
/// alone fill the height) cannot be drawn, nor can a column whose values sum to 0 (which
/// [`SankeyModel::validate`] already rules out).
fn scale_of(
    model: &SankeyModel,
    columns: &[Vec<usize>],
    options: &LayoutOptions,
) -> Result<Scale, CoreError> {
    let mut tightest: Option<Scale> = None;
    for members in columns.iter().filter(|members| !members.is_empty()) {
        let gaps = i128::from(options.node_gap) * (members.len() as i128 - 1);
        let room = i128::from(options.height) - gaps;
        let total: i128 = members
            .iter()
            .map(|&index| i128::from(model.nodes[index].value))
            .sum();
        if members.len() > options.max_column_nodes() || total <= 0 {
            return Err(CoreError::InvalidAmount);
        }
        let candidate = Scale {
            num: room,
            den: total,
        };
        let tighter = match tightest {
            None => true,
            Some(best) => {
                let left = candidate.num.checked_mul(best.den);
                let right = best.num.checked_mul(candidate.den);
                left.ok_or(CoreError::Overflow)? < right.ok_or(CoreError::Overflow)?
            }
        };
        if tighter {
            tightest = Some(candidate);
        }
    }
    tightest.ok_or(CoreError::InvalidAmount)
}

/// Column `c` of `n` starts at `c × (width - node_width) / (n - 1)` (half away from zero); each
/// column is stacked in model order with `node_gap` between nodes and centred vertically. A
/// column whose rounded node heights add up to more than the height (by less than half a
/// centi-pixel per node) overflows evenly at the top and the bottom.
fn place_nodes(
    model: &SankeyModel,
    columns: &[Vec<usize>],
    scale: Scale,
    options: &LayoutOptions,
) -> Result<Vec<NodeBox>, CoreError> {
    let mut boxes: Vec<NodeBox> = (0..model.nodes.len())
        .map(|node| NodeBox {
            node,
            x: 0,
            y: 0,
            w: options.node_width,
            h: 0,
        })
        .collect();
    let span = i128::from(options.width) - i128::from(options.node_width);
    let gap = i128::from(options.node_gap);
    for (column, members) in columns.iter().enumerate() {
        if members.is_empty() {
            continue;
        }
        let x = match columns.len() {
            1 => 0,
            count => to_i64(divide_half_away(span * column as i128, count as i128 - 1))?,
        };
        let mut stacked = gap * (members.len() as i128 - 1);
        for &index in members {
            let h = scale.apply(i128::from(model.nodes[index].value))?;
            boxes[index].h = h;
            stacked += i128::from(h);
        }
        let mut y = divide_half_away(i128::from(options.height) - stacked, 2);
        for &index in members {
            boxes[index].x = x;
            boxes[index].y = to_i64(y)?;
            y += i128::from(boxes[index].h) + gap;
        }
    }
    Ok(boxes)
}

/// Stacks the bands of `order` along one side of a node starting at `top`. Offsets are the
/// rounded running totals, `round(cum × k)`, so the bands tile the node exactly.
fn stack(
    sides: &mut [(i64, i64)],
    order: &[usize],
    top: i64,
    model: &SankeyModel,
    scale: Scale,
) -> Result<(), CoreError> {
    let mut cumulative = 0i128;
    for &link in order {
        let start = top
            .checked_add(scale.apply(cumulative)?)
            .ok_or(CoreError::Overflow)?;
        cumulative += i128::from(model.links[link].value);
        let end = top
            .checked_add(scale.apply(cumulative)?)
            .ok_or(CoreError::Overflow)?;
        sides[link] = (start, end);
    }
    Ok(())
}

/// The closed outline of a band: the top curve left to right, down the right edge, and the
/// bottom curve back. Both curves use the horizontal midpoint `xm` for their control points.
fn path_of(band: &LinkBand, xm: i64) -> String {
    let (x0, x1, xm) = (px(band.x0), px(band.x1), px(xm));
    let (y0t, y0b) = (px(band.y0_top), px(band.y0_bottom));
    let (y1t, y1b) = (px(band.y1_top), px(band.y1_bottom));
    format!(
        "M {x0} {y0t} C {xm} {y0t}, {xm} {y1t}, {x1} {y1t} \
         L {x1} {y1b} C {xm} {y1b}, {xm} {y0b}, {x0} {y0b} Z"
    )
}

/// At the source, bands are ordered by the y of their target; at the target, by the y of their
/// source (ties by link order).
fn place_links(
    model: &SankeyModel,
    boxes: &[NodeBox],
    scale: Scale,
) -> Result<Vec<LinkBand>, CoreError> {
    let mut outgoing = vec![Vec::new(); boxes.len()];
    let mut incoming = vec![Vec::new(); boxes.len()];
    for (index, link) in model.links.iter().enumerate() {
        outgoing[link.source].push(index);
        incoming[link.target].push(index);
    }
    let mut at_source = vec![(0, 0); model.links.len()];
    let mut at_target = vec![(0, 0); model.links.len()];
    for (node, order) in outgoing.iter_mut().enumerate() {
        order.sort_by_key(|&link| (boxes[model.links[link].target].y, link));
        stack(&mut at_source, order, boxes[node].y, model, scale)?;
    }
    for (node, order) in incoming.iter_mut().enumerate() {
        order.sort_by_key(|&link| (boxes[model.links[link].source].y, link));
        stack(&mut at_target, order, boxes[node].y, model, scale)?;
    }
    model
        .links
        .iter()
        .enumerate()
        .map(|(index, link)| {
            let source = &boxes[link.source];
            let x0 = source.x.checked_add(source.w).ok_or(CoreError::Overflow)?;
            let mut band = LinkBand {
                link: index,
                x0,
                y0_top: at_source[index].0,
                y0_bottom: at_source[index].1,
                x1: boxes[link.target].x,
                y1_top: at_target[index].0,
                y1_bottom: at_target[index].1,
                path: String::new(),
            };
            band.path = path_of(&band, mid_x(band.x0, band.x1)?);
            Ok(band)
        })
        .collect()
}

/// Lays `model` out on a canvas of `options` size (spec §8.3), in centi-pixels.
///
/// - **Columns.** There are `n` columns, where `n` is the highest column present in the model
///   plus one; an empty column in between (or before the first node) keeps its slot, so a node
///   always sits where its column says. Column `c` starts at `x = c × (width - node_width) /
///   (n - 1)`, half away from zero (one column: `x = 0`).
/// - **Scale.** One scale for the whole picture, `k = min over columns of (height - node_gap ×
///   (count - 1)) / Σ values`, kept as an exact ratio and applied with `i128`, half away from
///   zero. A node is `value × k` tall; columns are stacked in model order and centred vertically.
/// - **Bands.** Offsets inside a node are cumulative, `round(cum × k)`, so the bands tile their
///   node with no gap or overlap. At the source they are ordered by the y of their target, at the
///   target by the y of their source.
/// - **Path.** Each band's `path` has two cubic Béziers whose control points sit at
///   `xm = (x0 + x1) / 2` (half away from zero when the sum is odd). Numbers are px with exactly
///   two decimals, formatted from the integers.
///
/// An empty model gives an empty geometry. The model is checked with [`SankeyModel::validate`];
/// unusable options are [`CoreError::InvalidAmount`]: a width, height or node width that is not
/// positive, a negative gap, a height that the gaps of some column use up entirely, or a width
/// that cannot fit `n` columns of nodes side by side. Sizes too large to compute are
/// [`CoreError::Overflow`].
pub fn layout(model: &SankeyModel, options: &LayoutOptions) -> Result<SankeyGeometry, CoreError> {
    if options.width <= 0 || options.height <= 0 || options.node_width <= 0 || options.node_gap < 0
    {
        return Err(CoreError::InvalidAmount);
    }
    model.validate()?;
    let columns = group_by_column(model);
    if i128::from(options.width) < i128::from(options.node_width) * columns.len() as i128 {
        return Err(CoreError::InvalidAmount);
    }
    let mut geometry = SankeyGeometry {
        width: options.width,
        height: options.height,
        nodes: Vec::new(),
        links: Vec::new(),
    };
    if columns.is_empty() {
        return Ok(geometry);
    }
    let scale = scale_of(model, &columns, options)?;
    geometry.nodes = place_nodes(model, &columns, scale, options)?;
    geometry.links = place_links(model, &geometry.nodes, scale)?;
    Ok(geometry)
}

/// Centi-pixels as px with exactly two decimals, from the integer: `-5` is `"-0.05"`.
fn px(centi: i64) -> String {
    let sign = if centi < 0 { "-" } else { "" };
    let magnitude = centi.unsigned_abs();
    format!("{sign}{}.{:02}", magnitude / 100, magnitude % 100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sankey::fixtures::{model, reference_model, reference_statement, small_options};
    use crate::sankey::from_statement;

    fn boxes(geometry: &SankeyGeometry) -> Vec<(i64, i64, i64, i64)> {
        geometry
            .nodes
            .iter()
            .map(|n| (n.x, n.y, n.w, n.h))
            .collect()
    }

    fn band(link: usize, source: (i64, i64, i64), target: (i64, i64, i64), path: &str) -> LinkBand {
        LinkBand {
            link,
            x0: source.0,
            y0_top: source.1,
            y0_bottom: source.2,
            x1: target.0,
            y1_top: target.1,
            y1_bottom: target.2,
            path: path.to_owned(),
        }
    }

    #[test]
    fn default_options_are_1200_by_600_px() {
        assert_eq!(
            LayoutOptions::default(),
            LayoutOptions {
                width: 120_000,
                height: 60_000,
                node_width: 1_800,
                node_gap: 1_600,
            }
        );
    }

    #[test]
    fn two_nodes_one_link() {
        let m = model(&[(0, 100), (1, 100)], &[(0, 1, 100)]);
        let g = layout(&m, &small_options()).unwrap();
        assert_eq!((g.width, g.height), (100_000, 50_000));
        assert_eq!(
            boxes(&g),
            vec![(0, 0, 2_000, 50_000), (98_000, 0, 2_000, 50_000)]
        );
        assert_eq!(
            g.links,
            vec![band(
                0,
                (2_000, 0, 50_000),
                (98_000, 0, 50_000),
                "M 20.00 0.00 C 500.00 0.00, 500.00 0.00, 980.00 0.00 \
                 L 980.00 500.00 C 500.00 500.00, 500.00 500.00, 20.00 500.00 Z"
            )]
        );
    }

    #[test]
    fn split_scales_by_the_fullest_column() {
        let m = model(&[(0, 100), (1, 60), (1, 40)], &[(0, 1, 60), (0, 2, 40)]);
        let g = layout(&m, &small_options()).unwrap();
        assert_eq!(
            boxes(&g),
            vec![
                (0, 500, 2_000, 49_000),
                (98_000, 0, 2_000, 29_400),
                (98_000, 30_400, 2_000, 19_600),
            ]
        );
        let sides: Vec<_> = g
            .links
            .iter()
            .map(|l| (l.x0, l.y0_top, l.y0_bottom, l.x1, l.y1_top, l.y1_bottom))
            .collect();
        assert_eq!(
            sides,
            vec![
                (2_000, 500, 29_900, 98_000, 0, 29_400),
                (2_000, 29_900, 49_500, 98_000, 30_400, 50_000),
            ]
        );
        assert_eq!(
            g.links[1].path,
            "M 20.00 299.00 C 500.00 299.00, 500.00 304.00, 980.00 304.00 \
             L 980.00 500.00 C 500.00 500.00, 500.00 495.00, 20.00 495.00 Z"
        );
    }

    #[test]
    fn bands_tile_nodes_without_gaps() {
        let m = reference_model();
        let g = layout(&m, &LayoutOptions::default()).unwrap();
        assert_eq!((g.nodes.len(), g.links.len()), (16, 14));
        for (index, node) in g.nodes.iter().enumerate() {
            assert_eq!(node.node, index);
            let mut outgoing = Vec::new();
            let mut incoming = Vec::new();
            for (link, band) in g.links.iter().enumerate() {
                assert_eq!(band.link, link);
                if m.links[link].source == index {
                    assert_eq!(band.x0, node.x + node.w);
                    outgoing.push((band.y0_top, band.y0_bottom));
                }
                if m.links[link].target == index {
                    assert_eq!(band.x1, node.x);
                    incoming.push((band.y1_top, band.y1_bottom));
                }
            }
            assert!(!outgoing.is_empty() || !incoming.is_empty());
            for mut side in [outgoing, incoming] {
                if side.is_empty() {
                    continue;
                }
                side.sort_unstable();
                assert_eq!(side[0].0, node.y);
                for pair in side.windows(2) {
                    assert_eq!(pair[0].1, pair[1].0);
                }
                assert_eq!(side[side.len() - 1].1, node.y + node.h);
            }
        }
    }

    #[test]
    fn columns_are_stacked_in_model_order_with_the_gap_and_centred() {
        let m = reference_model();
        let options = LayoutOptions::default();
        let g = layout(&m, &options).unwrap();
        let mut column_x = Vec::new();
        for column in 0..=5u8 {
            let members: Vec<&NodeBox> = g
                .nodes
                .iter()
                .filter(|n| m.nodes[n.node].column == column)
                .collect();
            assert!(!members.is_empty());
            for pair in members.windows(2) {
                assert_eq!(pair[1].y, pair[0].y + pair[0].h + options.node_gap);
            }
            assert!(members.iter().all(|n| n.x == members[0].x));
            assert!(members.iter().all(|n| n.w == options.node_width));
            let top = members[0].y;
            let last = members[members.len() - 1];
            let bottom = options.height - (last.y + last.h);
            assert!((top - bottom).abs() <= 1, "column {column}: {top} {bottom}");
            assert!(top >= 0 && bottom >= 0, "column {column}");
            column_x.push(members[0].x);
        }
        assert_eq!(column_x, vec![0, 23_640, 47_280, 70_920, 94_560, 118_200]);
    }

    #[test]
    fn the_fullest_column_sets_the_scale_for_all() {
        let g = layout(&reference_model(), &LayoutOptions::default()).unwrap();
        assert_eq!(
            boxes(&g)[6..10],
            [
                (70_920, 0, 1_800, 22_080),
                (70_920, 23_680, 1_800, 1_104),
                (70_920, 26_384, 1_800, 11_592),
                (70_920, 39_576, 1_800, 20_424),
            ]
        );
        assert_eq!(boxes(&g)[2], (23_640, 1_462, 1_800, 55_200));
    }

    #[test]
    fn bands_follow_cumulative_rounding() {
        let options = LayoutOptions {
            width: 10_000,
            height: 1_000,
            node_width: 100,
            node_gap: 0,
        };
        let m = model(
            &[(0, 3), (1, 1), (1, 1), (1, 1)],
            &[(0, 1, 1), (0, 2, 1), (0, 3, 1)],
        );
        let g = layout(&m, &options).unwrap();
        assert_eq!(g.nodes[0].h, 1_000);
        let heights: Vec<i64> = g.nodes[1..].iter().map(|n| n.h).collect();
        assert_eq!(heights, vec![333, 333, 333]);
        assert_eq!(g.nodes[1].y, 1);
        let source: Vec<(i64, i64)> = g.links.iter().map(|l| (l.y0_top, l.y0_bottom)).collect();
        assert_eq!(source, vec![(0, 333), (333, 667), (667, 1_000)]);
        let target: Vec<(i64, i64)> = g.links.iter().map(|l| (l.y1_top, l.y1_bottom)).collect();
        assert_eq!(target, vec![(1, 334), (334, 667), (667, 1_000)]);
    }

    #[test]
    fn source_bands_follow_the_target_order() {
        let m = model(&[(0, 100), (1, 40), (1, 60)], &[(0, 2, 60), (0, 1, 40)]);
        let g = layout(&m, &small_options()).unwrap();
        assert!(g.nodes[1].y < g.nodes[2].y);
        assert_eq!((g.links[1].y0_top, g.links[1].y0_bottom), (500, 20_100));
        assert_eq!((g.links[0].y0_top, g.links[0].y0_bottom), (20_100, 49_500));
    }

    #[test]
    fn target_bands_follow_the_source_order() {
        let m = model(&[(0, 30), (0, 70), (1, 100)], &[(1, 2, 70), (0, 2, 30)]);
        let g = layout(&m, &small_options()).unwrap();
        assert!(g.nodes[0].y < g.nodes[1].y);
        assert_eq!(g.links[1].y1_top, g.nodes[2].y);
        assert_eq!(g.links[0].y1_top, g.links[1].y1_bottom);
        assert_eq!(g.links[0].y1_bottom, g.nodes[2].y + g.nodes[2].h);
    }

    #[test]
    fn an_empty_column_keeps_its_slot() {
        let m = model(&[(0, 10), (2, 10), (3, 10)], &[(0, 1, 10), (1, 2, 10)]);
        let g = layout(&m, &small_options()).unwrap();
        let xs: Vec<i64> = g.nodes.iter().map(|n| n.x).collect();
        assert_eq!(xs, vec![0, 65_333, 98_000]);
        let m = model(&[(1, 10), (2, 10)], &[(0, 1, 10)]);
        let g = layout(&m, &small_options()).unwrap();
        let xs: Vec<i64> = g.nodes.iter().map(|n| n.x).collect();
        assert_eq!(xs, vec![49_000, 98_000]);
    }

    #[test]
    fn a_single_column_sits_at_x_zero() {
        let g = layout(&model(&[(0, 10)], &[]), &small_options()).unwrap();
        assert_eq!(boxes(&g), vec![(0, 0, 2_000, 50_000)]);
        assert!(g.links.is_empty());
    }

    #[test]
    fn x_and_the_curve_midpoint_round_half_away_from_zero() {
        let options = LayoutOptions {
            width: 4_001,
            height: 1_000,
            node_width: 1_000,
            node_gap: 0,
        };
        let m = model(&[(0, 5), (1, 5), (2, 5)], &[(0, 1, 5), (1, 2, 5)]);
        let g = layout(&m, &options).unwrap();
        let xs: Vec<i64> = g.nodes.iter().map(|n| n.x).collect();
        assert_eq!(xs, vec![0, 1_501, 3_001]);
        assert_eq!(
            g.links[0].path,
            "M 10.00 0.00 C 12.51 0.00, 12.51 0.00, 15.01 0.00 \
             L 15.01 10.00 C 12.51 10.00, 12.51 10.00, 10.00 10.00 Z"
        );
        assert_eq!(
            g.links[1].path,
            "M 25.01 0.00 C 27.51 0.00, 27.51 0.00, 30.01 0.00 \
             L 30.01 10.00 C 27.51 10.00, 27.51 10.00, 25.01 10.00 Z"
        );
    }

    #[test]
    fn px_has_two_decimals_and_a_sign() {
        assert_eq!(px(0), "0.00");
        assert_eq!(px(5), "0.05");
        assert_eq!(px(-5), "-0.05");
        assert_eq!(px(100), "1.00");
        assert_eq!(px(-100), "-1.00");
        assert_eq!(px(123_456), "1234.56");
        assert_eq!(px(-123_456), "-1234.56");
        assert_eq!(px(i64::MAX), "92233720368547758.07");
        assert_eq!(px(i64::MIN), "-92233720368547758.08");
    }

    #[test]
    fn huge_values_do_not_overflow() {
        let m = model(&[(0, i64::MAX), (1, i64::MAX)], &[(0, 1, i64::MAX)]);
        let g = layout(&m, &small_options()).unwrap();
        assert_eq!(g.nodes[0].h, 50_000);
        assert_eq!(g.links[0].y0_bottom, 50_000);
    }

    #[test]
    fn invalid_options_are_rejected() {
        let ok = small_options();
        let m = model(&[(0, 10), (1, 6), (1, 4)], &[(0, 1, 6), (0, 2, 4)]);
        assert!(layout(&m, &ok).is_ok());
        let unusable = [
            LayoutOptions { width: 0, ..ok },
            LayoutOptions { width: -1, ..ok },
            LayoutOptions { height: 0, ..ok },
            LayoutOptions { height: -1, ..ok },
            LayoutOptions {
                node_width: 0,
                ..ok
            },
            LayoutOptions {
                node_width: -1,
                ..ok
            },
            LayoutOptions { node_gap: -1, ..ok },
        ];
        let too_small_for_the_model = [
            LayoutOptions {
                height: 1_000,
                ..ok
            },
            LayoutOptions { width: 3_999, ..ok },
        ];
        for options in unusable {
            assert_eq!(
                layout(&SankeyModel::default(), &options),
                Err(CoreError::InvalidAmount),
                "{options:?}"
            );
            assert_eq!(
                layout(&m, &options),
                Err(CoreError::InvalidAmount),
                "{options:?}"
            );
        }
        for options in too_small_for_the_model {
            assert_eq!(
                layout(&m, &options),
                Err(CoreError::InvalidAmount),
                "{options:?}"
            );
        }
        assert!(layout(&m, &LayoutOptions { width: 4_000, ..ok }).is_ok());
        assert!(
            layout(
                &m,
                &LayoutOptions {
                    height: 1_001,
                    ..ok
                }
            )
            .is_ok()
        );
    }

    /// `count` nodes in column 0 that all flow into one node of column 1.
    fn crowded(count: usize) -> SankeyModel {
        let mut nodes = vec![(0, 1); count];
        nodes.push((1, count as i64));
        let links: Vec<(usize, usize, i64)> = (0..count).map(|index| (index, count, 1)).collect();
        model(&nodes, &links)
    }

    #[test]
    fn a_column_holds_as_many_nodes_as_its_gaps_leave_room_for() {
        assert_eq!(LayoutOptions::default().max_column_nodes(), 38);
        assert_eq!(small_options().max_column_nodes(), 50);
        let tight = LayoutOptions {
            height: 1_600,
            node_gap: 1_600,
            ..LayoutOptions::default()
        };
        assert_eq!(tight.max_column_nodes(), 1);
        let loose = LayoutOptions {
            node_gap: 0,
            ..LayoutOptions::default()
        };
        assert_eq!(loose.max_column_nodes(), usize::MAX);
        let flat = LayoutOptions {
            height: 0,
            ..LayoutOptions::default()
        };
        assert_eq!(flat.max_column_nodes(), 0);
        for options in [LayoutOptions::default(), small_options(), tight] {
            let room = options.max_column_nodes();
            assert!(layout(&crowded(room), &options).is_ok(), "{options:?}");
            assert_eq!(
                layout(&crowded(room + 1), &options),
                Err(CoreError::InvalidAmount),
                "{options:?}"
            );
        }
    }

    #[test]
    fn a_broken_model_is_rejected() {
        let mut m = model(&[(0, 10), (1, 10)], &[(0, 1, 10)]);
        m.links[0].value = 9;
        assert_eq!(layout(&m, &small_options()), Err(CoreError::InvalidAmount));
    }

    #[test]
    fn same_input_same_geometry() {
        let options = LayoutOptions::default();
        let first = layout(&reference_model(), &options).unwrap();
        let rebuilt = from_statement(&reference_statement()).unwrap();
        let second = layout(&rebuilt, &options).unwrap();
        assert_eq!(first, second);
        assert_eq!(first, layout(&rebuilt, &options).unwrap());
    }

    #[test]
    fn empty_model() {
        let g = layout(&SankeyModel::default(), &LayoutOptions::default()).unwrap();
        assert_eq!(
            g,
            SankeyGeometry {
                width: 120_000,
                height: 60_000,
                nodes: Vec::new(),
                links: Vec::new(),
            }
        );
    }
}
