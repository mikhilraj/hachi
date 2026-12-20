//! Purpose: Exposes the single-owner infrastructure clock facade wrapping the pinned
//! external hachi-clock-infrastructure package behind the workspace's own domain clock
//! port so no other crate imports the external package directly.
//!
//! Stakeholders:
//! Created_on: 20th-Dec-2026
//! Created_by: Rusty
//! Updated_on: N/A
//! Updated_by: N/A
//! Reviewed_by: Tyler (Senior Domain Architect)
//! Review_date: N/A
//! Domain_expert: Sonny (Product Owner)
//! Related_tickets: N/A

/*
Purpose: Declares the adapters submodule containing the thin single-owner clock facade
that delegates host-time observation and deterministic testing to the pinned external
hachi-clock-infrastructure package without leaking foreign domain types.

Stakeholders:
Created_on: 20th-Dec-2026
Created_by: Rusty
Updated_on: N/A
Updated_by: N/A
Reviewed_by: Tyler (Senior Domain Architect)
Review_date: N/A
Domain_expert: Sonny (Product Owner)
Related_tickets: N/A
*/
pub mod adapters;

pub use adapters::{FixedClock, SystemClock};
