// The income statement (spec §8.2 report 1): KPIs with comparatives, the Sankey, the statement
// and its notes. The layout helpers come from `base.typ`; every value from `data.json`.

#let income-statement-body(data) = {
  section-title(data, data.headings.kpis)
  kpi-block(data, data.kpis)

  section-title(data, data.headings.flow)
  if data.sankey != none {
    align(center, image(data.sankey, width: 100%))
  }
  if data.sankey_note != none {
    block(
      width: 100%,
      inset: 10pt,
      fill: band,
      radius: 2pt,
      text(size: 8.5pt, fill: rgb(data.brand.secondary), data.sankey_note),
    )
  }

  section-title(data, data.headings.statement)
  money-table(data, data.table.header, data.table.rows, data.table.widths.map(w => w * 1mm))

  notes-block(data, data.notes)
}
