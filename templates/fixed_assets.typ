// Fixed assets (spec §8.2 report 8): cost, accumulated depreciation and book value at the date,
// asset by asset. Every value comes from `data.json`.

#let fixed-assets-body(data) = {
  section-title(data, data.headings.kpis)
  kpi-block(data, data.kpis)
  data-table(data, data.assets)
}
