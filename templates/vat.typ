// VAT on a cash basis (spec §8.2 report 5): VAT collected, paid and the balance, month by month,
// then what is still pending at the end of the period. Every value comes from `data.json`.

#let vat-body(data) = {
  section-title(data, data.headings.kpis)
  kpi-block(data, data.kpis)
  data-table(data, data.months)
  data-table(data, data.pending)
}
