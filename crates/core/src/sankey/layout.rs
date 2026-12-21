use std::cmp::Reverse;

use super::SankeyModel;
#[cfg(doc)]
use super::SankeyNodeId;
use crate::CoreError;

/// The canvas, node and label sizes of a Sankey, in centi-pixels (1/100 px).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayoutOptions {
    pub width: i64,
    pub height: i64,
    pub node_width: i64,
    /// The vertical space between two nodes of a column.
    pub node_gap: i64,
    /// The empty band kept on all four sides: nodes and bands are laid out inside the canvas
    /// less this margin. Labels may use it.
    pub margin: i64,
    /// The height of a label block (the name and the amount below it).
    pub label_height: i64,
    /// The horizontal space between a node and its label.
    pub label_gap: i64,
}

impl Default for LayoutOptions {
    /// 1200 × 600 px, nodes 18 px wide and 16 px apart, a 16 px margin, labels 28 px tall and
    /// 6 px from their node.
    fn default() -> Self {
        LayoutOptions {
            width: 120_000,
            height: 60_000,
            node_width: 1_800,
            node_gap: 1_600,
            margin: 1_600,
            label_height: 2_800,
            label_gap: 600,
        }
    }
}

impl LayoutOptions {
    /// The height left for the nodes once the margin is taken off the top and the bottom.
    fn inner_height(&self) -> i128 {
        i128::from(self.height) - 2 * i128::from(self.margin)
    }

    /// The width left for the nodes once the margin is taken off the left and the right.
    fn inner_width(&self) -> i128 {
        i128::from(self.width) - 2 * i128::from(self.margin)
    }

    /// The most nodes one column can hold: the gaps between them must leave some of the height
    /// inside the margin for the nodes themselves, `node_gap × (n - 1) < height - 2 × margin`.
    /// [`layout`] refuses a model with a column of more nodes with [`CoreError::InvalidAmount`];
    /// see [`SankeyModel::largest_column`]. Without a gap there is no limit (`usize::MAX`); with
    /// no height inside the margin there is no room at all (0). The default 1200 × 600 px takes
    /// 36.
    pub fn max_column_nodes(&self) -> usize {
        let room = self.inner_height();
        if room <= 0 {
            return 0;
        }
        if self.node_gap <= 0 {
            return usize::MAX;
        }
        usize::try_from((room - 1) / i128::from(self.node_gap) + 1).unwrap_or(usize::MAX)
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

/// Which side of its anchor point a label's text runs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelAnchor {
    /// The text starts at `x` and runs right: the label is right of its node.
    Start,
    /// The text ends at `x`: the label is left of its node (the last column).
    End,
}

/// Where the label of a node is drawn, in centi-pixels. `node` is its index in
/// [`SankeyModel::nodes`]; `y` is the centre of the label block. A label with `visible: false`
/// would collide with its neighbours, or run into the next column ([`fit_label_widths`]): it is
/// left out of the drawing and shown only on hover (owner decision D7-C).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelBox {
    pub node: usize,
    pub x: i64,
    pub y: i64,
    pub anchor: LabelAnchor,
    pub visible: bool,
}

/// The picture of a [`SankeyModel`], computed once so that the app, the SVG/PNG and the PDF all
/// draw the same thing. `nodes[i].node == i` and `links[i].link == i`; links are drawn in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SankeyGeometry {
    pub width: i64,
    pub height: i64,
    pub nodes: Vec<NodeBox>,
    pub links: Vec<LinkBand>,
    /// One label per node, in node order: `labels[i].node == i`.
    pub labels: Vec<LabelBox>,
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

/// The tightest column sets the scale: `k = min over columns of (inner height - gaps) / Σ values`,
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
        let room = options.inner_height() - gaps;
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

/// Column `c` of `n` starts at `margin + c × (inner width - node_width) / (n - 1)` (half away
/// from zero); each column is stacked in model order with `node_gap` between nodes and centred
/// vertically inside the margin. A column whose rounded node heights add up to more than the
/// inner height (by less than half a centi-pixel per node) overflows evenly at the top and the
/// bottom.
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
    let margin = i128::from(options.margin);
    let span = options.inner_width() - i128::from(options.node_width);
    let gap = i128::from(options.node_gap);
    for (column, members) in columns.iter().enumerate() {
        if members.is_empty() {
            continue;
        }
        let x = match columns.len() {
            1 => to_i64(margin)?,
            count => to_i64(margin + divide_half_away(span * column as i128, count as i128 - 1))?,
        };
        let mut stacked = gap * (members.len() as i128 - 1);
        for &index in members {
            let h = scale.apply(i128::from(model.nodes[index].value))?;
            boxes[index].h = h;
            stacked += i128::from(h);
        }
        let mut y = margin + divide_half_away(options.inner_height() - stacked, 2);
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

/// How far `centre` is from the vertical span `[y, y + h]` of `node` (0 inside it).
fn distance(centre: i128, node: &NodeBox) -> i128 {
    let (top, bottom) = (i128::from(node.y), i128::from(node.y) + i128::from(node.h));
    if centre < top {
        top - centre
    } else if centre > bottom {
        centre - bottom
    } else {
        0
    }
}

/// Whether a label centred at `centre` cannot stay where it is: its block leaves the canvas, it
/// is more than half its height outside its node's span, or, outside that span, it is not
/// strictly closer to its own node than to every other node of the column (it would seem to
/// name another node).
fn misplaced(
    centre: i128,
    node: usize,
    boxes: &[NodeBox],
    neighbours: &[usize],
    options: &LayoutOptions,
) -> bool {
    let height = i128::from(options.label_height);
    let canvas = 2 * i128::from(options.height);
    if 2 * centre < height || 2 * centre > canvas - height {
        return true;
    }
    let own = distance(centre, &boxes[node]);
    if 2 * own > height {
        return true;
    }
    own > 0
        && neighbours
            .iter()
            .filter(|&&other| other != node)
            .any(|&other| distance(centre, &boxes[other]) <= own)
}

/// The labels of a gap that collide with another one: those in a run of labels exactly
/// `label_height` apart that holds a misplaced label. A misplaced label touching no other one
/// (pushed by the canvas edge alone) is its own run.
fn colliding(centres: &[i128], offenders: &[usize], step: i128) -> Vec<usize> {
    let mut chosen = vec![false; centres.len()];
    for &offender in offenders {
        let mut first = offender;
        while first > 0 && centres[first] - centres[first - 1] <= step {
            first -= 1;
        }
        let mut last = offender;
        while last + 1 < centres.len() && centres[last + 1] - centres[last] <= step {
            last += 1;
        }
        chosen[first..=last].iter_mut().for_each(|c| *c = true);
    }
    (0..centres.len()).filter(|&i| chosen[i]).collect()
}

/// Places the labels of one gap, given as `(node, wanted centre)` sorted by wanted centre: each
/// is pushed down until it is at least `label_height` below the one above (and inside the top
/// of the canvas), then pulled up from the bottom so that none leaves the canvas.
fn spread(wanted: &[(usize, i128)], options: &LayoutOptions) -> Vec<i128> {
    let step = i128::from(options.label_height);
    let lowest = (step + 1) / 2;
    let highest = i128::from(options.height) - lowest;
    let mut centres: Vec<i128> = Vec::with_capacity(wanted.len());
    for &(_, centre) in wanted {
        let floor = centres.last().map_or(lowest, |above| above + step);
        centres.push(centre.max(floor));
    }
    let mut ceiling = highest;
    for centre in centres.iter_mut().rev() {
        *centre = (*centre).min(ceiling);
        ceiling = *centre - step;
    }
    centres
}

/// The labels of every node (see [`layout`]).
fn place_labels(
    model: &SankeyModel,
    boxes: &[NodeBox],
    columns: &[Vec<usize>],
    options: &LayoutOptions,
) -> Result<Vec<LabelBox>, CoreError> {
    let last = columns.len().saturating_sub(1);
    let mut labels = Vec::with_capacity(boxes.len());
    let mut gaps: Vec<Vec<(usize, i128)>> = vec![Vec::new(); columns.len().max(1)];
    for (node, b) in boxes.iter().enumerate() {
        let column = usize::from(model.nodes[node].column);
        let (x, anchor, gap) = if column == last && last > 0 {
            (
                b.x.checked_sub(options.label_gap),
                LabelAnchor::End,
                column - 1,
            )
        } else {
            (
                b.x.checked_add(b.w)
                    .and_then(|right| right.checked_add(options.label_gap)),
                LabelAnchor::Start,
                column,
            )
        };
        let centre = i128::from(b.y) + i128::from(b.h / 2);
        labels.push(LabelBox {
            node,
            x: x.ok_or(CoreError::Overflow)?,
            y: to_i64(centre)?,
            anchor,
            visible: true,
        });
        gaps[gap].push((node, centre));
    }
    for gap in &mut gaps {
        gap.sort_unstable_by_key(|&(node, centre)| (centre, node));
        // While a label cannot stay near its own node, one label of its collision run is hidden
        // and frees its room: breakdown lines before totals, then the smallest value, then the
        // later node.
        loop {
            let centres = spread(gap, options);
            let offenders: Vec<usize> = (0..gap.len())
                .filter(|&i| {
                    let node = gap[i].0;
                    let column = &columns[usize::from(model.nodes[node].column)];
                    misplaced(centres[i], node, boxes, column, options)
                })
                .collect();
            if offenders.is_empty() {
                for (&(node, _), &centre) in gap.iter().zip(&centres) {
                    labels[node].y = to_i64(centre)?;
                }
                break;
            }
            let step = i128::from(options.label_height);
            let dropped = colliding(&centres, &offenders, step)
                .into_iter()
                .min_by_key(|&i| {
                    let node = gap[i].0;
                    let id = model.nodes[node].id;
                    (!id.is_breakdown(), model.nodes[node].value, Reverse(node))
                })
                .ok_or(CoreError::InvalidAmount)?;
            labels[gap[dropped].0].visible = false;
            gap.remove(dropped);
        }
    }
    Ok(labels)
}

/// Lays `model` out on a canvas of `options` size (spec §8.3), in centi-pixels.
///
/// - **Margin.** Nodes and bands are laid out inside the canvas less `margin` on all four
///   sides; the inner width and height are `width - 2 × margin` and `height - 2 × margin`.
/// - **Columns.** There are `n` columns, where `n` is the highest column present in the model
///   plus one; an empty column in between (or before the first node) keeps its slot, so a node
///   always sits where its column says. Column `c` starts at `x = margin + c × (inner width -
///   node_width) / (n - 1)`, half away from zero (one column: `x = margin`).
/// - **Scale.** One scale for the whole picture, `k = min over columns of (inner height -
///   node_gap × (count - 1)) / Σ values`, kept as an exact ratio and applied with `i128`, half
///   away from zero. A node is `value × k` tall; columns are stacked in model order and centred
///   vertically inside the margin.
/// - **Bands.** Offsets inside a node are cumulative, `round(cum × k)`, so the bands tile their
///   node with no gap or overlap. At the source they are ordered by the y of their target, at the
///   target by the y of their source.
/// - **Path.** Each band's `path` has two cubic Béziers whose control points sit at
///   `xm = (x0 + x1) / 2` (half away from zero when the sum is odd). Numbers are px with exactly
///   two decimals, formatted from the integers.
/// - **Labels.** One per node, shared by every renderer. A label is right of its node
///   ([`LabelAnchor::Start`], `x = node right edge + label_gap`), except in the last column of a
///   picture with more than one column, where it is left of it ([`LabelAnchor::End`], `x = node
///   left edge - label_gap`). The labels right of column `k` and those left of column `k + 1`
///   share the gap between the two columns and are placed together: sorted by node centre
///   (`y + h / 2`, ties by node), each pushed down to at least `label_height` below the one
///   above and to the top of the canvas, then pulled up from the bottom so that every block
///   lies inside `[0, height]`. A label is misplaced when its block leaves the canvas, when it
///   ends more than `label_height / 2` outside its node's `[y, y + h]`, or when, outside that
///   span, it is not strictly closer to its own node than to every other node of the column.
///   While some label of the gap is misplaced, one label of its collision run (the labels
///   exactly `label_height` apart around it; the label alone when it touches none) is hidden
///   (`visible: false`, left at its node's centre) and the gap is placed again without it. The
///   label given up is a breakdown line ([`SankeyNodeId::is_breakdown`]) before a total, then
///   the smallest value, then the later node. Visible labels of one gap are therefore never
///   closer than `label_height`.
///
/// An empty model gives an empty geometry. The model is checked with [`SankeyModel::validate`];
/// unusable options are [`CoreError::InvalidAmount`]: a width, height, node width or label
/// height that is not positive, a negative gap, margin or label gap, a margin that leaves no
/// width or height inside it, a height that the gaps of some column use up entirely, or a width
/// that cannot fit `n` columns of nodes side by side inside the margin. Sizes too large to
/// compute are [`CoreError::Overflow`].
pub fn layout(model: &SankeyModel, options: &LayoutOptions) -> Result<SankeyGeometry, CoreError> {
    if options.width <= 0
        || options.height <= 0
        || options.node_width <= 0
        || options.node_gap < 0
        || options.margin < 0
        || options.label_height <= 0
        || options.label_gap < 0
        || options.inner_width() <= 0
        || options.inner_height() <= 0
    {
        return Err(CoreError::InvalidAmount);
    }
    model.validate()?;
    let columns = group_by_column(model);
    if options.inner_width() < i128::from(options.node_width) * columns.len() as i128 {
        return Err(CoreError::InvalidAmount);
    }
    let mut geometry = SankeyGeometry {
        width: options.width,
        height: options.height,
        nodes: Vec::new(),
        links: Vec::new(),
        labels: Vec::new(),
    };
    if columns.is_empty() {
        return Ok(geometry);
    }
    let scale = scale_of(model, &columns, options)?;
    geometry.nodes = place_nodes(model, &columns, scale, options)?;
    geometry.links = place_links(model, &geometry.nodes, scale)?;
    geometry.labels = place_labels(model, &geometry.nodes, &columns, options)?;
    Ok(geometry)
}

/// Centi-pixels as px with exactly two decimals, from the integer: `-5` is `"-0.05"`.
fn px(centi: i64) -> String {
    let sign = if centi < 0 { "-" } else { "" };
    let magnitude = centi.unsigned_abs();
    format!("{sign}{}.{:02}", magnitude / 100, magnitude % 100)
}

/// The estimated width of one character of a label, in centi-pixels: the average advance of the
/// bundled Inter at the label sizes (names in 12 px SemiBold, amounts in 11 px Regular) over
/// typical category names, statement lines and amounts, rounded up to 0.1 px. It is an average: a
/// label in capitals can be about a quarter wider than estimated.
pub const LABEL_CHAR_WIDTH: i64 = 620;

/// The estimated width of a label of `lines`: the characters of the longest line times
/// `char_width` (see [`LABEL_CHAR_WIDTH`]), or `i64::MAX` when that does not fit.
pub fn label_width(lines: &[&str], char_width: i64) -> i64 {
    let longest = lines.iter().map(|line| line.chars().count()).max();
    i64::try_from(longest.unwrap_or(0))
        .unwrap_or(i64::MAX)
        .saturating_mul(char_width)
}

/// Hides the labels of `geometry` that are too wide for the space beside their node. `widths`
/// has the width of each node's label, in node order, in centi-pixels; `options` are those the
/// geometry was laid out with.
///
/// A [`LabelAnchor::Start`] label may run up to `label_gap` before the next column that has
/// nodes, an [`LabelAnchor::End`] label back to `label_gap` after the previous one; with no such
/// column the edge of the canvas takes its place. A visible label that runs further gets
/// `visible: false`. Nothing moves and a hidden label is never shown again, so the choice
/// [`layout`] made between crowded labels (breakdown lines give way before totals) stands. Each
/// label is judged by its own width alone, so a total is hidden only when it does not fit itself.
///
/// As many widths as nodes are needed, otherwise it is [`CoreError::InvalidAmount`] and the
/// geometry is left as it was.
pub fn fit_label_widths(
    geometry: &mut SankeyGeometry,
    widths: &[i64],
    options: &LayoutOptions,
) -> Result<(), CoreError> {
    let nodes = &geometry.nodes;
    if widths.len() != nodes.len() || geometry.labels.len() != nodes.len() {
        return Err(CoreError::InvalidAmount);
    }
    let gap = i128::from(options.label_gap);
    // `labels[i].node == i`, so the three lists run in step.
    for ((label, own), &width) in geometry.labels.iter_mut().zip(nodes).zip(widths) {
        let (x, width) = (i128::from(label.x), i128::from(width));
        let fits = match label.anchor {
            LabelAnchor::Start => {
                let next = nodes.iter().map(|n| n.x).filter(|&x| x > own.x).min();
                x + width <= i128::from(next.unwrap_or(geometry.width)) - gap
            }
            LabelAnchor::End => {
                let previous = nodes
                    .iter()
                    .filter(|n| n.x < own.x)
                    .map(|n| i128::from(n.x) + i128::from(n.w))
                    .max();
                x - width >= previous.unwrap_or(0) + gap
            }
        };
        label.visible &= fits;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sankey::fixtures::{
        crowded_model, model, reference_model, reference_statement, small_options,
    };
    use crate::sankey::{SankeyNodeId, from_statement};

    /// The default options without the margin, so that the Phase 3 numbers still hold.
    fn no_margin() -> LayoutOptions {
        LayoutOptions {
            margin: 0,
            ..LayoutOptions::default()
        }
    }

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
                margin: 1_600,
                label_height: 2_800,
                label_gap: 600,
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
        let options = no_margin();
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
        let g = layout(&reference_model(), &no_margin()).unwrap();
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
            margin: 0,
            label_height: 2_800,
            label_gap: 600,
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
            margin: 0,
            label_height: 2_800,
            label_gap: 600,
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
            LayoutOptions { margin: -1, ..ok },
            LayoutOptions {
                label_height: 0,
                ..ok
            },
            LayoutOptions {
                label_height: -1,
                ..ok
            },
            LayoutOptions {
                label_gap: -1,
                ..ok
            },
            LayoutOptions {
                margin: 25_000,
                ..ok
            },
            LayoutOptions {
                margin: 50_000,
                ..ok
            },
        ];
        let too_small_for_the_model = [
            LayoutOptions {
                height: 1_000,
                ..ok
            },
            LayoutOptions { width: 3_999, ..ok },
            LayoutOptions {
                width: 5_999,
                margin: 1_000,
                ..ok
            },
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
                    width: 6_000,
                    margin: 1_000,
                    ..ok
                }
            )
            .is_ok()
        );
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
        assert_eq!(LayoutOptions::default().max_column_nodes(), 36);
        assert_eq!(no_margin().max_column_nodes(), 38);
        assert_eq!(small_options().max_column_nodes(), 50);
        let tight = LayoutOptions {
            height: 1_600,
            node_gap: 1_600,
            ..no_margin()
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
        let squeezed = LayoutOptions {
            height: 3_200,
            ..LayoutOptions::default()
        };
        assert_eq!(squeezed.max_column_nodes(), 0);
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
    fn margin_insets_nodes() {
        let options = LayoutOptions::default();
        for m in [reference_model(), crowded_model()] {
            let g = layout(&m, &options).unwrap();
            let first = g
                .nodes
                .iter()
                .filter(|n| m.nodes[n.node].column == 0)
                .min_by_key(|n| n.y)
                .unwrap();
            assert_eq!(first.x, 1_600);
            assert!(first.y >= 1_600, "{first:?}");
            // A full column may overflow by its rounding, under half a centi-pixel per node.
            let slack = 6;
            for node in &g.nodes {
                assert!(node.x >= 1_600 && node.x + node.w <= 120_000 - 1_600);
                assert!(node.y >= 1_600 - slack, "{node:?}");
                assert!(node.y + node.h <= 60_000 - 1_600 + slack, "{node:?}");
            }
            let last = g.nodes.iter().map(|n| n.x).max().unwrap();
            assert_eq!(last, 120_000 - 1_600 - 1_800);
        }
    }

    /// The gap a label is placed in: right of column `k` or left of column `k + 1`.
    fn gap_of(m: &SankeyModel, label: &LabelBox) -> u8 {
        let column = m.nodes[label.node].column;
        match label.anchor {
            LabelAnchor::Start => column,
            LabelAnchor::End => column - 1,
        }
    }

    #[test]
    fn visible_labels_never_overlap() {
        let options = LayoutOptions::default();
        let crowded_month = crowded_model();
        assert_eq!(crowded_month.largest_column(), 11);
        for m in [reference_model(), crowded_month] {
            let g = layout(&m, &options).unwrap();
            assert_eq!(g.labels.len(), m.nodes.len());
            let last_gap = g.labels.iter().map(|l| gap_of(&m, l)).max().unwrap();
            assert_eq!(last_gap, 4);
            for gap in 0..=last_gap {
                let mut ys: Vec<i64> = g
                    .labels
                    .iter()
                    .filter(|l| l.visible && gap_of(&m, l) == gap)
                    .map(|l| l.y)
                    .collect();
                assert!(!ys.is_empty(), "gap {gap}");
                ys.sort_unstable();
                for pair in ys.windows(2) {
                    assert!(
                        pair[1] - pair[0] >= options.label_height,
                        "gap {gap}: {ys:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn labels_stay_inside_the_canvas() {
        let squat = LayoutOptions {
            width: 40_000,
            height: 30_000,
            ..LayoutOptions::default()
        };
        for options in [LayoutOptions::default(), squat, small_options()] {
            for m in [reference_model(), crowded_model()] {
                let g = layout(&m, &options).unwrap();
                for label in g.labels.iter().filter(|l| l.visible) {
                    let half = options.label_height / 2;
                    assert!(label.y - half >= 0, "{label:?}");
                    assert!(label.y + half <= options.height, "{label:?}");
                    let node = &g.nodes[label.node];
                    assert!(label.y >= node.y - half, "{label:?} {node:?}");
                    assert!(label.y <= node.y + node.h + half, "{label:?} {node:?}");
                    let own = distance(i128::from(label.y), node);
                    if own > 0 {
                        for other in g.nodes.iter().filter(|n| {
                            n.node != label.node
                                && m.nodes[n.node].column == m.nodes[label.node].column
                        }) {
                            assert!(distance(i128::from(label.y), other) > own, "{label:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_tiny_node_between_big_ones_hides_its_label() {
        let options = LayoutOptions {
            width: 10_000,
            height: 10_000,
            node_width: 100,
            node_gap: 100,
            margin: 0,
            label_height: 2_800,
            label_gap: 600,
        };
        let m = model(
            &[
                (0, 3_000),
                (0, 10),
                (0, 3_000),
                (0, 3_890),
                (1, 9_900),
                (2, 9_900),
            ],
            &[
                (0, 4, 3_000),
                (1, 4, 10),
                (2, 4, 3_000),
                (3, 4, 3_890),
                (4, 5, 9_900),
            ],
        );
        let g = layout(&m, &options).unwrap();
        let visible: Vec<bool> = g.labels.iter().map(|l| l.visible).collect();
        assert_eq!(visible, vec![true, false, true, true, true, true]);
        let tiny = &g.nodes[1];
        assert_eq!(g.labels[1].y, tiny.y + tiny.h / 2);
        for i in [0, 2, 3] {
            assert_eq!(g.labels[i].y, g.nodes[i].y + g.nodes[i].h / 2);
        }

        let roomy = LayoutOptions {
            height: 100_000,
            ..options
        };
        let g = layout(&m, &roomy).unwrap();
        assert!(g.labels.iter().all(|l| l.visible), "{:?}", g.labels);
    }

    #[test]
    fn a_label_never_sits_nearer_another_node_than_its_own() {
        let options = LayoutOptions {
            width: 10_000,
            height: 100_000,
            node_width: 100,
            node_gap: 1_000,
            margin: 0,
            label_height: 2_000,
            label_gap: 600,
        };
        let m = model(
            &[
                (0, 40_000),
                (0, 10),
                (0, 10),
                (0, 59_980),
                (1, 100_000),
                (2, 100_000),
            ],
            &[
                (0, 4, 40_000),
                (1, 4, 10),
                (2, 4, 10),
                (3, 4, 59_980),
                (4, 5, 100_000),
            ],
        );
        let g = layout(&m, &options).unwrap();
        let (second, big) = (&g.nodes[2], &g.nodes[3]);
        let pushed = i128::from(g.nodes[1].y + g.nodes[1].h / 2 + options.label_height);
        assert!(2 * distance(pushed, second) <= i128::from(options.label_height));
        assert!(distance(pushed, big) < distance(pushed, second));
        let visible: Vec<bool> = g.labels.iter().map(|l| l.visible).collect();
        assert_eq!(visible, vec![true, true, false, true, true, true]);
        assert_eq!(g.labels[1].y, g.nodes[1].y + g.nodes[1].h / 2);
    }

    #[test]
    fn totals_keep_their_labels_before_categories() {
        let m = crowded_model();
        let g = layout(&m, &LayoutOptions::default()).unwrap();
        for id in [SankeyNodeId::IncomeTax, SankeyNodeId::NetProfit] {
            let node = m.nodes.iter().position(|n| n.id == id).unwrap();
            assert!(g.labels[node].visible, "{id:?}");
        }
        for (label, node) in g.labels.iter().zip(&m.nodes) {
            if !node.id.is_breakdown() {
                assert!(label.visible, "{:?}", node.id);
            }
        }
        assert!(g.labels.iter().any(|l| !l.visible));
    }

    #[test]
    fn close_labels_are_pushed_down_then_pulled_up() {
        let options = LayoutOptions {
            width: 10_000,
            height: 10_000,
            node_width: 100,
            node_gap: 100,
            margin: 0,
            label_height: 3_300,
            label_gap: 600,
        };
        let m = model(
            &[(0, 1), (0, 1), (0, 1), (1, 3), (2, 3)],
            &[(0, 3, 1), (1, 3, 1), (2, 3, 1), (3, 4, 3)],
        );
        let g = layout(&m, &options).unwrap();
        let centres: Vec<i64> = g.nodes[..3].iter().map(|n| n.y + n.h / 2).collect();
        assert_eq!(centres, vec![1_632, 4_999, 8_366]);
        let ys: Vec<i64> = g.labels[..3].iter().map(|l| l.y).collect();
        assert_eq!(ys, vec![1_650, centres[1], 8_350]);
        assert!(g.labels.iter().all(|l| l.visible));
        let roomy = LayoutOptions {
            label_height: 2_800,
            ..options
        };
        let g = layout(&m, &roomy).unwrap();
        let ys: Vec<i64> = g.labels[..3].iter().map(|l| l.y).collect();
        assert_eq!(ys, centres);
    }

    #[test]
    fn label_sides_follow_the_column() {
        let options = LayoutOptions::default();
        let m = reference_model();
        let g = layout(&m, &options).unwrap();
        let last = m.nodes.iter().map(|n| n.column).max().unwrap();
        for (index, label) in g.labels.iter().enumerate() {
            assert_eq!(label.node, index);
            let node = &g.nodes[index];
            if m.nodes[index].column == last {
                assert_eq!(label.anchor, LabelAnchor::End);
                assert_eq!(label.x, node.x - options.label_gap);
            } else {
                assert_eq!(label.anchor, LabelAnchor::Start);
                assert_eq!(label.x, node.x + node.w + options.label_gap);
            }
        }
        let single = layout(&model(&[(0, 10), (0, 5)], &[]), &small_options()).unwrap();
        assert!(
            single
                .labels
                .iter()
                .all(|l| l.anchor == LabelAnchor::Start && l.x == 2_600)
        );
    }

    #[test]
    fn same_input_same_labels() {
        let options = LayoutOptions::default();
        let first = layout(&crowded_model(), &options).unwrap();
        let second = layout(&crowded_model(), &options).unwrap();
        assert_eq!(first.labels, second.labels);
        assert!(first.labels.iter().any(|l| !l.visible));
        let reference = layout(&reference_model(), &options).unwrap();
        assert_eq!(
            reference.labels,
            layout(&from_statement(&reference_statement()).unwrap(), &options)
                .unwrap()
                .labels
        );
    }

    /// The labels of the reference model with every width 0 except those given, by node id.
    fn fitted(widths: &[(SankeyNodeId, i64)]) -> (SankeyModel, SankeyGeometry) {
        let options = LayoutOptions::default();
        let m = reference_model();
        let mut g = layout(&m, &options).unwrap();
        let mut all = vec![0; m.nodes.len()];
        for &(id, width) in widths {
            all[m.nodes.iter().position(|n| n.id == id).unwrap()] = width;
        }
        fit_label_widths(&mut g, &all, &options).unwrap();
        (m, g)
    }

    fn hidden(m: &SankeyModel, g: &SankeyGeometry) -> Vec<SankeyNodeId> {
        g.labels
            .iter()
            .filter(|l| !l.visible)
            .map(|l| m.nodes[l.node].id)
            .collect()
    }

    #[test]
    fn label_width_is_the_longest_line_in_characters() {
        assert_eq!(label_width(&["Mermas", "$1,234.50"], 100), 900);
        assert_eq!(label_width(&["ñandú", "$1"], 100), 500);
        assert_eq!(label_width(&[], 100), 0);
        assert_eq!(label_width(&["ab"], i64::MAX), i64::MAX);
    }

    #[test]
    fn long_label_crossing_the_next_column_is_hidden() {
        let long = label_width(&[&"n".repeat(40), "$7,000.00"], LABEL_CHAR_WIDTH);
        let short = label_width(&["Plomería", "$300.00"], LABEL_CHAR_WIDTH);
        let m = reference_model();
        let (first, second) = (m.nodes[0].id, m.nodes[1].id);
        let (m, g) = fitted(&[(first, long), (second, short)]);
        assert_eq!(hidden(&m, &g), vec![first]);

        // The text may end exactly `label_gap` before the next column, and no further.
        let room = 24_600 - 600 - 4_000;
        assert_eq!((g.labels[0].x, g.nodes[2].x), (4_000, 24_600));
        let (m, g) = fitted(&[(first, room), (second, room + 1)]);
        assert_eq!(hidden(&m, &g), vec![second]);
    }

    #[test]
    fn end_labels_check_the_previous_column() {
        // The last column starts at 1166 px and the one before it ends at 954 px.
        let room = (116_600 - 600) - (95_400 + 600);
        let (tax, net) = (SankeyNodeId::IncomeTax, SankeyNodeId::NetProfit);
        let (m, g) = fitted(&[(tax, room + 1), (net, room)]);
        assert_eq!(hidden(&m, &g), vec![tax]);
    }

    #[test]
    fn a_lone_column_checks_the_canvas_edge() {
        let options = small_options();
        let mut g = layout(&model(&[(0, 10), (0, 5)], &[]), &options).unwrap();
        let room = 100_000 - 600 - 2_600;
        fit_label_widths(&mut g, &[room, room + 1], &options).unwrap();
        assert_eq!((g.labels[0].visible, g.labels[1].visible), (true, false));
    }

    #[test]
    fn widths_must_match_nodes() {
        let options = LayoutOptions::default();
        let mut g = layout(&reference_model(), &options).unwrap();
        let before = g.clone();
        for count in [0, g.nodes.len() - 1, g.nodes.len() + 1] {
            assert_eq!(
                fit_label_widths(&mut g, &vec![i64::MAX; count], &options),
                Err(CoreError::InvalidAmount)
            );
        }
        assert_eq!(g, before);
    }

    #[test]
    fn fitting_never_shows_a_hidden_label() {
        let options = LayoutOptions::default();
        let before = layout(&crowded_model(), &options).unwrap();
        assert!(before.labels.iter().any(|l| !l.visible));
        let mut g = before.clone();
        fit_label_widths(&mut g, &vec![0; before.nodes.len()], &options).unwrap();
        assert_eq!(g, before);
        fit_label_widths(&mut g, &vec![i64::MAX; before.nodes.len()], &options).unwrap();
        assert!(g.labels.iter().all(|l| !l.visible));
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
                labels: Vec::new(),
            }
        );
    }
}
