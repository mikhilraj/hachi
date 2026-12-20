//! Purpose: Exposes the single-owner infrastructure clock facade wrapping the pinned
//! external hachi-clock package behind this workspace's own domain clock port so no other
//! crate imports the external package directly across module boundaries.
//!
//! Stakeholders:
//! Created_on: 20th-Dec-2026
//! Created_by: Rusty
//! Updated_on: 20th-Dec-2026
//! Updated_by: Rusty
//! Reviewed_by: Tyler (Senior Domain Architect)
//! Review_date: N/A
//! Domain_expert: Sonny (Product Owner)
//! Related_tickets: N/A

/*
Purpose: Declares the adapters submodule containing the thin single-owner clock facade
that delegates host-time observation and deterministic test-clock advancement to the
pinned external hachi-clock package without leaking foreign domain types or external
dependency edges upward. Centralizing every external hachi-clock import strictly inside
this owning adapters module enforces Hachi's single-owner firewall across backend, SDK,
and runtime targets while preserving zero-overhead inline forwarding and clean
composition-root wiring across production and test configurations.

Actors:
- Composition Root: instantiates SystemClock for production runtime dependency wiring.
- Test Harness: instantiates FixedClock to drive deterministic UTC time in unit and integration tests.
- Application Services: observe UTC timestamps solely through the workspace's Clock or ClockPort trait.

Message Types:
Synchronous Rust trait call boundary returning Timestamp values directly; no asynchronous actor message envelopes are defined or dispatched by this clock infrastructure crate.

Stakeholders:
Created_on: 20th-Dec-2026
Created_by: Rusty
Updated_on: 20th-Dec-2026
Updated_by: Rusty
Reviewed_by: Tyler (Senior Domain Architect)
Review_date: N/A
Domain_expert: Sonny (Product Owner)
Related_tickets: N/A
*/
pub mod adapters;

pub use adapters::{FixedClock, SystemClock};
