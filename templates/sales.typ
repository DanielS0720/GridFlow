// Sales (spec §8.2 report 3): revenue, cost and gross profit, then the sales by revenue
// category and by product. Every value comes from `data.json`.

#let sales-body(data) = {
  section-title(data, data.headings.kpis)
  kpi-block(data, data.kpis)
  data-table(data, data.by_category)
  data-table(data, data.by_product)
}
