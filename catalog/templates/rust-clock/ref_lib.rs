//! Purpose: Exposes the single-owner infrastructure clock facade wrapping the pinned
//! external hachi-clock package behind this workspace's own domain clock port so no other
//! crate imports the external package directly across module boundaries.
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
hachi-clock package cleanly without leaking foreign domain types upward.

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
