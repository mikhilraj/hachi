# Product decisions ledger for the worked library example.

## Ledger

| P-id | Original ids | Title | Owner | Status | Answer | Gates |
|---|---|---|---|---|---|---|
| P-1 | the sample app | Error codes and the payment rail | product | decided | The sample keeps its own library domain codes (`LOAN_RECORD_NOT_FOUND`, `MEMBER_NOT_FOUND`, `RENEWAL_REQUEST_NOT_FOUND`, `RENEWAL_TIME_BOX_ENDED`, `RENEWAL_REQUEST_ALREADY_DECIDED`, `INVALID_LOAN_TRANSITION`, `LOAN_LIMIT_REACHED`, `ITEM_NOT_AVAILABLE`, `FINE_ALREADY_PAID`, `PICKUP_ROUTE_DENIED`, `RECEIPT_NOT_FOUND`, `READING_NOTE_NOT_FOUND`, `LOAN_PLAN_NOT_FOUND`, `LOAN_PLAN_STEP_NOT_FOUND`, `LOAN_PLAN_STEP_SUPERSEDED`, `LOAN_PLAN_STEP_DEADLINE_ENDED`, `LOAN_PLAN_REPLAN_LIMIT_REACHED`, `DESK_ITEM_NOT_FOUND`, `FINE_NOTICE_NOT_FOUND`, `ITEM_ALREADY_DISMISSED`, `TILL_CLOSED`) and no stack generic code; it has no payment rail, so it records the documented neutral hand-off trio (`payment_rail = "none"`, `payment_handoff_field = "handoff_uri"`, `payment_handoff_scheme = "none://"`) instead of inventing a rail. | `product/contracts/error-codes.toml`; `product/contracts/market.toml`; `product/contracts/contract-inventory.toml` |
