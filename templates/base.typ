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
    if data.range != "" {
      linebreak()
      text(size: 8pt, fill: muted, data.range)
    }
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

// The page, the fonts and the footer; `body` is the document itself.
#let report-pages(data, body) = {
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
  body
}

// One report on its own: the pages, the header, then `body`, the report itself.
#let report(data, body) = report-pages(data, {
  report-header(data)
  body
})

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
    // An amount never breaks, so a long one is set smaller until it fits the card.
    block(layout(size => {
      let amount(points) = text(size: points, weight: "bold", fill: if kpi.negative { loss-colour } else { ink }, kpi.amount)
      let wide = measure(amount(15pt)).width
      if wide <= size.width { amount(15pt) } else { amount(15pt * (size.width / wide) * 0.98) }
    }))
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
#let kpi-block(data, kpis) = if kpis.len() > 0 {
  grid(
    columns: (1fr,) * kpis.len(),
    column-gutter: 3mm,
    ..kpis.map(kpi => kpi-card(data, kpi)),
  )
}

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

// A right-aligned cell of `data-table`. It wraps between words; a word wider than its column, as
// a long free-text unit can be, would run into the next one, so the cell is set smaller until it
// fits. Only cells with a long word are measured.
#let fitted-cell(cell, style) = {
  let words = cell.split(" ")
  if words.all(word => word.clusters().len() <= 9) {
    style(cell)
  } else {
    layout(size => {
      let wide = calc.max(..words.map(word => measure(style(word)).width))
      if wide <= size.width { style(cell) } else { text(size: 1em * (size.width / wide) * 0.98, style(cell)) }
    })
  }
}

// A table of any columns under its title. `spec.columns` gives each column's title, its width in
// millimetres (0 takes what the others leave) and its alignment (`left` or `right`); each of
// `spec.rows` has a kind as in `money-table`, or `item` (a plain row), and one cell per column.
// The header row repeats on every page the table runs over. A `compact` table has smaller
// text and padding, for many amount columns.
#let data-table(data, spec) = {
  section-title(data, spec.title)
  let primary = rgb(data.brand.primary)
  let cols = spec.columns
  let rows = spec.rows
  let style(kind, body) = text(
    weight: if kind in ("section", "subtotal", "total") { "semibold" } else { "regular" },
    style: if kind in ("estimate", "informative") { "italic" } else { "normal" },
    fill: if kind == "informative" { muted } else { ink },
    body,
  )
  set text(size: if spec.compact { 7pt } else { 8pt })
  table(
    columns: cols.map(column => if column.width == 0 { 1fr } else { column.width * 1mm }),
    align: (x, _) => if cols.at(x).align == "right" { right } else { left },
    stroke: none,
    inset: (x: if spec.compact { 2pt } else { 3pt }, y: 2.5pt),
    fill: (_, y) => {
      if y > 0 and y - 1 < rows.len() and rows.at(y - 1).kind in ("subtotal", "total") { band }
    },
    table.header(
      ..cols.map(column => text(size: if spec.compact { 6.5pt } else { 7pt }, weight: "semibold", fill: rgb(data.brand.secondary), column.title)),
    ),
    table.hline(stroke: 0.8pt + primary),
    ..rows
      .map(row => {
        let cells = row.cells.enumerate().map(((index, cell)) => {
          let body = if cols.at(index).align == "right" {
            fitted-cell(cell, body => style(row.kind, body))
          } else {
            style(row.kind, cell)
          }
          if index == 0 and row.kind in ("line", "informative") { pad(left: 8pt, body) } else { body }
        })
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
