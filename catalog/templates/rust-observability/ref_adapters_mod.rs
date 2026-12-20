//! Purpose: Groups the single-owner infrastructure observability facade submodule inside the
//! declared adapters directory so composition roots wire live tracing, bounded recording,
//! zero-cost no-op telemetry, and fail-closed subscriber bootstrap cleanly while preserving
//! strict Hexagonal DDD boundaries.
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
Purpose: Declares the facade submodule bridging the pinned external hachi-observability
adapters and subscriber bootstrap helpers directly onto this workspace's local domain
TelemetryPort and domain observability value objects without exposing external tracing or
tracing-subscriber dependency edges across module boundaries. Keeping every external
hachi-observability import strictly inside this single-owner facade enforces Hachi's
single-owner firewall across backend, SDK, and runtime targets, keeps domain and application
crates completely free of tracing dependencies, and preserves bounded redaction, span depth
caps, and fail-closed subscriber initialization across production and test harnesses.

External Service:
Type: Host process tracing dispatcher and configured stderr or scoped capture sink via hachi-observability.
Client Library: Pinned external hachi-observability root facade crate (encapsulating tracing and tracing-subscriber).
Protocol: In-process synchronous Rust trait calls and thread-scoped subscriber dispatch.
Authentication: None - local structured telemetry dispatch requires no credentials.

Implements:
- Workspace TelemetryPort via TracingTelemetry, RecordingTelemetry, and NoopTelemetry.

Integration Approach:
Wraps hachi_observability::{TracingTelemetry, NoopTelemetry, SubscriberOptions, init_global_tracing, with_captured_tracing}
inside thin facade types translating local domain TelemetryEvent, SpanContext, TelemetryLevel,
TelemetryLimits, and ObservabilityError values at the single-owner infrastructure boundary.

Contents:
- facade.rs: defines TracingTelemetry, RecordingTelemetry, NoopTelemetry, SubscriberOptions, TelemetryFormat, init_global_tracing, and with_captured_tracing.

Performance Considerations:
- Disabled severity levels short-circuit via TracingTelemetry::is_enabled before converting events or allocating attribute buffers.
- NoopTelemetry performs zero heap allocations on all emit and with_span paths.

Error Handling:
- Global subscriber bootstrap fails closed via ObservabilityError::SubscriberAlreadyInitialized, InvalidFilterDirective, or SubscriberInitFailed without panicking.

Dependencies:
- hachi-observability (single-owner pinned external workspace dependency).
- Workspace shared-observability-domain crate supplying TelemetryPort and bounded models.

Serialization Strategy:
Compact or Full structured text formatting by default, with optional opt-in JSON formatting enabled strictly on this owning crate edge when the json feature is requested.

Authentication & Security:
Preserves automatic sensitive-key redaction and control-character sanitization enforced by domain TelemetryAttribute and TelemetryEvent models before handing any fields to tracing sinks.

Thread Safety:
All exported adapters are Send + Sync and enforce panic-safe thread-local span depth restoration on unwind.

Related Modules:
- Crate root lib.rs: re-exports all observability adapters, SubscriberOptions, TelemetryFormat, and bootstrap helpers for composition-root wiring.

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

pub use facade::{
    NoopTelemetry, RecordingTelemetry, SubscriberOptions, TelemetryFormat, TracingTelemetry,
    init_global_tracing, with_captured_tracing,
};
