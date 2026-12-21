//! The income-statement Sankey as an SVG document (spec §8.3, §8.4), drawn from the geometry
//! that `gridflow_core::sankey::layout` computes once for the app, the PNG and the PDF. Every
//! number is printed from integer centi-pixels, so the same input always gives the same bytes.

use std::fmt::Write as _;

use gridflow_core::Currency;
use gridflow_core::sankey::{
    LABEL_CHAR_WIDTH, LabelAnchor, LayoutOptions, SankeyModel, SankeyNodeId, SankeyNodeKind,
    fit_label_widths, label_width, layout,
};

use super::BrandColours;
use super::fonts::FONT_FAMILY;
use super::format;
use super::i18n::{Label, Lang, text};
use crate::error::ApiError;

/// Profit is green (spec §8.4).
const PROFIT: &str = "#2E7D32";
/// Cost, tax and loss are red (spec §8.4).
const COST_OR_LOSS: &str = "#C62828";
/// Revenue is neutral.
const NEUTRAL: &str = "#546E7A";
/// The background, so that the PNG is never transparent.
const BACKGROUND: &str = "#FFFFFF";
/// The opacity of a link band. The app draws its bands with it too (§4).
pub const LINK_OPACITY: &str = "0.35";
/// Where the baselines of a label's two lines sit, from the centre of its label block (placed
/// by the layout), in centi-pixels: the name just above the centre and the amount below it.
const NAME_BASELINE: i64 = -100;
const AMOUNT_BASELINE: i64 = 1_200;
/// A node name longer than this many characters is cut, ending in `…`.
const MAX_NAME_CHARS: usize = 40;
/// A message wraps at the canvas width less this margin on each side, in centi-pixels, at an
/// estimated 9 px per character of the 16 px Inter, with at least [`MIN_COLUMNS`] characters
/// a line. Its lines are this far apart, also in centi-pixels.
const MESSAGE_MARGIN: i64 = 2_000;
const MESSAGE_CHAR_WIDTH: i64 = 900;
const MESSAGE_LINE_HEIGHT: i64 = 2_200;
const MIN_COLUMNS: i64 = 8;

/// How the Sankey is dressed: the business's colours, the language of the fixed texts and the
/// currency the amounts are in (the base currency).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SankeyStyle {
    pub brand: BrandColours,
    pub lang: Lang,
    pub currency: Currency,
}

/// The fixed colour of a node kind (`#RRGGBB`), the same in the SVG, the PNG, the PDF and the
/// app (§4, §8.4). A link takes the colour of its source node.
pub fn kind_colour(kind: SankeyNodeKind) -> &'static str {
    match kind {
        SankeyNodeKind::Revenue => NEUTRAL,
        SankeyNodeKind::Profit => PROFIT,
        SankeyNodeKind::Cost | SankeyNodeKind::Loss | SankeyNodeKind::Tax => COST_OR_LOSS,
    }
}

/// Whether XML 1.0 allows `c` in a document. Characters it forbids (most control characters)
/// would make the whole SVG unreadable, so they are dropped.
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

/// `value` safe inside XML text or a double- or single-quoted attribute.
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if is_xml_char(c) => out.push(c),
            _ => {}
        }
    }
    out
}

/// `name` cut to [`MAX_NAME_CHARS`] characters (not bytes), the last one `…`, when it is
/// longer. The app cuts the labels it draws with it too (§4).
pub fn cut(name: &str) -> String {
    if name.chars().count() <= MAX_NAME_CHARS {
        return name.to_owned();
    }
    let mut out: String = name.chars().take(MAX_NAME_CHARS - 1).collect();
    out.push('…');
    out
}

/// A canvas size: whole pixels without decimals (`1200`), otherwise px with two decimals.
fn size(centi: i64) -> String {
    if centi % 100 == 0 {
        (centi / 100).to_string()
    } else {
        px(centi)
    }
}

/// The start of an SVG document: the root element and the white background, for a canvas of
/// `width` × `height` px.
fn open_svg(width: &str, height: &str) -> String {
    let mut svg = String::new();
    // Writing to a `String` cannot fail.
    let _ = writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{width}\" height=\"{height}\" \
         viewBox=\"0 0 {width} {height}\">"
    );
    let _ = writeln!(
        svg,
        "<rect x=\"0\" y=\"0\" width=\"{width}\" height=\"{height}\" fill=\"{BACKGROUND}\"/>"
    );
    svg
}

/// A document that only says `lines`, centred as a block on a canvas of `width` × `height`
/// centi-pixels, in the brand's secondary colour.
fn message_svg(width: i64, height: i64, lines: &[String], style: &SankeyStyle) -> String {
    let mut svg = open_svg(&size(width), &size(height));
    let secondary = escape(&style.brand.secondary);
    let above = MESSAGE_LINE_HEIGHT * (lines.len() as i64 - 1) / 2;
    let first = (height / 2).saturating_sub(above);
    for (index, line) in lines.iter().enumerate() {
        let y = first.saturating_add(MESSAGE_LINE_HEIGHT * index as i64);
        let _ = writeln!(
            svg,
            "<text x=\"{}\" y=\"{}\" text-anchor=\"middle\" font-family=\"{FONT_FAMILY}\" \
             font-size=\"16\" fill=\"{secondary}\">{}</text>",
            px(width / 2),
            px(y),
            escape(line),
        );
    }
    svg.push_str("</svg>\n");
    svg
}

/// `message` broken at spaces into lines that fit a canvas `width` centi-pixels wide. A word
/// longer than a line stays whole.
fn wrap(message: &str, width: i64) -> Vec<String> {
    let columns = (width.saturating_sub(2 * MESSAGE_MARGIN) / MESSAGE_CHAR_WIDTH).max(MIN_COLUMNS);
    let columns = usize::try_from(columns).unwrap_or(MIN_COLUMNS as usize);
    let mut lines: Vec<String> = Vec::new();
    for word in message.split_whitespace() {
        match lines.last_mut() {
            Some(line) if line.chars().count() + 1 + word.chars().count() <= columns => {
                line.push(' ');
                line.push_str(word);
            }
            _ => lines.push(word.to_owned()),
        }
    }
    lines
}

/// Why a Sankey cannot be drawn, which decides what its picture says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// A section total of the statement is below zero: the note `sankey_unavailable` of the
    /// income statement.
    NegativeTotal,
    /// The model has more nodes in a column than the height holds.
    TooManyCategories,
}

/// The picture of a Sankey that cannot be drawn: a white canvas of the size of `options` that
/// says why (in the report's language, wrapped to the canvas), centred in the brand's secondary
/// colour. For [`Unavailable::NegativeTotal`] it is the text of the income statement's note
/// `sankey_unavailable`; for [`Unavailable::TooManyCategories`], that there are too many
/// categories for the height and that the height can be raised.
///
/// Unusable options are [`gridflow_core::CoreError::InvalidAmount`], which is
/// `422 validation_error`.
pub fn sankey_unavailable_svg(
    why: Unavailable,
    style: &SankeyStyle,
    options: &LayoutOptions,
) -> Result<String, ApiError> {
    let geometry = layout(&SankeyModel::default(), options)?;
    let label = match why {
        Unavailable::NegativeTotal => Label::NoteSankeyUnavailable,
        Unavailable::TooManyCategories => Label::SankeyTooLarge,
    };
    let lines = wrap(text(style.lang, label), geometry.width);
    Ok(message_svg(geometry.width, geometry.height, &lines, style))
}

/// Draws `model` as an SVG document on a canvas of `options` size (spec §8.3, §8.4).
///
/// The `viewBox` is the canvas in px, on a white background. Then come the link bands, each
/// filled with the colour of its source node's kind at 35 % opacity; the node rectangles in
/// their fixed colours (green profit, red cost, tax and loss, neutral revenue); and the labels,
/// in Inter: the node's name (from `names`, cut to 40 characters) in the brand's primary colour
/// and its amount in the brand's secondary colour. Labels are drawn where the layout placed them
/// (left of the node in the last column, right of it elsewhere, never overlapping); a label the
/// layout hid, or too wide for the space up to the next column
/// ([`gridflow_core::sankey::fit_label_widths`]), is left out. All text is XML-escaped. A model
/// with no nodes shows a centred "Sin datos para este periodo" / "No data for this period". For
/// a Sankey that cannot be drawn at all see [`sankey_unavailable_svg`].
///
/// Unusable options or a broken model are [`gridflow_core::CoreError::InvalidAmount`] from the
/// layout, which is `422 validation_error`.
pub fn sankey_svg(
    model: &SankeyModel,
    names: &dyn Fn(&SankeyNodeId) -> String,
    style: &SankeyStyle,
    options: &LayoutOptions,
) -> Result<String, ApiError> {
    let mut geometry = layout(model, options)?;
    if model.nodes.is_empty() {
        let message = text(style.lang, Label::NoData).to_owned();
        return Ok(message_svg(
            geometry.width,
            geometry.height,
            &[message],
            style,
        ));
    }
    let labels: Vec<(String, String)> = model
        .nodes
        .iter()
        .map(|node| {
            (
                cut(&names(&node.id)),
                format::money(node.value, style.currency, style.lang),
            )
        })
        .collect();
    let widths: Vec<i64> = labels
        .iter()
        .map(|(name, amount)| label_width(&[name, amount], LABEL_CHAR_WIDTH))
        .collect();
    fit_label_widths(&mut geometry, &widths, options)?;
    let (width, height) = (size(geometry.width), size(geometry.height));
    let primary = escape(&style.brand.primary);
    let secondary = escape(&style.brand.secondary);
    let mut svg = open_svg(&width, &height);

    let _ = writeln!(svg, "<g fill-opacity=\"{LINK_OPACITY}\">");
    for (link, band) in model.links.iter().zip(&geometry.links) {
        let colour = kind_colour(model.nodes[link.source].kind);
        let _ = writeln!(svg, "<path d=\"{}\" fill=\"{colour}\"/>", band.path);
    }
    svg.push_str("</g>\n<g>\n");
    for (node, b) in model.nodes.iter().zip(&geometry.nodes) {
        let _ = writeln!(
            svg,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{}\"/>",
            px(b.x),
            px(b.y),
            px(b.w),
            px(b.h),
            kind_colour(node.kind)
        );
    }
    let _ = writeln!(
        svg,
        "</g>\n<g font-family=\"{FONT_FAMILY}\" font-size=\"12\">"
    );
    // Only the labels left visible: a hidden one is shown on hover in the app.
    for label in geometry.labels.iter().filter(|label| label.visible) {
        let (name, amount) = &labels[label.node];
        let anchor = match label.anchor {
            LabelAnchor::Start => "start",
            LabelAnchor::End => "end",
        };
        let (x, centre) = (label.x, label.y);
        let (name, amount) = (escape(name), escape(amount));
        let _ = writeln!(
            svg,
            "<text x=\"{}\" y=\"{}\" text-anchor=\"{anchor}\" font-weight=\"600\" \
             fill=\"{primary}\">{name}</text>",
            px(x),
            px(centre.saturating_add(NAME_BASELINE)),
        );
        let _ = writeln!(
            svg,
            "<text x=\"{}\" y=\"{}\" text-anchor=\"{anchor}\" font-size=\"11\" \
             fill=\"{secondary}\">{amount}</text>",
            px(x),
            px(centre.saturating_add(AMOUNT_BASELINE)),
        );
    }
    svg.push_str("</g>\n</svg>\n");
    Ok(svg)
}

/// Centi-pixels as px with exactly two decimals, from the integer: `-5` is `"-0.05"`.
fn px(centi: i64) -> String {
    let sign = if centi < 0 { "-" } else { "" };
    let magnitude = centi.unsigned_abs();
    format!("{sign}{}.{:02}", magnitude / 100, magnitude % 100)
}

#[cfg(test)]
mod tests {
    use axum::response::IntoResponse;
    use chrono::NaiveDate;
    use gridflow_core::sankey::{SankeyGeometry, from_statement, layout};
    use gridflow_core::{AccountRef, AccountTotal, DateRange, IncomeStatement, SystemAccount};
    use uuid::Uuid;

    use super::*;
    use crate::reports::{CategoryNames, node_label};

    const CAT_A: u128 = 0xa;
    const CAT_B: u128 = 0xb;
    const CAT_COST: u128 = 0xc;
    const CAT_RENT: u128 = 0xd;

    const GOLDEN: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/golden/sankey_reference.svg"
    );

    fn total(
        account: SystemAccount,
        category: Option<u128>,
        debit: i64,
        credit: i64,
    ) -> AccountTotal {
        AccountTotal {
            account: AccountRef::System(account),
            category_id: category.map(Uuid::from_u128),
            debit,
            credit,
        }
    }

    fn statement(totals: &[AccountTotal], unposted_depreciation: i64) -> IncomeStatement {
        let from = NaiveDate::from_ymd_opt(2027, 1, 1).unwrap();
        let to = NaiveDate::from_ymd_opt(2027, 3, 31).unwrap();
        IncomeStatement::build(
            DateRange::new(from, to).unwrap(),
            totals,
            unposted_depreciation,
        )
        .unwrap()
    }

    /// The Task 12 reference model: the Sankey of the Task 11 reference statement, 16 nodes in
    /// columns 0 to 5 and 14 links.
    fn reference_model() -> SankeyModel {
        let s = statement(
            &[
                total(SystemAccount::Revenue, Some(CAT_A), 0, 700_000),
                total(SystemAccount::Revenue, Some(CAT_B), 0, 300_000),
                total(SystemAccount::CostOfSales, Some(CAT_COST), 400_000, 0),
                total(SystemAccount::Shrinkage, None, 20_000, 0),
                total(SystemAccount::OperatingExpenses, Some(CAT_RENT), 150_000, 0),
                total(SystemAccount::Depreciation, None, 50_000, 0),
                total(SystemAccount::FxGain, None, 0, 5_000),
                total(SystemAccount::FxLoss, None, 2_000, 0),
                total(SystemAccount::OtherExpenses, None, 3_000, 0),
                total(SystemAccount::IncomeTax, None, 30_000, 0),
            ],
            10_000,
        );
        let model = from_statement(&s).unwrap();
        assert_eq!((model.nodes.len(), model.links.len()), (16, 14));
        model
    }

    fn net_loss_model() -> SankeyModel {
        let s = statement(
            &[
                total(SystemAccount::Revenue, Some(CAT_A), 0, 100_000),
                total(SystemAccount::CostOfSales, None, 50_000, 0),
                total(SystemAccount::OperatingExpenses, Some(CAT_RENT), 150_000, 0),
                total(SystemAccount::OtherIncome, None, 0, 30_000),
                total(SystemAccount::OtherExpenses, None, 10_000, 0),
            ],
            0,
        );
        from_statement(&s).unwrap()
    }

    fn names(pairs: &[(u128, &str)]) -> CategoryNames {
        pairs
            .iter()
            .map(|(id, name)| (Uuid::from_u128(*id), (*name).to_owned()))
            .collect()
    }

    fn reference_names() -> CategoryNames {
        names(&[
            (CAT_A, "Ferretería"),
            (CAT_B, "Plomería & Gas"),
            (CAT_COST, "Mercancía"),
            (CAT_RENT, "Renta del local"),
        ])
    }

    fn style(lang: Lang) -> SankeyStyle {
        SankeyStyle {
            brand: BrandColours::default(),
            lang,
            currency: Currency::parse("MXN").unwrap(),
        }
    }

    fn render(model: &SankeyModel, categories: &CategoryNames, lang: Lang) -> String {
        let names = |id: &SankeyNodeId| node_label(model, *id, categories, lang);
        sankey_svg(model, &names, &style(lang), &LayoutOptions::default()).unwrap()
    }

    fn geometry(model: &SankeyModel) -> SankeyGeometry {
        layout(model, &LayoutOptions::default()).unwrap()
    }

    /// The `<rect>` element drawn for the node `id`.
    fn node_rect<'a>(svg: &'a str, model: &SankeyModel, id: SankeyNodeId) -> &'a str {
        let index = model.nodes.iter().position(|n| n.id == id).unwrap();
        let node = &geometry(model).nodes[index];
        let start = format!(
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"",
            px(node.x),
            px(node.y),
            px(node.w),
            px(node.h)
        );
        let matches: Vec<&str> = svg.lines().filter(|l| l.starts_with(&start)).collect();
        assert_eq!(matches.len(), 1, "{start}");
        matches[0]
    }

    /// The `<text>` elements whose content is `content`.
    fn texts_of<'a>(svg: &'a str, content: &str) -> Vec<&'a str> {
        let end = format!(">{content}</text>");
        svg.lines().filter(|l| l.ends_with(&end)).collect()
    }

    #[test]
    fn svg_matches_golden() {
        let model = reference_model();
        let svg = render(&model, &reference_names(), Lang::Es);
        if std::env::var_os("GRIDFLOW_BLESS").is_some_and(|v| v == "1") {
            std::fs::write(GOLDEN, &svg).unwrap();
        }
        let golden = std::fs::read_to_string(GOLDEN).unwrap();
        assert_eq!(
            svg, golden,
            "run with GRIDFLOW_BLESS=1 to rewrite the golden"
        );

        assert!(svg.starts_with("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(svg.contains(" viewBox=\"0 0 1200 600\""));
        assert!(svg.contains(" width=\"1200\" height=\"600\""));
        assert!(svg.ends_with("</svg>\n"));
        assert_eq!(svg.matches("<path ").count(), model.links.len());
        assert_eq!(svg.matches("<rect ").count(), model.nodes.len() + 1);
        assert!(svg.contains("font-family=\"Inter\""));
        let g = geometry(&model);
        for band in &g.links {
            assert!(
                svg.contains(&format!("d=\"{}\"", band.path)),
                "{}",
                band.path
            );
        }
        let profit = node_rect(&svg, &model, SankeyNodeId::NetProfit);
        assert!(profit.contains("fill=\"#2E7D32\""), "{profit}");
        let revenue = node_rect(&svg, &model, SankeyNodeId::Revenue);
        assert!(revenue.contains("fill=\"#546E7A\""), "{revenue}");
        let tax = node_rect(&svg, &model, SankeyNodeId::IncomeTax);
        assert!(tax.contains("fill=\"#C62828\""), "{tax}");
        let cost = node_rect(&svg, &model, SankeyNodeId::CostOfSales);
        assert!(cost.contains("fill=\"#C62828\""), "{cost}");
        assert_eq!(texts_of(&svg, "Plomería &amp; Gas").len(), 1);
        assert!(!svg.contains("Plomería & Gas"));
        assert_eq!(texts_of(&svg, "Utilidad neta").len(), 1);
        assert_eq!(texts_of(&svg, "$3,400.00").len(), 1);
        assert_eq!(texts_of(&svg, "$10,000.00").len(), 1);
    }

    #[test]
    fn links_take_the_colour_of_their_source() {
        let model = reference_model();
        let svg = render(&model, &reference_names(), Lang::Es);
        let g = geometry(&model);
        for (link, band) in model.links.iter().zip(&g.links) {
            let colour = match model.nodes[link.source].id {
                SankeyNodeId::RevenueCategory(_) | SankeyNodeId::Revenue => "#546E7A",
                SankeyNodeId::OtherIncome => "#546E7A",
                SankeyNodeId::CostOfSales | SankeyNodeId::OperatingExpenses => "#C62828",
                _ => "#2E7D32",
            };
            let line = svg
                .lines()
                .find(|l| l.contains(&format!("d=\"{}\"", band.path)))
                .unwrap();
            assert!(line.contains(&format!("fill=\"{colour}\"")), "{line}");
        }
        assert!(svg.contains("<g fill-opacity=\"0.35\">"));
        let links_at = svg.find("<path ").unwrap();
        let nodes_at = svg.find("<rect x=\"16.00\"").unwrap();
        let labels_at = svg.find("<text ").unwrap();
        assert!(links_at < nodes_at && nodes_at < labels_at);
    }

    #[test]
    fn names_are_xml_escaped() {
        let model = reference_model();
        let hostile = names(&[(CAT_A, "<b>\"A&B\"</b>"), (CAT_B, "O'Brien")]);
        let svg = render(&model, &hostile, Lang::En);
        assert_eq!(
            texts_of(&svg, "&lt;b&gt;&quot;A&amp;B&quot;&lt;/b&gt;").len(),
            1
        );
        assert_eq!(texts_of(&svg, "O&apos;Brien").len(), 1);
        assert!(!svg.contains("<b>"));
        assert!(!svg.contains("\"A&B\""));
    }

    #[test]
    fn control_characters_are_dropped() {
        let model = reference_model();
        let odd = names(&[(CAT_A, "Tab\u{0}Null\u{1b}Esc")]);
        let svg = render(&model, &odd, Lang::En);
        assert_eq!(texts_of(&svg, "TabNullEsc").len(), 1);
        assert!(!svg.contains('\u{0}') && !svg.contains('\u{1b}'));
    }

    #[test]
    fn long_names_are_cut() {
        let model = reference_model();
        let long = "ñ".repeat(41);
        let exact = "é".repeat(40);
        let categories = names(&[(CAT_A, &long), (CAT_B, &exact)]);
        let names = |id: &SankeyNodeId| node_label(&model, *id, &categories, Lang::Es);
        // Wide enough for 40 characters between two columns.
        let options = LayoutOptions {
            width: 240_000,
            ..LayoutOptions::default()
        };
        let svg = sankey_svg(&model, &names, &style(Lang::Es), &options).unwrap();
        let cut = format!("{}…", "ñ".repeat(39));
        assert_eq!(cut.chars().count(), 40);
        assert_eq!(texts_of(&svg, &cut).len(), 1);
        assert!(!svg.contains(&"ñ".repeat(40)));
        assert_eq!(texts_of(&svg, &exact).len(), 1);
    }

    #[test]
    fn labels_sit_beside_their_node() {
        let model = reference_model();
        let svg = render(&model, &reference_names(), Lang::Es);
        let g = geometry(&model);
        let last = model.nodes.iter().map(|n| n.column).max().unwrap();
        assert!(g.labels.iter().all(|l| l.visible));
        for (node, (index, b)) in model.nodes.iter().zip(g.nodes.iter().enumerate()) {
            let name = node_label(&model, node.id, &reference_names(), Lang::Es);
            let name = name.replace('&', "&amp;");
            let label = texts_of(&svg, &name);
            assert_eq!(label.len(), 1, "{index} {name}");
            let x = if node.column == last {
                b.x - 600
            } else {
                b.x + b.w + 600
            };
            let expected = format!(
                "<text x=\"{}\" y=\"{}\" ",
                px(x),
                px(g.labels[index].y - 100)
            );
            assert!(label[0].starts_with(&expected), "{}", label[0]);
            let anchor = if node.column == last { "end" } else { "start" };
            assert!(
                label[0].contains(&format!("text-anchor=\"{anchor}\"")),
                "{}",
                label[0]
            );
        }
    }

    /// A crowded month after "Otros" grouping: columns 3 and 4 hold eleven nodes each, some
    /// too small for their label to fit, and the names of its categories.
    fn crowded() -> (SankeyModel, CategoryNames) {
        let mut totals = Vec::new();
        let mut pairs = Vec::new();
        let revenue = [150_000, 150_000, 150_000, 150_000, 150_000, 150_000];
        let revenue = revenue.iter().chain(&[25_000; 4]);
        let cost = [
            300_000, 40_000, 35_000, 32_000, 31_000, 30_000, 30_000, 1_000, 1_000,
        ];
        let opex = [
            150_000, 30_000, 30_000, 30_000, 30_000, 30_000, 30_000, 30_000, 500, 500,
        ];
        let sections = [
            (
                SystemAccount::Revenue,
                0x500,
                "Ingreso",
                revenue.collect::<Vec<_>>(),
            ),
            (
                SystemAccount::CostOfSales,
                0x600,
                "Costo",
                cost.iter().collect(),
            ),
            (
                SystemAccount::OperatingExpenses,
                0x700,
                "Gasto",
                opex.iter().collect(),
            ),
        ];
        for (account, base, prefix, amounts) in sections {
            for (index, &&amount) in amounts.iter().enumerate() {
                let category = base + index as u128;
                pairs.push((category, format!("{prefix} {index}")));
                let (debit, credit) = if account == SystemAccount::Revenue {
                    (0, amount)
                } else {
                    (amount, 0)
                };
                totals.push(total(account, Some(category), debit, credit));
            }
        }
        totals.extend([
            total(SystemAccount::Shrinkage, None, 5_000, 0),
            total(SystemAccount::Depreciation, None, 4_000, 0),
            total(SystemAccount::OtherExpenses, None, 3_000, 0),
            total(SystemAccount::FxLoss, None, 2_000, 0),
            total(SystemAccount::IncomeTax, None, 30_000, 0),
        ]);
        let model = from_statement(&statement(&totals, 0)).unwrap();
        let pairs: Vec<(u128, &str)> = pairs.iter().map(|(id, n)| (*id, n.as_str())).collect();
        (model, names(&pairs))
    }

    #[test]
    fn hidden_labels_are_not_drawn() {
        let (model, categories) = crowded();
        let svg = render(&model, &categories, Lang::Es);
        let g = geometry(&model);
        let hidden = g.labels.iter().filter(|l| !l.visible).count();
        assert!(hidden > 0);
        assert_eq!(
            svg.matches("<text ").count(),
            2 * (model.nodes.len() - hidden)
        );
        for label in &g.labels {
            let name = node_label(&model, model.nodes[label.node].id, &categories, Lang::Es);
            let drawn = texts_of(&svg, &name);
            if label.visible {
                assert_eq!(drawn.len(), 1, "{name}");
                let anchor = match label.anchor {
                    LabelAnchor::Start => "start",
                    LabelAnchor::End => "end",
                };
                let expected = format!(
                    "<text x=\"{}\" y=\"{}\" text-anchor=\"{anchor}\"",
                    px(label.x),
                    px(label.y - 100)
                );
                assert!(drawn[0].starts_with(&expected), "{}", drawn[0]);
            } else {
                assert!(drawn.is_empty(), "{name}");
            }
        }
    }

    #[test]
    fn hidden_wide_labels_are_not_drawn() {
        let model = reference_model();
        let wide = "n".repeat(40);
        let categories = names(&[(CAT_A, &wide), (CAT_B, "Plomería")]);
        let svg = render(&model, &categories, Lang::Es);
        assert!(texts_of(&svg, &wide).is_empty());
        assert!(texts_of(&svg, "$7,000.00").is_empty());
        assert_eq!(texts_of(&svg, "Plomería").len(), 1);
        assert_eq!(svg.matches("<text ").count(), 2 * (model.nodes.len() - 1));
    }

    #[test]
    fn empty_model_says_no_data() {
        for (lang, message) in [
            (Lang::Es, "Sin datos para este periodo"),
            (Lang::En, "No data for this period"),
        ] {
            let svg = render(&SankeyModel::default(), &CategoryNames::new(), lang);
            let found = texts_of(&svg, message);
            assert_eq!(found.len(), 1, "{svg}");
            assert!(
                found[0].starts_with("<text x=\"600.00\" y=\"300.00\" text-anchor=\"middle\""),
                "{}",
                found[0]
            );
            assert!(found[0].contains("font-family=\"Inter\""));
            assert!(svg.contains(" viewBox=\"0 0 1200 600\""));
            assert!(!svg.contains("<path "));
            assert_eq!(svg.matches("<rect ").count(), 1);
        }
    }

    const UNAVAILABLE_ES: &str = "El diagrama de flujo no está disponible para este periodo \
                                  porque algún total es negativo.";
    const UNAVAILABLE_EN: &str =
        "The flow diagram is not available for this period because a total is negative.";

    #[test]
    fn unavailable_says_why_in_both_languages() {
        for (lang, message) in [(Lang::Es, UNAVAILABLE_ES), (Lang::En, UNAVAILABLE_EN)] {
            let svg = sankey_unavailable_svg(
                Unavailable::NegativeTotal,
                &style(lang),
                &LayoutOptions::default(),
            )
            .unwrap();
            let found = texts_of(&svg, message);
            assert_eq!(found.len(), 1, "{svg}");
            assert!(
                found[0].starts_with("<text x=\"600.00\" y=\"300.00\" text-anchor=\"middle\""),
                "{}",
                found[0]
            );
            assert!(found[0].contains("fill=\"#4B5563\""));
            assert!(svg.contains(" viewBox=\"0 0 1200 600\""));
            assert_eq!(svg.matches("<rect ").count(), 1);
            assert!(!svg.contains("<path "));
            assert!(!svg.contains("Sin datos") && !svg.contains("No data"));
        }
    }

    #[test]
    fn too_many_categories_say_so_in_both_languages() {
        for (lang, message) in [
            (
                Lang::Es,
                "El diagrama de flujo tiene demasiadas categorías para esta altura; \
                 aumenta la altura.",
            ),
            (
                Lang::En,
                "The flow diagram has too many categories for this height; increase the height.",
            ),
        ] {
            let svg = sankey_unavailable_svg(
                Unavailable::TooManyCategories,
                &style(lang),
                &LayoutOptions::default(),
            )
            .unwrap();
            assert_eq!(texts_of(&svg, message).len(), 1, "{svg}");
            assert!(!svg.contains("negativ"));
        }
    }

    #[test]
    fn unavailable_wraps_to_a_narrow_canvas() {
        let options = LayoutOptions {
            width: 40_000,
            height: 30_000,
            ..LayoutOptions::default()
        };
        let svg =
            sankey_unavailable_svg(Unavailable::NegativeTotal, &style(Lang::Es), &options).unwrap();
        assert!(svg.contains(" viewBox=\"0 0 400 300\""));
        let lines: Vec<&str> = svg.lines().filter(|l| l.starts_with("<text ")).collect();
        let content: Vec<&str> = lines
            .iter()
            .map(|l| &l[l.find('>').unwrap() + 1..l.len() - "</text>".len()])
            .collect();
        assert_eq!(content.len(), 3, "{content:?}");
        assert!(content.iter().all(|line| line.chars().count() <= 40));
        assert_eq!(content.join(" "), UNAVAILABLE_ES);
        let ys: Vec<&str> = lines
            .iter()
            .map(|l| l.split("y=\"").nth(1).unwrap().split('"').next().unwrap())
            .collect();
        assert_eq!(ys, ["128.00", "150.00", "172.00"]);
    }

    #[test]
    fn unavailable_with_bad_options_is_unprocessable() {
        for options in [
            LayoutOptions {
                width: 0,
                ..LayoutOptions::default()
            },
            LayoutOptions {
                height: -1,
                ..LayoutOptions::default()
            },
        ] {
            let error =
                sankey_unavailable_svg(Unavailable::NegativeTotal, &style(Lang::Es), &options)
                    .unwrap_err();
            assert!(matches!(error, ApiError::Validation(_)), "{error:?}");
        }
    }

    #[test]
    fn wrap_breaks_at_spaces_and_keeps_long_words() {
        assert_eq!(wrap("a bb ccc", 100_000), ["a bb ccc"]);
        assert_eq!(wrap("aaaa bbbb cccc", 12_700), ["aaaa bbbb", "cccc"]);
        assert_eq!(
            wrap("x abcdefghijklmnopqrstuvwxyz y", 0),
            ["x", "abcdefghijklmnopqrstuvwxyz", "y"]
        );
        assert!(wrap("", 1_000).is_empty());
    }

    #[test]
    fn loss_node_is_red() {
        let model = net_loss_model();
        let svg = render(&model, &reference_names(), Lang::Es);
        let loss = node_rect(&svg, &model, SankeyNodeId::NetLoss);
        assert!(loss.contains("fill=\"#C62828\""), "{loss}");
        assert_eq!(texts_of(&svg, "Pérdida neta").len(), 1);
        assert_eq!(texts_of(&svg, "$800.00").len(), 1);
        assert_eq!(svg.matches("<path ").count(), model.links.len());
    }

    #[test]
    fn view_box_follows_the_options() {
        let model = reference_model();
        let categories = reference_names();
        let names = |id: &SankeyNodeId| node_label(&model, *id, &categories, Lang::En);
        let options = LayoutOptions {
            width: 80_050,
            height: 40_000,
            ..LayoutOptions::default()
        };
        let svg = sankey_svg(&model, &names, &style(Lang::En), &options).unwrap();
        assert!(svg.contains(" width=\"800.50\" height=\"400\" viewBox=\"0 0 800.50 400\""));
    }

    #[test]
    fn bad_options_are_unprocessable() {
        let categories = CategoryNames::new();
        for model in [reference_model(), SankeyModel::default()] {
            let names = |id: &SankeyNodeId| node_label(&model, *id, &categories, Lang::Es);
            for options in [
                LayoutOptions {
                    width: 0,
                    ..LayoutOptions::default()
                },
                LayoutOptions {
                    height: -1,
                    ..LayoutOptions::default()
                },
            ] {
                let error = sankey_svg(&model, &names, &style(Lang::Es), &options).unwrap_err();
                assert!(matches!(error, ApiError::Validation(_)), "{error:?}");
                assert_eq!(error.into_response().status().as_u16(), 422);
            }
        }
    }

    #[test]
    fn same_input_same_svg() {
        let model = reference_model();
        assert_eq!(
            render(&model, &reference_names(), Lang::Es),
            render(&model, &reference_names(), Lang::Es)
        );
    }

    /// The glyph groups of every text in `group`, outlined by usvg with the bundled fonts.
    fn outlined_texts(group: &usvg::Group, found: &mut Vec<usize>) {
        for node in group.children() {
            match node {
                usvg::Node::Group(inner) => outlined_texts(inner, found),
                usvg::Node::Text(text) => found.push(text.flattened().children().len()),
                _ => {}
            }
        }
    }

    #[test]
    fn svg_is_well_formed_and_drawn_with_inter() {
        let mut db = usvg::fontdb::Database::new();
        for font in crate::reports::fonts::FONTS {
            db.load_font_data(font.to_vec());
        }
        assert_eq!(db.len(), 4);
        assert!(
            db.faces()
                .all(|face| face.families.iter().any(|(name, _)| name == FONT_FAMILY))
        );
        let options = usvg::Options {
            fontdb: std::sync::Arc::new(db),
            ..usvg::Options::default()
        };
        let hostile = names(&[(CAT_A, "<b>\"A&B\"</b>]]>"), (CAT_B, "Ñandú 🚀")]);
        let svgs = [
            (render(&reference_model(), &reference_names(), Lang::Es), 32),
            (render(&reference_model(), &hostile, Lang::En), 32),
            (render(&net_loss_model(), &reference_names(), Lang::Es), 20),
            (render(&SankeyModel::default(), &hostile, Lang::Es), 1),
            (
                sankey_unavailable_svg(
                    Unavailable::TooManyCategories,
                    &style(Lang::En),
                    &LayoutOptions::default(),
                )
                .unwrap(),
                1,
            ),
        ];
        for (svg, texts) in svgs {
            let tree = usvg::Tree::from_str(&svg, &options).unwrap();
            assert_eq!((tree.size().width(), tree.size().height()), (1200.0, 600.0));
            let mut found = Vec::new();
            outlined_texts(tree.root(), &mut found);
            assert_eq!(found.len(), texts);
            assert!(found.iter().all(|glyphs| *glyphs > 0), "{found:?}");
        }
    }

    #[test]
    fn px_has_two_decimals() {
        assert_eq!(px(0), "0.00");
        assert_eq!(px(5), "0.05");
        assert_eq!(px(-5), "-0.05");
        assert_eq!(px(123_456), "1234.56");
        assert_eq!(px(i64::MIN), "-92233720368547758.08");
    }
}
