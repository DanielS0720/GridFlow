// The report package: a cover with the logo, the business and the period, then every report of
// spec §8.2 in its order, each from a new page with its own header. The reports' layouts come
// before this file; every value from `data.json`, whose `sections` hold each report's data as
// its own PDF reads it.

#let package-cover(data) = {
  let primary = rgb(data.brand.primary)
  let secondary = rgb(data.brand.secondary)
  v(40mm)
  if data.logo != none {
    box(width: 50mm, height: 30mm, image(data.logo, width: 50mm, height: 30mm, fit: "contain"))
    v(10mm)
  }
  text(size: 22pt, weight: "bold", fill: primary, data.business.name)
  if data.business.legal_name != none {
    linebreak()
    text(size: 11pt, fill: secondary, data.business.legal_name)
  }
  if data.business.tax_id != none {
    linebreak()
    text(size: 11pt, fill: secondary, data.labels.tax_id + ": " + data.business.tax_id)
  }
  v(12mm)
  line(length: 100%, stroke: 1.5pt + rgb(data.brand.accent))
  v(6mm)
  text(size: 26pt, weight: "bold", fill: primary, data.title)
  linebreak()
  text(size: 14pt, weight: "medium", fill: secondary, data.period)
  linebreak()
  text(size: 10pt, fill: muted, data.range)
}

#let package-body(data) = {
  package-cover(data)
  let pictures = (logo: data.logo, sankey: data.sankey)
  let sections = data.sections
  let parts = (
    (sections.income_statement, income-statement-body),
    (sections.expenses, expenses-body),
    (sections.sales, sales-body),
    (sections.inventory, inventory-body),
    (sections.vat, vat-body),
    (sections.receivables, open-items-body),
    (sections.payables, open-items-body),
    (sections.money_accounts, money-accounts-body),
    (sections.fixed_assets, fixed-assets-body),
  )
  for (section, body) in parts {
    pagebreak()
    let section = section + pictures
    report-header(section)
    body(section)
  }
}
