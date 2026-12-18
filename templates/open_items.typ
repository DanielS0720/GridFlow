// Receivables or payables (spec §8.2 report 6), one layout for both: the total, the ageing by
// bucket and by contact, then every open item. Every value comes from `data.json`.

#let open-items-body(data) = {
  section-title(data, data.headings.kpis)
  kpi-block(data, data.kpis)
  data-table(data, data.buckets)
  data-table(data, data.contacts)
  data-table(data, data.items)
}
