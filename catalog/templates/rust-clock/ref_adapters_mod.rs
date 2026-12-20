//! Purpose: Groups the single-owner infrastructure clock facade submodule inside the
//! declared adapters directory so composition roots wire live and deterministic clocks
//! cleanly while preserving strict Hexagonal DDD boundaries.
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
Purpose: Declares the facade submodule bridging pinned external hachi-clock primitives
into this workspace's local domain ClockPort trait without exposing external provider
types or dependency details across the shared infrastructure boundary.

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
pub mod facade;

pub use facade::{FixedClock, SystemClock};
