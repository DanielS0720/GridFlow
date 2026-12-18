// The expense breakdown (spec §8.2 report 2): the total expenses with their comparatives, then
// each level and its lines with their share of the total, and the notes. Every value comes from
// `data.json`.

#let expenses-body(data) = {
  section-title(data, data.headings.kpis)
  kpi-block(data, data.kpis)
  data-table(data, data.levels)
  notes-block(data, data.notes)
}
