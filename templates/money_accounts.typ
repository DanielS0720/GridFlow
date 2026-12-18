// Money accounts (spec §8.2 report 7): each account's balances and flows over the period, then
// the movements of each account that had any, and the notes. Every value comes from
// `data.json`.

#let money-accounts-body(data) = {
  data-table(data, data.balances)
  for account in data.movements {
    data-table(data, account)
  }
  notes-block(data, data.notes)
}
