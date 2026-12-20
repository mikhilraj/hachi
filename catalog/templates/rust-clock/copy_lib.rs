//! Purpose: Exposes the copied infrastructure clock adapters module tree containing
//! std::time wall clocks and deterministic atomic test clocks owned directly inside this
//! consumer workspace under strict Hexagonal DDD boundaries.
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
Purpose: Declares the adapters submodule grouping the verified copied wall-clock provider
primitives and concrete SystemClock and FixedClock adapters implementing this workspace's
domain clock port strictly inside the shared infrastructure boundary with zero external dependencies.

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
