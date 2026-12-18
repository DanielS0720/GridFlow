// GridFlow report layout, shared by every report (spec §8.3, §8.4).
//
// Every value comes from `data.json` (read by the report's own template). Nothing in this file
// is built from user text: names are printed as strings, never evaluated as markup.

#let profit-colour = rgb("#2E7D32")
#let loss-colour = rgb("#C62828")
#let neutral-colour = rgb("#546E7A")
#let ink = rgb("#1A1A1A")
#let muted = rgb("#6B7280")
#let hairline = rgb("#E5E7EB")
#let band = rgb("#F5F6F8")

// The colour of a change: green when better, red when worse.
#let tone-colour(tone) = if tone == "good" {
  profit-colour
} else if tone == "bad" {
  loss-colour
} else {
  muted
}

// A section heading: small capitals-like label in the brand colour over a thin rule.
#let section-title(data, title) = {
  v(10pt)
  block(below: 6pt, {
    text(size: 10.5pt, weight: "semibold", fill: rgb(data.brand.primary), title)
    v(-6pt)
    line(length: 100%, stroke: 0.6pt + rgb(data.brand.accent))
  })
}

// The header of the first page: logo, business identity, report title and period.
#let report-header(data) = {
  let primary = rgb(data.brand.primary)
  let secondary = rgb(data.brand.secondary)
  let identity = {
    text(size: 13pt, weight: "bold", fill: primary, data.business.name)
    if data.business.legal_name != none {
      linebreak()
      text(size: 8.5pt, fill: secondary, data.business.legal_name)
    }
    if data.business.tax_id != none {
      linebreak()
      text(size: 8.5pt, fill: secondary, data.labels.tax_id + ": " + data.business.tax_id)
    }
  }
  let heading = align(right, {
    text(size: 17pt, weight: "bold", fill: primary, data.title)
    linebreak()
    text(size: 10pt, weight: "medium", fill: secondary, data.period)
    linebreak()
    text(size: 8pt, fill: muted, data.range)
  })
  let columns = if data.logo != none { (22mm, 1fr, auto) } else { (1fr, auto) }
  let cells = if data.logo != none {
    (box(width: 20mm, height: 16mm, image(data.logo, width: 20mm, height: 16mm, fit: "contain")), identity, heading)
  } else {
    (identity, heading)
  }
  grid(columns: columns, column-gutter: 4mm, align: (horizon, horizon, horizon), ..cells)
  v(4pt)
  line(length: 100%, stroke: 1.2pt + primary)
}

// The page, the fonts, the footer and the header; `body` is the report itself.
#let report(data, body) = {
  set document(title: data.title + " · " + data.period)
  set text(font: "Inter", size: 9pt, lang: data.lang, fill: ink, fallback: false)
  set par(justify: false, leading: 0.55em)
  set page(
    paper: "a4",
    margin: (top: 16mm, bottom: 20mm, x: 16mm),
    footer: context {
      set text(size: 7.5pt, fill: muted)
      line(length: 100%, stroke: 0.4pt + hairline)
      v(-4pt)
      grid(
        columns: (1fr, auto),
        data.labels.generated_by + " · " + data.labels.page + " " + str(counter(page).get().first()) + " " + data.labels.of + " " + str(counter(page).final().first()),
        data.labels.generated_on + " " + data.generated,
      )
    },
  )
  report-header(data)
  body
}

// One KPI: label, big amount, margin and its changes against the comparison periods.
#let kpi-card(data, kpi) = block(
  width: 100%,
  inset: (x: 8pt, y: 8pt),
  fill: band,
  radius: 2pt,
  stroke: (top: 2pt + rgb(data.brand.accent)),
  {
    text(size: 8pt, weight: "medium", fill: rgb(data.brand.secondary), kpi.label)
    v(1pt)
    block(text(size: 15pt, weight: "bold", fill: if kpi.negative { loss-colour } else { ink }, kpi.amount))
    if kpi.margin != none {
      v(-3pt)
      text(size: 8pt, fill: muted, kpi.margin)
    }
    for change in kpi.changes {
      v(-2pt)
      block(text(size: 7.5pt, {
        let shown = if change.arrow == "" { change.change } else { change.arrow + " " + change.change }
        text(fill: tone-colour(change.tone), weight: "semibold", shown)
        text(fill: muted, " " + change.against)
      }))
    }
  },
)

// The KPI block: one card per KPI, side by side.
#let kpi-block(data, kpis) = grid(
  columns: (1fr,) * kpis.len(),
  column-gutter: 3mm,
  ..kpis.map(kpi => kpi-card(data, kpi)),
)

// A money table: a header row, then rows of kind `section`, `line`, `subtotal`, `total`,
// `estimate` or `informative`. `widths` are the widths of the amount columns.
#let money-table(data, header, rows, widths) = {
  let primary = rgb(data.brand.primary)
  let amounts = header.len() - 1
  let row-cells(row) = {
    let bold = row.kind in ("section", "subtotal", "total")
    let italic = row.kind in ("estimate", "informative")
    let fill = if row.kind == "informative" { muted } else { ink }
    let style(body) = text(
      weight: if bold { "semibold" } else { "regular" },
      style: if italic { "italic" } else { "normal" },
      fill: fill,
      body,
    )
    let label = if row.kind in ("line", "informative") { pad(left: 10pt, style(row.label)) } else { style(row.label) }
    (label, ..row.values.map(value => align(right, style(value))))
  }
  table(
    columns: (1fr, ..widths),
    stroke: none,
    inset: (x: 4pt, y: 3pt),
    fill: (_, y) => {
      if y > 0 and y - 1 < rows.len() {
        let kind = rows.at(y - 1).kind
        if kind == "subtotal" { band } else if kind == "total" { band } else { none }
      }
    },
    table.header(
      ..header.enumerate().map(((index, title)) => {
        let cell = text(size: 7.5pt, weight: "semibold", fill: rgb(data.brand.secondary), title)
        if index == 0 { cell } else { align(right, cell) }
      }),
    ),
    table.hline(stroke: 0.8pt + primary),
    ..rows
      .enumerate()
      .map(((index, row)) => {
        let cells = row-cells(row)
        if row.kind == "total" {
          (table.hline(stroke: 0.8pt + primary), ..cells, table.hline(stroke: 0.8pt + primary))
        } else if row.kind == "subtotal" {
          (table.hline(stroke: 0.4pt + hairline), ..cells)
        } else {
          cells
        }
      })
      .flatten(),
  )
}

// Numbered notes at the end of a report.
#let notes-block(data, notes) = if notes.len() > 0 {
  section-title(data, data.labels.notes)
  set text(size: 8pt, fill: muted)
  for note in notes {
    block(below: 4pt, note)
  }
}
