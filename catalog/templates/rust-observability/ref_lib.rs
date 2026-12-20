//! Purpose: Exposes the single-owner infrastructure observability facade wrapping the pinned
//! external hachi-observability package behind this workspace's own domain TelemetryPort so
//! no other crate imports hachi-observability, tracing, or tracing-subscriber directly across
//! workspace module boundaries.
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
Purpose: Declares the adapters submodule containing the thin single-owner observability facade
that bridges live structured tracing, fail-closed global subscriber bootstrap, bounded scoped
test capture, ring-buffer recording, and zero-cost no-op adapters onto this workspace's local
domain TelemetryPort without leaking foreign domain types or external tracing dependencies
upward. Centralizing every external hachi-observability import strictly inside this owning
adapters module enforces Hachi's single-owner dependency firewall across backend, SDK, and
runtime targets while keeping domain and application layers completely tracing-free.

Actors:
- Composition Root: configures SubscriberOptions, runs init_global_tracing once at startup, and wires TracingTelemetry or NoopTelemetry.
- Test Harness: instantiates RecordingTelemetry or calls with_captured_tracing to assert structured redacted telemetry deterministically.
- Application Services: emit bounded events and enter scoped spans strictly through the workspace's TelemetryPort trait.

Message Types:
Synchronous Rust trait call boundary passing validated domain TelemetryEvent and SpanContext values into bounded tracing or ring-buffer sinks; no asynchronous actor message envelopes are defined or dispatched by this observability infrastructure crate.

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

pub use adapters::{
    NoopTelemetry, RecordingTelemetry, SubscriberOptions, TelemetryFormat, TracingTelemetry,
    init_global_tracing, with_captured_tracing,
};
