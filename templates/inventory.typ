// The inventory (spec §8.2 report 4): the stock and its value at the date, then the shrinkage of
// the period, and the adjustments whose kind was never recorded when there are any. Every value
// comes from `data.json`.

#let inventory-body(data) = {
  section-title(data, data.headings.kpis)
  kpi-block(data, data.kpis)
  data-table(data, data.stock)
  data-table(data, data.shrinkage)
  if data.unclassified != none {
    data-table(data, data.unclassified)
  }
}
