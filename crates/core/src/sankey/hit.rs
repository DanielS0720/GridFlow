use super::layout::mid_x;
use super::{LinkBand, NodeBox, SankeyGeometry};

/// What lies under a point of the picture: a node or a link, by its index in the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    Node(usize),
    Link(usize),
}

/// Whether the point is in the node, which includes its top and left edges and excludes its
/// bottom and right ones, so that two touching nodes never both claim a point.
fn node_contains(node: &NodeBox, x: i64, y: i64) -> bool {
    let (x, y) = (i128::from(x), i128::from(y));
    let (left, top) = (i128::from(node.x), i128::from(node.y));
    x >= left && x < left + i128::from(node.w) && y >= top && y < top + i128::from(node.h)
}

fn cubic(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let u = 1.0 - t;
    u * u * u * p0 + 3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t * p3
}

/// Whether the point is between the two curves of the band. Both curves have their control
/// points at the same `xm`, so `x(t)` is the same for them, it only grows with `t`, and one
/// bisection of 40 steps finds the `t` where the curves are at the point's `x`. The band's
/// vertical extent at that `t` is then compared with `y`, edges included. This is geometry, not
/// money: it is done in `f64`.
fn band_contains(band: &LinkBand, x: i64, y: i64) -> bool {
    if x < band.x0 || x > band.x1 {
        return false;
    }
    let Ok(xm) = mid_x(band.x0, band.x1) else {
        return false;
    };
    let (x0, xm, x1) = (band.x0 as f64, xm as f64, band.x1 as f64);
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if cubic(x0, xm, xm, x1, middle) < x as f64 {
            low = middle;
        } else {
            high = middle;
        }
    }
    let t = (low + high) / 2.0;
    let (y0_top, y1_top) = (band.y0_top as f64, band.y1_top as f64);
    let (y0_bottom, y1_bottom) = (band.y0_bottom as f64, band.y1_bottom as f64);
    let top = cubic(y0_top, y0_top, y1_top, y1_top, t);
    let bottom = cubic(y0_bottom, y0_bottom, y1_bottom, y1_bottom, t);
    (top..=bottom).contains(&(y as f64))
}

impl SankeyGeometry {
    /// What is drawn at the point `(x, y)`, in centi-pixels from the top left of the picture.
    ///
    /// A node wins over any link; otherwise it is the last-drawn link whose band contains the
    /// point, which is the one on top where bands cross. A point on empty canvas, or outside
    /// the picture, is `None`.
    pub fn hit(&self, x: i64, y: i64) -> Option<HitTarget> {
        if let Some(node) = self.nodes.iter().find(|node| node_contains(node, x, y)) {
            return Some(HitTarget::Node(node.node));
        }
        self.links
            .iter()
            .rev()
            .find(|band| band_contains(band, x, y))
            .map(|band| HitTarget::Link(band.link))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sankey::fixtures::{model, reference_model, small_options};
    use crate::sankey::{LayoutOptions, layout};

    fn split() -> SankeyGeometry {
        let m = model(&[(0, 100), (1, 60), (1, 40)], &[(0, 1, 60), (0, 2, 40)]);
        layout(&m, &small_options()).unwrap()
    }

    #[test]
    fn hit_finds_nodes_and_links() {
        let g = split();
        assert_eq!(g.hit(99_000, 14_700), Some(HitTarget::Node(1)));
        assert_eq!(g.hit(99_000, 40_000), Some(HitTarget::Node(2)));
        assert_eq!(g.hit(1_000, 25_000), Some(HitTarget::Node(0)));
        assert_eq!(g.hit(50_000, 15_000), Some(HitTarget::Link(0)));
        assert_eq!(g.hit(50_000, 40_000), Some(HitTarget::Link(1)));
        assert_eq!(g.hit(50_000, 29_900), None);
        assert_eq!(g.hit(99_000, 29_900), None);
        assert_eq!(g.hit(1_000, 100), None);
    }

    #[test]
    fn a_two_node_picture_has_the_node_centre_and_the_band() {
        let m = model(&[(0, 100), (1, 100)], &[(0, 1, 100)]);
        let g = layout(&m, &small_options()).unwrap();
        assert_eq!(g.hit(99_000, 25_000), Some(HitTarget::Node(1)));
        assert_eq!(g.hit(50_000, 25_000), Some(HitTarget::Link(0)));
    }

    #[test]
    fn nodes_include_their_top_left_edge_and_exclude_the_bottom_right() {
        let g = split();
        assert_eq!(g.hit(98_000, 0), Some(HitTarget::Node(1)));
        assert_eq!(g.hit(99_999, 29_399), Some(HitTarget::Node(1)));
        assert_eq!(g.hit(99_999, 29_400), None);
        assert_eq!(g.hit(100_000, 15_000), None);
    }

    #[test]
    fn links_end_where_the_node_starts() {
        let g = split();
        assert_eq!(g.hit(97_999, 15_000), Some(HitTarget::Link(0)));
        assert_eq!(g.hit(2_001, 15_000), Some(HitTarget::Link(0)));
        assert_eq!(g.hit(1_999, 100), None);
    }

    #[test]
    fn the_last_drawn_link_wins_where_bands_overlap() {
        let m = model(
            &[(0, 50), (0, 50), (1, 50), (1, 50)],
            &[(0, 3, 50), (1, 2, 50)],
        );
        let options = LayoutOptions {
            width: 10_000,
            height: 1_000,
            node_width: 100,
            node_gap: 0,
            margin: 0,
            label_height: 2_800,
            label_gap: 600,
        };
        let g = layout(&m, &options).unwrap();
        assert_eq!(g.hit(5_000, 500), Some(HitTarget::Link(1)));
        assert_eq!(g.hit(5_000, 200), None);
    }

    #[test]
    fn outside_the_picture_nothing_is_hit() {
        let g = split();
        for (x, y) in [
            (-1, -1),
            (0, -1),
            (100_001, 25_000),
            (50_000, 60_000),
            (i64::MIN, i64::MAX),
            (i64::MAX, i64::MIN),
        ] {
            assert_eq!(g.hit(x, y), None, "{x} {y}");
        }
    }

    #[test]
    fn an_empty_picture_has_nothing_to_hit() {
        let g = layout(&Default::default(), &LayoutOptions::default()).unwrap();
        assert_eq!(g.hit(0, 0), None);
        assert_eq!(g.hit(60_000, 30_000), None);
    }

    #[test]
    fn hover_follows_the_nodes_inside_the_margin() {
        let options = LayoutOptions::default();
        assert!(options.margin > 0);
        let g = layout(&reference_model(), &options).unwrap();
        let first = &g.nodes[0];
        assert_eq!(first.x, options.margin);
        assert_eq!(g.hit(first.x, first.y), Some(HitTarget::Node(0)));
        assert_eq!(g.hit(first.x - 1, first.y), None);
        assert_eq!(g.hit(options.margin / 2, first.y + first.h / 2), None);
        for node in &g.nodes {
            assert_eq!(g.hit(node.x, node.y), Some(HitTarget::Node(node.node)));
            let inside = (node.x + node.w - 1, node.y + node.h - 1);
            assert_eq!(g.hit(inside.0, inside.1), Some(HitTarget::Node(node.node)));
        }
        let right = g.nodes.iter().map(|n| n.x + n.w).max().unwrap();
        assert_eq!(right, options.width - options.margin);
        assert_eq!(g.hit(right + options.margin / 2, 30_000), None);
    }

    #[test]
    fn every_node_and_link_of_the_reference_picture_can_be_hit() {
        let g = layout(&reference_model(), &LayoutOptions::default()).unwrap();
        for node in &g.nodes {
            let centre = (node.x + node.w / 2, node.y + node.h / 2);
            assert_eq!(
                g.hit(centre.0, centre.1),
                Some(HitTarget::Node(node.node)),
                "{node:?}"
            );
        }
        for band in &g.links {
            let x = (band.x0 + band.x1) / 2;
            let y = (band.y0_top + band.y0_bottom + band.y1_top + band.y1_bottom) / 4;
            match g.hit(x, y) {
                Some(HitTarget::Link(link)) => assert!(link >= band.link, "{band:?}"),
                other => panic!("{band:?}: {other:?}"),
            }
        }
    }
}
