# Product decisions ledger

The product half of the decisions this config needs. The stack half is
`.code-generation-config/stack/_blueprints/DECISIONS.md`. Every row that predates the split keeps
its `L-id` in whichever ledger now holds it; a mixed row keeps its `L-id` in the stack ledger and
its value is a new `P-n` row here whose Original-ids cell says `fills L-n`. New product rows are
`P-n`; new stack rows are `S-n`. Every `L-id` is in exactly one ledger, and `S-`/`P-` ids are
unique (check 13).

This ledger is the first bootstrap step: its rows come before the files they gate. Add one row
per product decision as you decide it, and keep the Gates column current.

## Ledger

Columns: **P-id** is the product ledger id. **Original ids** says `fills L-n` when the row holds a
mixed row's value. **Owner** is `product` for a value split out of a stack row. **Gates** lists the
product files the answer changes.

| P-id | Original ids | Title | Owner | Status | Answer | Gates |
|---|---|---|---|---|---|---|
