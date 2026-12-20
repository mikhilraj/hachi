//! Purpose: Implements thin single-owner infrastructure observability facades wrapping the
//! pinned external hachi-observability package and bridging it cleanly onto this workspace's
//! own domain TelemetryPort, bounded telemetry models, and fail-closed subscriber bootstrap
//! helpers without leaking external tracing or tracing-subscriber dependencies upward.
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

use hachi_observability::{
    BorrowedAttribute as UpstreamBorrowedAttribute,
    BorrowedAttributeValue as UpstreamBorrowedAttributeValue, MAX_ALLOWED_FILTER_BYTES,
    NoopTelemetry as UpstreamNoopTelemetry, ObservabilityError as UpstreamError,
    SubscriberOptions as UpstreamSubscriberOptions, TelemetryLevel as UpstreamTelemetryLevel,
    TelemetryLimits as UpstreamTelemetryLimits, TelemetryPort as UpstreamTelemetryPort,
    TracingTelemetry as UpstreamTracingTelemetry,
    init_global_tracing as upstream_init_global_tracing,
    with_captured_tracing as upstream_with_captured_tracing,
};
use std::cell::Cell;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use {{domain_crate}}::{
    AttributeValue, ObservabilityError, SpanContext, TelemetryAttribute, TelemetryEvent,
    TelemetryLevel, TelemetryLimits, TelemetryPort,
};

pub use hachi_observability::TelemetryFormat;

thread_local! {
    static FACADE_RECORDING_SPAN_DEPTH: Cell<usize> = const { Cell::new(0) };
}

/*
Description: FacadeRecordingDepthGuard is a private RAII drop guard owned strictly inside
this single-owner observability infrastructure facade to save and unconditionally restore
the thread-local FACADE_RECORDING_SPAN_DEPTH nesting counter whenever RecordingTelemetry
enters a scoped span via TelemetryPort::with_span. Holding the exact pre-entry depth on the
stack ensures that even if a caller closure unwinds from a panic inside deeply nested
application code or test harnesses, the worker thread's active recording span depth returns
deterministically to its prior value without leaking depth across subsequent invocations or
corrupting later span-cap assertions on pooled test threads.

Purpose: Guarantees panic-safe restoration of the per-thread recording span nesting depth
counter whenever RecordingTelemetry::with_span exits normally or unwinds from a panicking
caller closure across unit and integration tests.

Implements:
Drop (standard library RAII scope-exit handler restoring thread-local depth).

Technical Details:
External Service: None - pure thread-local stack RAII guard inside this facade crate.
Client Library: Rust standard library std::cell::Cell thread-local storage only.
Serialization: Stores a single native usize counter value directly on the call stack.
Authentication: None - pure in-process unwind guard requires no credentials.

Integration Approach:
- Construct immediately before incrementing FACADE_RECORDING_SPAN_DEPTH inside RecordingTelemetry::with_span.
- Rely on Rust automatic Drop execution on normal return and panic unwind.

Performance Considerations:
Connection pooling: None - single stack-allocated usize word with zero heap allocations.
Timeout: Instantaneous single thread-local Cell write on scope exit.
Throughput: O(1) constant-time construction and drop overhead per recorded span.

Error Handling:
- Infallible RAII drop restoration that never panics during unwind.

Fields:
- previous_depth (private usize): exact thread-local depth value restored unconditionally on Drop.

Methods:
- drop(&mut self): restores FACADE_RECORDING_SPAN_DEPTH back to previous_depth.

Generics:
None - FacadeRecordingDepthGuard declares no generic type parameters.

Lifetimes:
None - FacadeRecordingDepthGuard holds only a Copy usize value.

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
struct FacadeRecordingDepthGuard {
    previous_depth: usize,
}

impl Drop for FacadeRecordingDepthGuard {
    /*
    Description: Restores the thread-local FACADE_RECORDING_SPAN_DEPTH cell to its exact
    saved previous_depth value unconditionally whenever this RAII drop guard exits scope
    inside RecordingTelemetry::with_span. Running identically during both normal returns
    and stack unwinding from panicking caller closures guarantees worker and test threads
    never accumulate leaked span depth across subsequent telemetry assertions.

    Purpose: Guarantees exact per-thread recording span depth restoration on scope exit or
    panic unwind so subsequent span calls on the same worker thread observe accurate depth
    accounting.

    Algorithm:
    Writes self.previous_depth directly back to thread-local FACADE_RECORDING_SPAN_DEPTH.

    External Operations:
    - Pure thread-local Cell write; performs zero I/O or external calls.

    Data Serialization:
    Updates a single native usize value in thread-local memory without wire serialization.

    Validation Steps:
    1. Restore previous_depth unconditionally without branching or panicking.

    Parameters:
    None - takes only &mut self.

    Returns:
    Unit () as required by Drop::drop once thread-local depth has been restored.

    Side Effects:
    Writes previous_depth back into thread-local FACADE_RECORDING_SPAN_DEPTH storage.

    Technical Errors:
    - Infallible drop handler; never panics even while unwinding another panic.

    Domain Errors:
    None - Drop::drop returns unit directly.

    Retry Handling:
    None - infallible drop handler requires no retries.

    Pre/Post Conditions:
    - Pre: Entered recording span scope is exiting.
    - Post: Thread-local depth matches exact pre-entry depth.

    Performance:
    O(1) thread-local Cell write with zero heap allocations.

    Thread Safety:
    Thread-local state stays strictly confined to the thread that entered the span.

    Technical Standards:
    Standard Rust RAII drop guard for unwind safety.

    Generics:
    None - drop declares no generic type parameters.

    Lifetimes:
    None - uses only the elided &mut self receiver lifetime.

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
    fn drop(&mut self) {
        FACADE_RECORDING_SPAN_DEPTH.with(|depth| depth.set(self.previous_depth));
    }
}

/*
Description: FacadeRecordingState is the private Mutex-protected ring-buffer state struct
encapsulated inside RecordingTelemetry to retain bounded FIFO VecDeque queues of local
domain TelemetryEvent values and entered span names alongside exact saturating eviction
counters and occupied-record byte tracking (excluding allocator metadata and spare ring
capacity). Keeping both queues strictly bounded by TelemetryLimits::max_recorded_events()
and shared TelemetryLimits::max_recorded_bytes() ensures long-running integration tests,
stress loops, and high-volume diagnostic harnesses evict oldest entries deterministically
without allowing in-memory test double storage to grow unboundedly or exhaust process memory
under sustained telemetry emission across concurrent worker threads, while allowing tests to
assert retained FIFO snapshots, occupied-record bytes, and exact eviction counts cleanly.

Purpose: Bounds retained in-memory telemetry events and span names strictly by
max_recorded_events and shared max_recorded_bytes so long-running or burst test suites evict
oldest entries deterministically without growing heap usage unboundedly.

Implements:
Debug and Default for internal synchronized ring-buffer initialization and diagnostics.

Technical Details:
External Service: None - pure in-memory synchronized ring buffers inside this facade crate.
Client Library: Rust standard library std::collections::VecDeque only.
Serialization: Retains native cloned local domain TelemetryEvent and String records directly.
Authentication: None - in-memory test double storage requires no credentials.

Integration Approach:
- Wrap inside Mutex<FacadeRecordingState> owned privately by RecordingTelemetry.
- Evict oldest queue element via pop_front whenever len >= limits.max_recorded_events().

Performance Considerations:
Connection pooling: None - lazy zero-initial-allocation VecDeque queues.
Timeout: Held only for short in-memory O(1) push/pop critical sections.
Throughput: O(1) amortized FIFO ring eviction strictly bounded by max_recorded_events.

Error Handling:
- Counters use saturating_add so extreme burst loops never overflow usize counters.

Fields:
- events (private VecDeque<TelemetryEvent>): FIFO ring capped by max_recorded_events and max_recorded_bytes.
- retained_event_bytes (private usize): occupied-record estimated byte footprint of queued events.
- evicted_events (private usize): saturating count of oldest or oversized events evicted at capacity.
- span_names (private VecDeque<String>): FIFO ring of entered span names capped by max_recorded_events and max_recorded_bytes.
- retained_span_bytes (private usize): occupied-record estimated byte footprint of queued span names.
- evicted_spans (private usize): saturating count of oldest or oversized span names evicted at capacity.

Methods:
- Derived Default::default() and Debug::fmt() only; mutated exclusively by RecordingTelemetry.

Generics:
None - FacadeRecordingState declares no generic type parameters.

Lifetimes:
None - FacadeRecordingState owns its bounded VecDeque buffers.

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
#[derive(Debug, Default)]
struct FacadeRecordingState {
    events: VecDeque<TelemetryEvent>,
    retained_event_bytes: usize,
    evicted_events: usize,
    span_names: VecDeque<String>,
    retained_span_bytes: usize,
    evicted_spans: usize,
}

/*
Description: TracingTelemetry is the thin single-owner live structured tracing facade
wrapping the pinned external hachi_observability::TracingTelemetry and implementing this
workspace's local domain TelemetryPort cleanly. Centralizing the sole external
hachi-observability dependency strictly inside this owning infrastructure crate enforces
Hachi's single-owner firewall across backend, SDK, and runtime targets, keeps tracing and
tracing-subscriber completely out of domain and application layers, short-circuits disabled
severity levels before converting payloads or allocating attribute summaries, preserves
automatic sensitive-key redaction and correlation IDs, and enforces panic-safe per-thread
span nesting depth caps backed by atomic dropped-span accounting.

Purpose: Live tracing-backed single-owner facade delegating structured telemetry emission
and depth-bounded scoped spans to hachi_observability::TracingTelemetry behind this
workspace's local domain TelemetryPort boundary.

Implements:
TelemetryPort (workspace domain observability port trait) along with Debug and Default.

Technical Details:
External Service: Host process tracing dispatcher accessed via pinned hachi-observability.
Client Library: hachi-observability (encapsulating tracing and tracing-subscriber strictly behind its own single-owner crate).
Serialization: Translates bounded domain events and spans into hachi-observability equivalents only when enabled.
Authentication: None - in-process telemetry dispatch requires no credentials.

Integration Approach:
- Short-circuit emit and with_span via inner.is_enabled before translating any domain model.
- Preserve automatic sensitive-key redaction, bounded attributes, correlation IDs, and max_span_depth caps.

Performance Considerations:
Connection pooling: None - lightweight handle backed by single-owner TracingBridge.
Timeout: Synchronous in-process subscriber dispatch.
Throughput: Disabled severity levels return immediately with zero allocations.

Error Handling:
- Validated domain events and spans translate losslessly within hard safety ceilings; exceeding max_span_depth runs closures inline and increments dropped_spans_count().

Fields:
- inner: private hachi_observability::TracingTelemetry adapter instance.

Methods:
- new() -> Self: constructs a live TracingTelemetry using shipped default TelemetryLimits.
- with_limits(TelemetryLimits) -> Self: constructs a live TracingTelemetry with custom validated TelemetryLimits.
- dropped_spans_count(&self) -> usize: reports spans executed inline at max_span_depth.

Generics:
None - TracingTelemetry declares no generic type parameters.

Lifetimes:
None - TracingTelemetry owns its inner handle with no lifetime parameters.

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
#[derive(Debug, Default)]
pub struct TracingTelemetry {
    inner: UpstreamTracingTelemetry,
}

impl TracingTelemetry {
    /*
    Description: Constructs a live TracingTelemetry single-owner infrastructure facade
    wrapping hachi_observability::TracingTelemetry with shipped default TelemetryLimits as a
    const value without allocating heap memory, opening file handles, or mutating process
    global subscriber state during construction. Composition roots across backend, SDK, and
    runtime targets call this constructor to wire live structured tracing cleanly.

    Purpose: Constructs a live structured tracing single-owner facade backed by shipped
    default TelemetryLimits so composition roots wire TelemetryPort cleanly across backend,
    SDK, and runtime workspaces with zero startup boilerplate.

    Algorithm:
    Straightforward const initialization wrapping UpstreamTracingTelemetry::new().

    External Operations:
    - Pure in-memory const construction; performs zero subscriber or I/O calls.

    Data Serialization:
    Constructs a native Rust facade handle in memory without wire or text serialization.

    Validation Steps:
    1. Initialize inner with UpstreamTracingTelemetry::new().

    Parameters:
    None - takes no explicit arguments.

    Returns:
    Self representing the constructed live TracingTelemetry facade wired to shipped default limits.

    Side Effects:
    Initializes a stack facade value with zero heap allocations or external subscriber mutations.

    Technical Errors:
    - Infallible const constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returns a valid TracingTelemetry ready to serve concurrent TelemetryPort calls.

    Performance:
    O(1) zero-cost const construction.

    Thread Safety:
    Returned facade is Send + Sync and safe to share concurrently across threads.

    Technical Standards:
    Uses Rust const fn, #[must_use], and #[inline] behind a single-owner facade.

    Generics:
    None - new declares no generic type parameters.

    Lifetimes:
    None - introduces no lifetime parameters.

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
    #[must_use]
    #[inline]
    pub const fn new() -> Self {
        Self {
            inner: UpstreamTracingTelemetry::new(),
        }
    }

    /*
    Description: Constructs a live TracingTelemetry single-owner infrastructure facade
    governed by validated caller-supplied local domain TelemetryLimits translated directly
    into pinned hachi_observability::TelemetryLimits so composition roots customize
    per-thread max_span_depth and record safety budgets strictly within hard domain ceilings
    without importing external tracing crates or exposing foreign limit types upward.

    Purpose: Constructs a live TracingTelemetry facade enforcing custom validated
    TelemetryLimits so services tighten per-thread span depth and record bounds cleanly at
    their composition root.

    Algorithm:
    Maps local domain TelemetryLimits to UpstreamTelemetryLimits and wraps UpstreamTracingTelemetry::with_limits.

    External Operations:
    - Pure in-memory construction; performs zero subscriber or I/O operations.

    Data Serialization:
    Translates primitive usize limit fields directly in memory without wire serialization.

    Validation Steps:
    1. Translate validated domain TelemetryLimits fields into UpstreamTelemetryLimits.
    2. Construct UpstreamTracingTelemetry::with_limits.

    Parameters:
    - limits: Validated local domain TelemetryLimits safety budget.

    Returns:
    Self configured with limits enforcing the caller's custom span depth and record bounds.

    Side Effects:
    Initializes a stack facade value with zero heap allocations or external I/O mutations.

    Technical Errors:
    - Infallible since input TelemetryLimits was already validated against identical ceilings.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: Caller provides validated TelemetryLimits.
    - Post: Returned facade enforces limits.max_span_depth() on every with_span call.

    Performance:
    O(1) stack initialization with zero heap allocations.

    Thread Safety:
    Returned facade is Send + Sync and safe to share concurrently across threads.

    Technical Standards:
    Strict single-owner translation isolating external hachi-observability types.

    Generics:
    None - with_limits declares no generic type parameters.

    Lifetimes:
    None - limits is Copy with no lifetime parameters.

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
    #[must_use]
    pub fn with_limits(limits: TelemetryLimits) -> Self {
        Self {
            inner: UpstreamTracingTelemetry::with_limits(map_limits(limits)),
        }
    }

    /*
    Description: Queries the underlying hachi_observability::TracingTelemetry lock-free
    atomic counter reporting the exact number of with_span invocations that bypassed tracing
    span creation and executed inline because active per-thread span nesting depth had
    already reached the configured max_span_depth safety cap on this facade instance.

    Purpose: Exposes the exact lock-free count of depth-capped spans executed inline by this
    TracingTelemetry facade so diagnostics and tests verify nesting-cap enforcement cleanly
    without exposing external tracing internals.

    Algorithm:
    Direct inline delegation to self.inner.dropped_spans_count().

    External Operations:
    - Pure lock-free atomic load inside hachi-observability.

    Data Serialization:
    Returns a native usize counter directly in registers without wire or text serialization.

    Validation Steps:
    1. Forward directly to self.inner.dropped_spans_count().

    Parameters:
    None - borrows only &self.

    Returns:
    usize count of spans bypassed inline after hitting the configured nesting depth cap.

    Side Effects:
    Performs a read-only relaxed atomic load with zero heap allocations or state mutations.

    Technical Errors:
    - Infallible atomic read.

    Domain Errors:
    None - returns usize directly.

    Retry Handling:
    None - infallible atomic read requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Reflects exact number of depth-capped spans observed by this facade.

    Performance:
    O(1) lock-free atomic read.

    Thread Safety:
    Safe across concurrent threads via lock-free atomic counter reads.

    Technical Standards:
    Thin #[inline] single-owner facade accessor.

    Generics:
    None - dropped_spans_count declares no generic type parameters.

    Lifetimes:
    None - uses elided &self receiver lifetime.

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
    #[must_use]
    #[inline]
    pub fn dropped_spans_count(&self) -> usize {
        self.inner.dropped_spans_count()
    }
}

impl TelemetryPort for TracingTelemetry {
    /*
    Description: Queries whether the currently active thread-local or process-global tracing
    subscriber accepts structured events or spans at level by translating the local domain
    TelemetryLevel into hachi_observability::TelemetryLevel and forwarding inline to
    hachi_observability::TracingTelemetry::is_enabled with zero heap allocations, zero locks,
    and zero string conversions so callers skip disabled payload formatting immediately.

    Purpose: Implements TelemetryPort::is_enabled for TracingTelemetry so application and
    domain callers skip constructing expensive diagnostic payloads whenever the active
    subscriber filters out the target severity level.

    Algorithm:
    Maps level via map_level and forwards directly to self.inner.is_enabled.

    External Operations:
    - Queries the active process or thread-local tracing subscriber interest filter.

    Data Serialization:
    Maps a Copy severity enum directly in registers without wire or text serialization.

    Validation Steps:
    1. Map local TelemetryLevel to UpstreamTelemetryLevel.
    2. Return self.inner.is_enabled(mapped).

    Parameters:
    - level: Local domain TelemetryLevel severity to test.

    Returns:
    bool true when the active tracing subscriber accepts events at level.

    Side Effects:
    Performs a read-only subscriber interest check with zero heap allocations or mutations.

    Technical Errors:
    - Infallible interest check.

    Domain Errors:
    None - returns bool directly.

    Retry Handling:
    None - infallible check requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Matches active tracing dispatcher interest state.

    Performance:
    O(1) inline delegation with zero heap allocations.

    Thread Safety:
    Shared &self method safe across concurrent threads via subscriber interest checks.

    Technical Standards:
    Zero-overhead #[inline] delegation behind Hachi's single-owner firewall.

    Generics:
    None - is_enabled declares no generic type parameters.

    Lifetimes:
    None - uses elided &self receiver lifetime.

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
    #[inline]
    fn is_enabled(&self, level: TelemetryLevel) -> bool {
        self.inner.is_enabled(map_level(level))
    }

    /*
    Description: Emits a validated, control-character-sanitized, and sensitive-key-redacted
    local domain TelemetryEvent through the pinned single-owner hachi-observability tracing
    adapter whenever its severity level is enabled by the active subscriber. Disabled levels
    short-circuit immediately with zero allocations before translating any target, message,
    correlation ID, or attribute entries across the crate boundary.

    Purpose: Implements TelemetryPort::emit for TracingTelemetry so structured events carrying
    targets, messages, correlation IDs, redacted attributes, and dropped-attribute counts
    dispatch cleanly to the configured tracing subscriber without leaking vendor types.

    Algorithm:
    1. Short-circuit immediately if !self.inner.is_enabled(map_level(event.level())).
    2. Translate event losslessly into UpstreamTelemetryEvent via convert_event.
    3. Forward to self.inner.emit(&upstream_event).

    External Operations:
    - Dispatches one structured event to the active tracing subscriber via hachi-observability.

    Data Serialization:
    Translates already-bounded domain event fields into UpstreamTelemetryEvent for tracing sink formatting.

    Validation Steps:
    1. Check active subscriber severity interest before converting any strings or attributes.
    2. Preserve target, sanitized message, optional correlation ID, redacted attributes, and dropped count.

    Parameters:
    - event: Validated local domain TelemetryEvent to emit.

    Returns:
    Unit () as required by TelemetryPort::emit after dispatching or filtering the event.

    Side Effects:
    Emits one structured tracing event to the active subscriber when enabled.

    Technical Errors:
    - Never panics; validated domain events always convert cleanly within hard safety ceilings.

    Domain Errors:
    None - TelemetryPort::emit returns unit directly.

    Retry Handling:
    None - best-effort synchronous telemetry emission requires no retries.

    Pre/Post Conditions:
    - Pre: event was validated and sensitive-redacted at domain construction.
    - Post: Disabled events perform zero work; enabled events preserve redaction and correlation.

    Performance:
    Zero heap allocations when disabled; strictly bounded by domain attribute and message caps when enabled.

    Thread Safety:
    Shared &self method safe across concurrent threads via thread-safe tracing dispatch.

    Technical Standards:
    Enforces single-owner isolation without leaking tracing types outside this facade.

    Generics:
    None - emit declares no generic type parameters.

    Lifetimes:
    None - uses elided receiver and event lifetimes.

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
    fn emit(&self, event: &TelemetryEvent) {
        self.inner.emit_borrowed(
            map_level(event.level()),
            event.target(),
            event.correlation_id().map(|c| c.as_str()),
            event.message(),
            event.attributes().iter().map(map_borrowed_attribute),
            event.dropped_attributes(),
        );
    }

    /*
    Description: Executes caller action synchronously inside a depth-bounded structured tracing
    span backed by pinned hachi_observability::TracingTelemetry whenever span.level() is
    enabled by the active subscriber. When disabled, action executes directly inline with zero
    allocations; when enabled, span metadata translates losslessly and thread-local span depth
    restores safely even if action unwinds from a panic.

    Purpose: Implements TelemetryPort::with_span for TracingTelemetry so application and
    domain operations run within correlated, sensitive-redacted tracing spans while keeping
    non-Send tracing span guards completely hidden from caller signatures.

    Algorithm:
    1. If !self.inner.is_enabled(map_level(span.level())), invoke action() inline and return.
    2. Convert span losslessly into UpstreamSpanContext via convert_span.
    3. Delegate to self.inner.with_span(&upstream_span, action).

    External Operations:
    - Enters and exits a thread-scoped tracing span via hachi-observability.

    Data Serialization:
    Translates validated span name, optional correlation ID, redacted attributes, and dropped count.

    Validation Steps:
    1. Check subscriber severity interest before converting span fields.
    2. Guarantee action runs exactly once even if conversion falls back cleanly.

    Parameters:
    - span: Validated local domain SpanContext describing the span.
    - action: Synchronous closure executed once while the span is active.

    Returns:
    Unit () as required by TelemetryPort::with_span after running action once.

    Side Effects:
    Temporarily enters a tracing span on the current thread while action executes.

    Technical Errors:
    - Never fails silently on caller work; runs action inline at max_span_depth and propagates only caller panics.

    Domain Errors:
    None - TelemetryPort::with_span returns unit directly.

    Retry Handling:
    None - synchronous span scoping requires no retries.

    Pre/Post Conditions:
    - Pre: span was validated and sensitive-redacted at domain construction.
    - Post: action executed once and tracing span + nesting depth are restored cleanly on return or unwind.

    Performance:
    Zero allocations when disabled; bounded by configured span limits and 4 KiB field summary cap when enabled.

    Thread Safety:
    Entered tracing span remains strictly thread-local while the facade handle is Send + Sync.

    Technical Standards:
    Synchronous closure scoping avoids leaking !Send EnteredSpan handles across async or thread boundaries.

    Generics:
    None - with_span uses dynamic &mut dyn FnMut() for object safety.

    Lifetimes:
    None - uses elided receiver, span, and closure lifetimes.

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
    fn with_span(&self, span: &SpanContext, action: &mut dyn FnMut()) {
        self.inner.with_span_borrowed(
            map_level(span.level()),
            span.name(),
            span.correlation_id().map(|c| c.as_str()),
            span.dropped_attributes(),
            || span.attributes().iter().map(map_borrowed_attribute),
            action,
        );
    }
}

/*
Description: RecordingTelemetry is a thread-safe, strictly bounded FIFO ring-buffer test
double implementing this workspace's local domain TelemetryPort directly over validated
local domain TelemetryEvent and SpanContext models without touching process-global tracing
subscriber state or risking cross-test interference. Retained events and entered span names
are capped strictly by TelemetryLimits::max_recorded_events() and shared
TelemetryLimits::max_recorded_bytes() (measured by retained_bytes() as the occupied-record
byte estimate across queued events and span names, excluding allocator metadata and spare
ring capacity) with deterministic oldest-first eviction counters so high-volume test loops
never exhaust memory, while nested with_span calls enforce per-thread
TelemetryLimits::max_span_depth() using panic-safe RAII depth restoration and lock-free
atomic dropped-span accounting across concurrent worker and parallel test threads.

Purpose: Bounded thread-safe in-memory TelemetryPort test double preserving exact local
domain TelemetryEvent snapshots, eviction counts, and span depth cap enforcement across
unit and integration tests without invoking global tracing subscribers.

Implements:
TelemetryPort and Debug.

Technical Details:
External Service: None - pure in-memory synchronized ring buffer.
Client Library: Rust standard library only (zero tracing crate imports).
Serialization: Retains validated local domain TelemetryEvent values directly with full fidelity.
Authentication: None - in-memory test double requires no credentials.

Integration Approach:
- Inject RecordingTelemetry::new or with_limits via TelemetryPort in unit and integration tests.
- Inspect captured records deterministically via events_snapshot, span_names_snapshot, and eviction counters.

Performance Considerations:
Connection pooling: None.
Timeout: Short synchronized Mutex critical section.
Throughput: O(1) FIFO ring eviction strictly bounded by max_recorded_events.

Error Handling:
- Recovers cleanly from poisoned Mutex locks without masking test assertions.

Fields:
- min_level (private TelemetryLevel): minimum accepted severity threshold.
- limits (private TelemetryLimits): validated ring capacity and span depth budget.
- state (private Mutex<FacadeRecordingState>): synchronized bounded ring buffers.
- dropped_spans_at_depth_cap (private AtomicUsize): count of spans bypassed at max_span_depth.

Methods:
- new(TelemetryLevel) -> Self
- with_limits(TelemetryLevel, TelemetryLimits) -> Self
- events_snapshot(&self) -> Vec<TelemetryEvent>
- take_events(&self) -> Vec<TelemetryEvent>
- retained_bytes(&self) -> usize (occupied-record byte estimate across queued events and span names, excluding allocator metadata and spare ring capacity)
- span_names_snapshot(&self) -> Vec<String>
- evicted_events_count(&self) -> usize
- evicted_spans_count(&self) -> usize
- dropped_spans_count(&self) -> usize
- clear(&self)

Generics:
None - RecordingTelemetry declares no generic type parameters.

Lifetimes:
None - RecordingTelemetry owns its synchronized ring buffers.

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
#[derive(Debug)]
pub struct RecordingTelemetry {
    min_level: TelemetryLevel,
    limits: TelemetryLimits,
    state: Mutex<FacadeRecordingState>,
    dropped_spans_at_depth_cap: AtomicUsize,
}

impl RecordingTelemetry {
    /*
    Description: Constructs a thread-safe bounded FIFO ring-buffer RecordingTelemetry test
    double retaining local domain TelemetryEvent records and entered span names at or above
    min_level under shipped default TelemetryLimits without allocating upfront ring storage
    or mutating global subscriber state, enabling isolated parallel unit and integration tests.

    Purpose: Constructs a deterministic bounded RecordingTelemetry test adapter using shipped
    default TelemetryLimits so unit and integration suites inspect emitted events and spans
    without relying on global tracing subscriber state.

    Algorithm:
    Delegates directly to Self::with_limits(min_level, TelemetryLimits::default_limits()).

    External Operations:
    - Pure in-memory initialization with zero I/O or external calls.

    Data Serialization:
    Initializes empty in-memory ring queues directly without wire or text serialization.

    Validation Steps:
    1. Forward min_level and TelemetryLimits::default_limits() to Self::with_limits.

    Parameters:
    - min_level: Minimum TelemetryLevel severity retained by this recorder.

    Returns:
    Self ready for concurrent TelemetryPort assertions under default safety limits.

    Side Effects:
    Initializes empty synchronized recording state lazily with zero upfront buffer allocation.

    Technical Errors:
    - Infallible constructor.

    Domain Errors:
    None - returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Recorder retains at most default max_recorded_events entries.

    Performance:
    O(1) lazy initialization.

    Thread Safety:
    Returned RecordingTelemetry is Send + Sync and safe across concurrent test threads.

    Technical Standards:
    Follows Hachi bounded memory safety rules for test doubles.

    Generics:
    None - new declares no generic type parameters.

    Lifetimes:
    None - introduces no lifetime parameters.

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
    #[must_use]
    pub fn new(min_level: TelemetryLevel) -> Self {
        Self::with_limits(min_level, TelemetryLimits::default_limits())
    }

    /*
    Description: Constructs a thread-safe bounded FIFO ring-buffer RecordingTelemetry test
    double retaining local domain TelemetryEvent records and span names at or above min_level
    governed by validated caller-supplied TelemetryLimits ring capacity and span nesting depth
    caps so tests verify oldest-first eviction and depth-cap bypass deterministically.

    Purpose: Constructs a deterministic RecordingTelemetry test adapter enforcing custom
    validated TelemetryLimits so tests verify ring-buffer eviction and max_span_depth
    enforcement explicitly without global state.

    Algorithm:
    Stores min_level, limits, empty synchronized ring queues, and zeroed AtomicUsize counter.

    External Operations:
    - Pure in-memory initialization; performs zero external calls.

    Data Serialization:
    Initializes native Rust ring buffers directly in memory without wire serialization.

    Validation Steps:
    1. Store pre-validated TelemetryLimits directly.

    Parameters:
    - min_level: Minimum TelemetryLevel severity retained.
    - limits: Validated local domain TelemetryLimits.

    Returns:
    Self configured with min_level and caller-supplied ring and depth limits.

    Side Effects:
    Initializes empty synchronized queues lazily with zero upfront heap allocation.

    Technical Errors:
    - Infallible constructor.

    Domain Errors:
    None - returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: Caller supplies validated TelemetryLimits.
    - Post: Retained events and spans never exceed limits.max_recorded_events().

    Performance:
    O(1) lazy initialization.

    Thread Safety:
    Returned RecordingTelemetry is Send + Sync and safe across concurrent test threads.

    Technical Standards:
    Bounded FIFO ring buffer with explicit eviction accounting.

    Generics:
    None - with_limits declares no generic type parameters.

    Lifetimes:
    None - introduces no lifetime parameters.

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
    #[must_use]
    pub fn with_limits(min_level: TelemetryLevel, limits: TelemetryLimits) -> Self {
        Self {
            min_level,
            limits,
            state: Mutex::new(FacadeRecordingState::default()),
            dropped_spans_at_depth_cap: AtomicUsize::new(0),
        }
    }

    /*
    Description: Acquires the internal recording Mutex (recovering cleanly if poisoned) and
    clones all currently retained local domain TelemetryEvent records out of the bounded FIFO
    ring buffer in oldest-to-newest emission order so unit and integration tests inspect exact
    messages, correlation IDs, redacted attributes, and truncation flags safely.

    Purpose: Returns a deterministic owned snapshot of every TelemetryEvent currently retained
    inside the bounded RecordingTelemetry ring buffer in oldest-to-newest FIFO order for
    repeatable test assertions.

    Algorithm:
    Locks state (recovering cleanly on poison) and clones retained VecDeque entries into Vec.

    External Operations:
    - Pure in-memory Mutex lock and clone; performs zero I/O.

    Data Serialization:
    Clones native local domain TelemetryEvent structs in memory without wire serialization.

    Validation Steps:
    1. Acquire Mutex recovering cleanly on poison.
    2. Collect cloned events in FIFO order.

    Parameters:
    None - borrows only &self.

    Returns:
    Vec<TelemetryEvent> bounded strictly by limits.max_recorded_events() in FIFO order.

    Side Effects:
    Allocates snapshot Vec sized to currently retained events without mutating recorder state.

    Technical Errors:
    - Poisoned Mutex locks recover cleanly via PoisonError::into_inner.

    Domain Errors:
    None - returns Vec<TelemetryEvent> directly.

    Retry Handling:
    None - synchronous snapshot read requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returned Vec length never exceeds limits.max_recorded_events().

    Performance:
    O(retained_events).

    Thread Safety:
    Synchronized via internal Mutex allowing safe concurrent snapshots across threads.

    Technical Standards:
    Bounded memory snapshot preserving exact domain event fidelity.

    Generics:
    None - events_snapshot declares no generic type parameters.

    Lifetimes:
    None - returns owned Vec.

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
    #[must_use]
    pub fn events_snapshot(&self) -> Vec<TelemetryEvent> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.events.iter().cloned().collect()
    }

    /*
    Description: Acquires the internal recording Mutex (recovering cleanly if poisoned) and
    moves all currently retained local domain TelemetryEvent records out of the bounded FIFO
    ring buffer in oldest-to-newest emission order while resetting only retained_event_bytes
    to zero (leaving retained_span_bytes intact for any queued span names) and releasing the
    Mutex guard BEFORE converting the drained VecDeque into Vec without cloning a single
    retained event under the lock so test harnesses inspect large captured bursts cleanly.

    Purpose: Drains all retained TelemetryEvent records out of this RecordingTelemetry ring
    buffer in FIFO order with zero event cloning under the mutex, resets retained_event_bytes
    to zero while preserving retained_span_bytes, and drops the lock before Vec::from.

    Algorithm:
    Locks state inside a narrow scope, resets guard.retained_event_bytes to 0, swaps out
    guard.events via std::mem::take, releases the Mutex guard, and converts the drained
    VecDeque into Vec outside the lock.

    External Operations:
    - Pure in-memory Mutex move; performs zero I/O or event cloning.

    Data Serialization:
    Moves native local domain TelemetryEvent structs directly in memory without wire serialization.

    Validation Steps:
    1. Acquire Mutex recovering cleanly on poison.
    2. Move VecDeque out via std::mem::take and reset retained_event_bytes to zero before unlocking.
    3. Convert the owned VecDeque into Vec after dropping the Mutex guard.

    Parameters:
    None - borrows only &self.

    Returns:
    Vec<TelemetryEvent> drained in oldest-to-newest FIFO order with zero per-event clones.

    Side Effects:
    Empties the retained event ring buffer and resets retained_event_bytes to zero while
    preserving retained_span_bytes for queued span names and cumulative eviction counters.

    Technical Errors:
    - Poisoned Mutex locks recover cleanly via PoisonError::into_inner.

    Domain Errors:
    None - returns Vec<TelemetryEvent> directly.

    Retry Handling:
    None - synchronous drain operation requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Event ring buffer is empty and retained_bytes() reflects only retained span names.

    Performance:
    O(1) under the Mutex lock plus O(retained_events) pointer-only shift outside the lock if wrapped.

    Thread Safety:
    Synchronized via internal Mutex released strictly before Vec conversion.

    Technical Standards:
    Zero-clone bounded drain avoiding snapshot peak memory doubling or lock contention during Vec::from.

    Generics:
    None - take_events declares no generic type parameters.

    Lifetimes:
    None - returns owned Vec.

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
    #[must_use]
    pub fn take_events(&self) -> Vec<TelemetryEvent> {
        let drained = {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.retained_event_bytes = 0;
            std::mem::take(&mut guard.events)
        };
        Vec::from(drained)
    }

    /*
    Description: Acquires the internal recording Mutex safely (recovering cleanly from
    poisoned locks without panicking) and returns the occupied-record byte estimate tracked
    across all currently queued TelemetryEvent records and entered span names inside this
    RecordingTelemetry FIFO ring buffer (excluding allocator metadata and spare ring
    capacity) so tests, diagnostics, and operators verify compliance with
    TelemetryLimits::max_recorded_bytes() deterministically across threads.

    Purpose: Reports the occupied-record byte estimate across currently queued events and
    span names in this RecordingTelemetry instance (excluding allocator metadata and spare
    ring capacity), always remaining <= limits.max_recorded_bytes().

    Algorithm:
    Locks state recovering cleanly on poison and returns
    guard.retained_event_bytes.saturating_add(guard.retained_span_bytes).

    External Operations:
    - Pure in-memory synchronized counter read.

    Data Serialization:
    Returns a native usize byte count in registers without wire serialization.

    Validation Steps:
    1. Lock state and return retained_event_bytes.saturating_add(retained_span_bytes).

    Parameters:
    None - borrows only &self.

    Returns:
    usize occupied-record byte estimate across queued events and span names (excluding
    allocator metadata and spare ring capacity), bounded strictly by limits.max_recorded_bytes().

    Side Effects:
    Performs a read-only Mutex-synchronized load with zero heap allocations.

    Technical Errors:
    - Recovers cleanly from poisoned Mutex locks.

    Domain Errors:
    None - returns usize directly.

    Retry Handling:
    None - infallible counter read.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returned value never exceeds limits.max_recorded_bytes().

    Performance:
    O(1).

    Thread Safety:
    Synchronized via internal Mutex for safe concurrent reads across threads.

    Technical Standards:
    Explicit aggregate occupied-record byte budget visibility across events and span names.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - uses elided &self lifetime.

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
    #[must_use]
    pub fn retained_bytes(&self) -> usize {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard
            .retained_event_bytes
            .saturating_add(guard.retained_span_bytes)
    }

    /*
    Description: Acquires the internal recording Mutex (recovering cleanly if poisoned) and
    clones all currently retained entered span names out of the bounded FIFO ring buffer in
    oldest-to-newest order so test suites verify span entry ordering, filtering, and nesting
    depth cutoff deterministically without touching global tracing state.

    Purpose: Returns a deterministic owned snapshot of all span names currently retained
    inside the bounded RecordingTelemetry ring buffer in oldest-to-newest FIFO order for
    structured span assertions.

    Algorithm:
    Locks state (recovering cleanly on poison) and clones retained span_names entries into Vec.

    External Operations:
    - Pure in-memory Mutex lock and clone; performs zero I/O.

    Data Serialization:
    Clones validated span name Strings in memory without wire or text serialization.

    Validation Steps:
    1. Acquire Mutex recovering cleanly on poison.
    2. Collect cloned span names in FIFO order.

    Parameters:
    None - borrows only &self.

    Returns:
    Vec<String> bounded strictly by limits.max_recorded_events() in oldest-to-newest order.

    Side Effects:
    Allocates snapshot Vec sized to currently retained span names without mutating state.

    Technical Errors:
    - Poisoned Mutex locks recover cleanly via PoisonError::into_inner.

    Domain Errors:
    None - returns Vec<String> directly.

    Retry Handling:
    None - synchronous snapshot read requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returned Vec length never exceeds limits.max_recorded_events().

    Performance:
    O(retained_spans).

    Thread Safety:
    Synchronized via internal Mutex allowing safe concurrent snapshots across threads.

    Technical Standards:
    Bounded memory snapshot for deterministic test inspection.

    Generics:
    None - span_names_snapshot declares no generic type parameters.

    Lifetimes:
    None - returns owned Vec.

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
    #[must_use]
    pub fn span_names_snapshot(&self) -> Vec<String> {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.span_names.iter().cloned().collect()
    }

    /*
    Description: Acquires the internal recording Mutex (recovering cleanly on poison) and
    reads the exact saturating count of oldest TelemetryEvent records evicted from this
    RecordingTelemetry FIFO ring buffer after reaching limits.max_recorded_events() so unit
    and integration tests assert bounded memory ceilings and deterministic oldest-first
    eviction explicitly under sustained event bursts.

    Purpose: Reports how many oldest recorded events were evicted from the bounded ring buffer
    since creation or last clear() so tests verify deterministic memory caps under event bursts.

    Algorithm:
    Locks state (recovering cleanly on poison) and returns guard.evicted_events.

    External Operations:
    - Pure in-memory synchronized counter read.

    Data Serialization:
    Returns a native usize counter directly in registers without wire serialization.

    Validation Steps:
    1. Lock state and read evicted_events counter.

    Parameters:
    None - borrows only &self.

    Returns:
    usize count of oldest events evicted since construction or last clear().

    Side Effects:
    Performs a read-only Mutex-synchronized counter load with zero heap allocations.

    Technical Errors:
    - Recovers cleanly from poisoned Mutex locks.

    Domain Errors:
    None - returns usize directly.

    Retry Handling:
    None - infallible counter read.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Exact saturating eviction count returned.

    Performance:
    O(1).

    Thread Safety:
    Synchronized via internal Mutex for safe concurrent counter reads across threads.

    Technical Standards:
    Explicit bounded ring-buffer eviction observability.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - uses elided &self lifetime.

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
    #[must_use]
    pub fn evicted_events_count(&self) -> usize {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.evicted_events
    }

    /*
    Description: Acquires the internal recording Mutex (recovering cleanly on poison) and
    reads the exact saturating count of oldest entered span names evicted from this
    RecordingTelemetry FIFO ring buffer after reaching limits.max_recorded_events() so tests
    assert bounded span retention explicitly under sustained telemetry loops.

    Purpose: Reports how many oldest recorded span names were evicted from the bounded ring
    buffer since creation or last clear() so tests verify bounded span retention explicitly.

    Algorithm:
    Locks state (recovering cleanly on poison) and returns guard.evicted_spans.

    External Operations:
    - Pure in-memory synchronized counter read.

    Data Serialization:
    Returns a native usize counter directly in registers without wire serialization.

    Validation Steps:
    1. Lock state and read evicted_spans counter.

    Parameters:
    None - borrows only &self.

    Returns:
    usize count of oldest span entries evicted since construction or last clear().

    Side Effects:
    Performs a read-only Mutex-synchronized counter load with zero heap allocations.

    Technical Errors:
    - Recovers cleanly from poisoned Mutex locks.

    Domain Errors:
    None - returns usize directly.

    Retry Handling:
    None - infallible counter read.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Exact saturating span eviction count returned.

    Performance:
    O(1).

    Thread Safety:
    Synchronized via internal Mutex for safe concurrent counter reads across threads.

    Technical Standards:
    Explicit bounded ring-buffer eviction observability.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - uses elided &self lifetime.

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
    #[must_use]
    pub fn evicted_spans_count(&self) -> usize {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.evicted_spans
    }

    /*
    Description: Loads the lock-free relaxed atomic count of RecordingTelemetry::with_span
    invocations that bypassed span recording and executed caller closures inline because
    active per-thread span depth had already reached limits.max_span_depth() during deeply
    nested or recursive calls across unit, integration, or small-stack stress tests without
    acquiring any synchronization lock.

    Purpose: Exposes the exact lock-free count of depth-capped spans executed inline by this
    RecordingTelemetry test adapter so recursive span tests assert max_span_depth safety
    deterministically.

    Algorithm:
    Reads self.dropped_spans_at_depth_cap with Ordering::Relaxed.

    External Operations:
    - Pure lock-free atomic load.

    Data Serialization:
    Returns a native usize counter directly in registers without wire serialization.

    Validation Steps:
    1. Read AtomicUsize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize count of spans bypassed inline at the configured nesting depth cap.

    Side Effects:
    Performs a read-only relaxed atomic load with zero heap allocations or mutations.

    Technical Errors:
    - Infallible atomic read.

    Domain Errors:
    None - returns usize directly.

    Retry Handling:
    None - infallible atomic read.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Exact count of depth-capped spans returned.

    Performance:
    O(1) lock-free atomic read.

    Thread Safety:
    Lock-free AtomicUsize load safe across concurrent worker and test threads.

    Technical Standards:
    Explicit span-depth overflow observability.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - uses elided &self lifetime.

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
    #[must_use]
    pub fn dropped_spans_count(&self) -> usize {
        self.dropped_spans_at_depth_cap.load(Ordering::Relaxed)
    }

    /*
    Description: Acquires the internal recording Mutex (recovering cleanly on poison), clears
    all retained TelemetryEvent and span-name FIFO queues, zeroes both eviction counters, and
    resets the atomic depth-cap bypass counter to zero so multi-phase integration tests reuse
    one RecordingTelemetry instance cleanly between test stages.

    Purpose: Resets all recorded events, span names, eviction counters, and depth-cap bypass
    counters to zero so multi-phase integration tests reuse a single RecordingTelemetry handle
    cleanly without cross-phase contamination.

    Algorithm:
    Locks state, clears both VecDeque rings, zeroes eviction counters, and stores 0 into dropped_spans_at_depth_cap.

    External Operations:
    - Pure in-memory synchronized state reset.

    Data Serialization:
    Clears native in-memory ring queues directly without wire or text serialization.

    Validation Steps:
    1. Lock Mutex recovering cleanly on poison.
    2. Clear queues and reset all counters to zero.

    Parameters:
    None - borrows only &self.

    Returns:
    Unit () once all retained ring entries and counters have been reset.

    Side Effects:
    Removes all retained entries and resets eviction and depth-cap counters to zero.

    Technical Errors:
    - Recovers cleanly from poisoned Mutex locks.

    Domain Errors:
    None - returns unit directly.

    Retry Handling:
    None - synchronous reset requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Snapshots are empty and all counters equal 0.

    Performance:
    O(retained_entries).

    Thread Safety:
    Synchronized via internal Mutex and AtomicUsize for safe concurrent resets across threads.

    Technical Standards:
    Clean test-double reset helper without leaking state.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - uses elided &self lifetime.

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
    pub fn clear(&self) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.events.clear();
        guard.retained_event_bytes = 0;
        guard.evicted_events = 0;
        guard.span_names.clear();
        guard.retained_span_bytes = 0;
        guard.evicted_spans = 0;
        self.dropped_spans_at_depth_cap.store(0, Ordering::Relaxed);
    }
}

impl TelemetryPort for RecordingTelemetry {
    /*
    Description: Compares the requested local domain TelemetryLevel severity against this
    RecordingTelemetry instance's configured min_level threshold using the total severity
    ordering Trace < Debug < Info < Warn < Error so tests and application services filter
    verbose records deterministically with zero allocations or locking.

    Purpose: Implements TelemetryPort::is_enabled for RecordingTelemetry so callers filter
    low-severity events deterministically against min_level before constructing payloads in
    tests and diagnostics.

    Algorithm:
    Returns level >= self.min_level.

    External Operations:
    - Pure in-memory Copy enum comparison.

    Data Serialization:
    Compares Copy severity enum values in registers without wire or text serialization.

    Validation Steps:
    1. Compare ordered TelemetryLevel variants directly.

    Parameters:
    - level: Requested local domain TelemetryLevel severity.

    Returns:
    bool true when level meets or exceeds this recorder's configured min_level threshold.

    Side Effects:
    Performs a read-only comparison with zero heap allocations or state mutations.

    Technical Errors:
    - Infallible comparison.

    Domain Errors:
    None - returns bool directly.

    Retry Handling:
    None - infallible comparison.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Matches TelemetryLevel total ordering.

    Performance:
    O(1) comparison with zero allocations.

    Thread Safety:
    Shared &self comparison safe across concurrent threads without locking.

    Technical Standards:
    Zero-allocation severity check.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - uses elided &self lifetime.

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
    #[inline]
    fn is_enabled(&self, level: TelemetryLevel) -> bool {
        level >= self.min_level
    }

    /*
    Description: Evaluates event.level() against min_level and, when enabled, acquires the
    recording Mutex to append a cloned local domain TelemetryEvent into the bounded FIFO
    VecDeque ring buffer governed by BOTH limits.max_recorded_events() and shared
    limits.max_recorded_bytes() across queued events and span names. Oversized single events
    exceeding max_recorded_bytes are dropped with evicted_events += 1; otherwise oldest
    events are evicted first followed by oldest span names if aggregate bytes still exceed
    max_recorded_bytes.

    Purpose: Implements TelemetryPort::emit for RecordingTelemetry so emitted local domain
    events are retained in FIFO order under strict entry-count and aggregate occupied-record
    byte ceilings across queued events and span names.

    Algorithm:
    1. Short-circuit immediately if !self.is_enabled(event.level()).
    2. Compute incoming_bytes = event.estimated_bytes(); if > max_bytes, bump evicted_events and return.
    3. While events.len() >= cap or retained_event_bytes + retained_span_bytes + incoming_bytes > max_bytes,
       evict oldest events first then oldest span names if still over max_bytes.
    4. Push cloned event to guard.events and add incoming_bytes to guard.retained_event_bytes.

    External Operations:
    - Pure in-memory synchronized ring-buffer append.

    Data Serialization:
    Retains cloned native local domain TelemetryEvent values directly without wire serialization.

    Validation Steps:
    1. Check severity threshold before locking.
    2. Enforce limits.max_recorded_events() and limits.max_recorded_bytes() before pushing.

    Parameters:
    - event: Validated local domain TelemetryEvent to record.

    Returns:
    Unit () as required by TelemetryPort::emit after recording or filtering event.

    Side Effects:
    Appends event to bounded ring buffer (evicting oldest entries when count or byte caps apply).

    Technical Errors:
    - Recovers cleanly from poisoned Mutex locks without panicking.

    Domain Errors:
    None - returns unit directly.

    Retry Handling:
    None - synchronous in-memory append.

    Pre/Post Conditions:
    - Pre: Validated local TelemetryEvent.
    - Post: Retained events <= limits.max_recorded_events() and retained_bytes() <= limits.max_recorded_bytes().

    Performance:
    Amortized O(1) ring operation plus TelemetryEvent clone.

    Thread Safety:
    Synchronized via internal Mutex for safe concurrent recording across worker threads.

    Technical Standards:
    Strictly bounded in-memory ring eviction across both count and aggregate occupied-record bytes.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - uses elided receiver and event lifetimes.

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
    fn emit(&self, event: &TelemetryEvent) {
        if !self.is_enabled(event.level()) {
            return;
        }
        let incoming_bytes = event.estimated_bytes();
        let max_bytes = self.limits.max_recorded_bytes();
        let cap = self.limits.max_recorded_events();
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if incoming_bytes > max_bytes {
            guard.evicted_events = guard.evicted_events.saturating_add(1);
            return;
        }
        while guard.events.len() >= cap
            || guard
                .retained_event_bytes
                .saturating_add(guard.retained_span_bytes)
                .saturating_add(incoming_bytes)
                > max_bytes
        {
            if let Some(oldest) = guard.events.pop_front() {
                guard.retained_event_bytes = guard
                    .retained_event_bytes
                    .saturating_sub(oldest.estimated_bytes());
                guard.evicted_events = guard.evicted_events.saturating_add(1);
            } else if guard
                .retained_event_bytes
                .saturating_add(guard.retained_span_bytes)
                .saturating_add(incoming_bytes)
                > max_bytes
                && let Some(oldest_span) = guard.span_names.pop_front()
            {
                guard.retained_span_bytes = guard
                    .retained_span_bytes
                    .saturating_sub(span_name_estimated_bytes(&oldest_span));
                guard.evicted_spans = guard.evicted_spans.saturating_add(1);
            } else {
                if guard.events.is_empty() {
                    guard.retained_event_bytes = 0;
                }
                if guard.span_names.is_empty() {
                    guard.retained_span_bytes = 0;
                }
                break;
            }
        }
        guard.events.push_back(event.clone());
        guard.retained_event_bytes = guard.retained_event_bytes.saturating_add(incoming_bytes);
    }

    /*
    Description: Records span.name() into the bounded FIFO span ring whenever span.level()
    meets min_level and current thread-local span depth is strictly below max_span_depth,
    enforcing BOTH limits.max_recorded_events() and shared limits.max_recorded_bytes() across
    queued span names and events. Oversized single span names exceeding max_recorded_bytes
    are dropped with evicted_spans += 1 while still running action() inside the panic-safe
    FacadeRecordingDepthGuard; otherwise oldest span names are evicted first followed by
    oldest events if aggregate bytes still exceed max_recorded_bytes, dropping the Mutex
    strictly before invoking action to prevent nested-span deadlocks.

    Purpose: Implements TelemetryPort::with_span for RecordingTelemetry so tests assert
    entered span names, strict count and aggregate byte ceilings, and bounded panic-safe
    nesting depth enforcement deterministically.

    Algorithm:
    1. If !self.is_enabled(span.level()), execute action() inline and return.
    2. If FACADE_RECORDING_SPAN_DEPTH >= limits.max_span_depth(), increment atomic bypass counter and run action() inline.
    3. Install FacadeRecordingDepthGuard and increment thread-local span depth.
    4. Lock state: if span_name_estimated_bytes(span.name()) > max_bytes, bump evicted_spans;
       else evict oldest span names first then oldest events until within count and byte limits,
       push span name, and add incoming_bytes to retained_span_bytes.
    5. Release lock and invoke action().

    External Operations:
    - Pure in-memory synchronized ring append and thread-local depth tracking.

    Data Serialization:
    Stores validated span name Strings directly in memory without wire serialization.

    Validation Steps:
    1. Filter by min_level and enforce per-thread max_span_depth before recording.
    2. Enforce max_recorded_events and max_recorded_bytes across span names and events.
    3. Release Mutex before executing action so nested with_span calls never deadlock.

    Parameters:
    - span: Validated local domain SpanContext.
    - action: Synchronous closure executed once inside the recorded span scope.

    Returns:
    Unit () as required by TelemetryPort::with_span after running action once.

    Side Effects:
    Appends span name to bounded ring (or counts eviction if oversized) and updates
    thread-local depth during action.

    Technical Errors:
    - Recovers cleanly from poisoned Mutex locks; propagates only caller closure panics while restoring depth via RAII drop.

    Domain Errors:
    None - returns unit directly.

    Retry Handling:
    None - synchronous span scoping.

    Pre/Post Conditions:
    - Pre: Validated local SpanContext.
    - Post: action ran once, retained_bytes() <= limits.max_recorded_bytes(), and thread-local depth matches exact pre-entry depth.

    Performance:
    Amortized O(1) bounded ring operation plus span name clone.

    Thread Safety:
    Mutex is released before running action while thread-local depth stays strictly per-thread.

    Technical Standards:
    Panic-safe RAII depth restoration preventing worker thread state corruption.

    Generics:
    None - uses &mut dyn FnMut() for trait object safety.

    Lifetimes:
    None - uses elided lifetimes.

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
    fn with_span(&self, span: &SpanContext, action: &mut dyn FnMut()) {
        if !self.is_enabled(span.level()) {
            action();
            return;
        }
        let current = FACADE_RECORDING_SPAN_DEPTH.with(Cell::get);
        if current >= self.limits.max_span_depth() {
            self.dropped_spans_at_depth_cap
                .fetch_add(1, Ordering::Relaxed);
            action();
            return;
        }
        let _guard = FacadeRecordingDepthGuard {
            previous_depth: current,
        };
        FACADE_RECORDING_SPAN_DEPTH.with(|depth| depth.set(current.saturating_add(1)));
        let incoming_bytes = span_name_estimated_bytes(span.name());
        let max_bytes = self.limits.max_recorded_bytes();
        let cap = self.limits.max_recorded_events();
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if incoming_bytes > max_bytes {
                state.evicted_spans = state.evicted_spans.saturating_add(1);
            } else {
                while state.span_names.len() >= cap
                    || state
                        .retained_event_bytes
                        .saturating_add(state.retained_span_bytes)
                        .saturating_add(incoming_bytes)
                        > max_bytes
                {
                    if let Some(oldest_span) = state.span_names.pop_front() {
                        state.retained_span_bytes = state
                            .retained_span_bytes
                            .saturating_sub(span_name_estimated_bytes(&oldest_span));
                        state.evicted_spans = state.evicted_spans.saturating_add(1);
                    } else if state
                        .retained_event_bytes
                        .saturating_add(state.retained_span_bytes)
                        .saturating_add(incoming_bytes)
                        > max_bytes
                        && let Some(oldest_event) = state.events.pop_front()
                    {
                        state.retained_event_bytes = state
                            .retained_event_bytes
                            .saturating_sub(oldest_event.estimated_bytes());
                        state.evicted_events = state.evicted_events.saturating_add(1);
                    } else {
                        if state.span_names.is_empty() {
                            state.retained_span_bytes = 0;
                        }
                        if state.events.is_empty() {
                            state.retained_event_bytes = 0;
                        }
                        break;
                    }
                }
                state.span_names.push_back(span.name().to_string());
                state.retained_span_bytes =
                    state.retained_span_bytes.saturating_add(incoming_bytes);
            }
        }
        action();
    }
}

/*
Description: NoopTelemetry is the zero-sized Copy single-owner infrastructure facade
wrapping hachi_observability::NoopTelemetry and implementing this workspace's local domain
TelemetryPort by unconditionally reporting every severity level disabled, discarding all
emitted TelemetryEvent values immediately, and executing TelemetryPort::with_span closures
directly inline with zero heap allocations, zero synchronization locks, and zero thread-local
state overhead. Composition roots across backend, SDK, and runtime workspaces wire this
adapter whenever structured telemetry is intentionally disabled in microbenchmarks, quiet
unit test harnesses, or minimal embedded runtimes without modifying domain or application
code.

Purpose: Zero-overhead no-op implementation of the workspace TelemetryPort for disabled
telemetry deployments, quiet test suites, and hot-path benchmarks without leaking external
observability crates upward.

Implements:
TelemetryPort, Clone, Copy, Debug, and Default.

Technical Details:
External Service: None - zero-sized in-process no-op handle.
Client Library: hachi-observability (zero-sized NoopTelemetry handle).
Serialization: Performs zero serialization or payload formatting on any path.
Authentication: None - stateless no-op adapter requires no credentials.

Integration Approach:
- Wire NoopTelemetry::new() at composition roots when structured telemetry is disabled.

Performance Considerations:
Connection pooling: None.
Timeout: Zero runtime latency.
Throughput: Zero allocations and direct inline closure execution.

Error Handling:
- Infallible no-op operations; propagates only caller closure panics unchanged.

Fields:
- inner (private UpstreamNoopTelemetry): zero-sized upstream no-op handle.

Methods:
- new() -> Self
- is_enabled(&self, TelemetryLevel) -> bool
- emit(&self, &TelemetryEvent)
- with_span(&self, &SpanContext, &mut dyn FnMut())

Generics:
None - NoopTelemetry declares no generic type parameters.

Lifetimes:
None - zero-sized Copy struct with no lifetime parameters.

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
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopTelemetry {
    inner: UpstreamNoopTelemetry,
}

impl NoopTelemetry {
    /*
    Description: Constructs a zero-sized stateless NoopTelemetry single-owner facade
    wrapping hachi_observability::NoopTelemetry as a const value with zero heap allocation,
    zero runtime initialization cost, and zero subscriber side effects so composition roots
    and benchmarks wire a disabled TelemetryPort statically across all workspace targets.

    Purpose: Constructs a zero-sized NoopTelemetry handle as a const value so composition
    roots, benchmarks, and disabled-telemetry tests instantiate a stateless TelemetryPort
    implementation cleanly with zero overhead.

    Algorithm:
    Returns Self wrapping UpstreamNoopTelemetry::new().

    External Operations:
    - Pure const initialization; zero I/O or OS calls.

    Data Serialization:
    Constructs a zero-sized handle in memory without wire or text serialization.

    Validation Steps:
    1. Construct zero-sized Self directly.

    Parameters:
    None.

    Returns:
    Self representing a zero-sized stateless NoopTelemetry adapter handle.

    Side Effects:
    Pure zero-sized const construction producing zero heap allocations or state mutations.

    Technical Errors:
    - Infallible const constructor.

    Domain Errors:
    None - returns Self directly.

    Retry Handling:
    None - infallible constructor.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returns valid stateless NoopTelemetry facade.

    Performance:
    O(1) zero-sized const construction.

    Thread Safety:
    Stateless Copy value safe to clone and share concurrently across all threads.

    Technical Standards:
    Zero-cost const fn behind single-owner facade.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None.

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
    #[must_use]
    #[inline]
    pub const fn new() -> Self {
        Self {
            inner: UpstreamNoopTelemetry::new(),
        }
    }
}

impl TelemetryPort for NoopTelemetry {
    /*
    Description: Delegates unconditionally to hachi_observability::NoopTelemetry::is_enabled
    and returns false for every TelemetryLevel severity without allocating heap memory,
    acquiring locks, or inspecting global subscriber state so application and domain callers
    skip constructing unused TelemetryEvent, CorrelationId, and SpanContext payloads whenever
    structured telemetry is disabled.

    Purpose: Implements TelemetryPort::is_enabled for NoopTelemetry by unconditionally
    returning false so application callers avoid unnecessary payload building whenever wired
    to a disabled telemetry sink.

    Algorithm:
    Delegates directly to self.inner.is_enabled(map_level(level)).

    External Operations:
    - Pure constant false return; performs zero subscriber or I/O calls.

    Data Serialization:
    Performs no serialization or formatting; returns a constant boolean register value.

    Validation Steps:
    1. Return false via inner no-op check.

    Parameters:
    - level: Requested TelemetryLevel severity (ignored).

    Returns:
    bool always false regardless of requested severity level.

    Side Effects:
    Performs a read-only constant return with zero heap allocations or state mutations.

    Technical Errors:
    - Infallible no-op check.

    Domain Errors:
    None - returns bool directly.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Always returns false.

    Performance:
    O(1) zero-allocation inline constant return.

    Thread Safety:
    Stateless Copy method safe across all concurrent threads without synchronization.

    Technical Standards:
    Zero-overhead #[inline] delegation.

    Generics:
    None.

    Lifetimes:
    None.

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
    #[inline]
    fn is_enabled(&self, level: TelemetryLevel) -> bool {
        self.inner.is_enabled(map_level(level))
    }

    /*
    Description: Immediately discards the supplied local domain TelemetryEvent reference
    without allocating heap memory, reading attributes, acquiring synchronization locks, or
    emitting formatted output so disabled-telemetry deployments, quiet test suites, and
    microbenchmarks incur zero runtime latency or memory overhead on every TelemetryPort::emit
    hot path across all workspace crates.

    Purpose: Implements TelemetryPort::emit for NoopTelemetry as a zero-cost no-op so
    disabled telemetry deployments incur no I/O or memory overhead on event hot paths.

    Algorithm:
    Empty inline body returning immediately.

    External Operations:
    - Pure no-op performing zero subscriber, formatting, or I/O operations.

    Data Serialization:
    Discards event reference without serializing or inspecting any fields.

    Validation Steps:
    1. Return immediately without touching event.

    Parameters:
    - _event: Ignored TelemetryEvent reference.

    Returns:
    Unit () immediately after discarding the supplied event reference.

    Side Effects:
    Performs zero memory writes, zero allocations, and zero external I/O operations.

    Technical Errors:
    - Infallible no-op.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returns immediately with zero side effects.

    Performance:
    O(1) compiled away under inlining.

    Thread Safety:
    Stateless Copy method safe across all concurrent threads without synchronization.

    Technical Standards:
    Zero-overhead no-op port adapter.

    Generics:
    None.

    Lifetimes:
    None.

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
    #[inline]
    fn emit(&self, _event: &TelemetryEvent) {}

    /*
    Description: Executes the caller-supplied synchronous action closure directly inline
    without allocating memory, acquiring locks, entering tracing spans, or updating any
    thread-local nesting state so domain and application workflows wrapped in
    TelemetryPort::with_span run at full native speed whenever structured telemetry is
    disabled at the composition root.

    Purpose: Implements TelemetryPort::with_span for NoopTelemetry by executing action
    directly inline with zero span allocation, zero locking, and zero thread-local state
    overhead.

    Algorithm:
    Calls action() directly.

    External Operations:
    - Invokes caller closure directly with zero subscriber or I/O calls.

    Data Serialization:
    Ignores span metadata completely without serializing or cloning any fields.

    Validation Steps:
    1. Execute action() exactly once inline.

    Parameters:
    - _span: Ignored SpanContext reference.
    - action: Synchronous closure executed inline.

    Returns:
    Unit () immediately after executing action exactly once inline.

    Side Effects:
    Executes caller closure once with zero adapter-side state mutations.

    Technical Errors:
    - Propagates only caller closure panics unchanged.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: action executed exactly once.

    Performance:
    Direct closure call overhead only.

    Thread Safety:
    Stateless Copy method safe across all concurrent threads without synchronization.

    Technical Standards:
    Zero-overhead inline no-op scoping.

    Generics:
    None.

    Lifetimes:
    None.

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
    #[inline]
    fn with_span(&self, _span: &SpanContext, action: &mut dyn FnMut()) {
        action();
    }
}

/*
Description: FacadeFilterDirectiveState is the private closed state enumeration stored
inside SubscriberOptions so oversized caller filter directive strings exceeding the hard
domain ceiling MAX_ALLOWED_FILTER_BYTES are rejected fail-closed without ever copying or
allocating a megabyte string onto the heap. Tracking Unset, Value(String), and
ExceededHardCeiling explicitly preserves fluent last-set-wins overwrite semantics whenever a
subsequent valid directive is supplied while preserving with_limits ordering independence
for directives within the hard ceiling that still exceed a tighter per-instance budget.

Purpose: Tracks optional subscriber filter directives inside SubscriberOptions across
backend, SDK, and runtime composition roots while blocking heap allocation on untrusted or
hostile directive strings exceeding MAX_ALLOWED_FILTER_BYTES before validation ever runs.
Separating Unset, bounded Value(String), and ExceededHardCeiling explicitly lets fluent
builders honor last-set-wins overwrites when callers replace an invalid filter with a valid
directive while maintaining full order independence with SubscriberOptions::with_limits so
tighter per-instance max_filter_bytes budgets still fail closed cleanly at subscriber
initialization without leaking third-party parser types or allocating megabyte strings.

Error Categories:
- Hard-Ceiling Overflow: ExceededHardCeiling records directives exceeding MAX_ALLOWED_FILTER_BYTES without allocating.
- Per-Instance Budget / Hygiene Failure: Value(String) undergoes per-instance max_filter_bytes and ASCII validation on bootstrap.

Caller Implications:
Callers never inspect FacadeFilterDirectiveState directly; oversized inputs passed to
SubscriberOptions::with_filter_directive trigger zero heap allocations and surface cleanly
as ObservabilityError::InvalidFilterDirective when init_global_tracing or
with_captured_tracing validates the builder.

Business Implications:
Prevents hostile or accidental multi-megabyte filter configuration strings from causing
unnecessary memory spikes during service startup or test setup while preserving clean
last-set-wins configuration overrides and deterministic fail-closed validation across targets.

Recovery Guidance:
Replace oversized or malformed directives via a subsequent valid with_filter_directive call
within configured TelemetryLimits::max_filter_bytes() or omit the directive to use default_level.

Usage Context:
Stored privately inside SubscriberOptions and evaluated exclusively by to_upstream_options
during init_global_tracing and with_captured_tracing bootstrap validation.

Implements:
Clone, Debug, Eq, and PartialEq for internal builder state management.

Entries:
- Unset: no explicit filter directive configured; fallback default_level applies.
- Value(String): bounded candidate directive within MAX_ALLOWED_FILTER_BYTES awaiting per-instance validation.
- ExceededHardCeiling: caller supplied a directive exceeding MAX_ALLOWED_FILTER_BYTES rejected without allocation.

Variants:
- Unset: no explicit directive set.
- Value(String): candidate directive <= MAX_ALLOWED_FILTER_BYTES.
- ExceededHardCeiling: sentinel recording hard-ceiling violation without heap copy.

Entry Data:
Unset and ExceededHardCeiling carry zero payload bytes, while Value(String) owns a single
bounded string guaranteed at most MAX_ALLOWED_FILTER_BYTES bytes long so hostile caller
inputs never trigger unbounded builder heap allocations.

Variant Data:
Unset and ExceededHardCeiling are fieldless unit variants; Value stores one bounded String.

Technical Details:
External Service: None - pure in-memory builder state inside this facade crate.
Client Library: Rust standard library only.
Serialization: Pure in-memory enum; never serialized over wire protocols.
Authentication: None.

Integration Approach:
- Populated by SubscriberOptions::with_filter_directive and evaluated fail-closed in to_upstream_options.

Performance Considerations:
Connection pooling: None.
Timeout: O(1) length check prior to allocation.
Throughput: Zero heap allocations when directive exceeds MAX_ALLOWED_FILTER_BYTES.

Error Handling:
- ExceededHardCeiling maps directly to ObservabilityError::InvalidFilterDirective during bootstrap.

Methods:
- Derived Clone, Debug, Eq, and PartialEq only.

Generics:
None - FacadeFilterDirectiveState declares no generic type parameters.

Lifetimes:
None - owns any bounded Value String directly.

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
#[derive(Clone, Debug, Eq, PartialEq)]
enum FacadeFilterDirectiveState {
    Unset,
    Value(String),
    ExceededHardCeiling,
}

/*
Description: SubscriberOptions is the fluent composition-root configuration builder owned
by this single-owner observability infrastructure facade controlling both process-global
subscriber installation via init_global_tracing and thread-scoped bounded capture via
with_captured_tracing without exposing external hachi_observability::SubscriberOptions or
tracing_subscriber types across workspace boundaries. Callers configure fallback severity,
optional bounded EnvFilter directives, Compact, Full, or opt-in Json output format, display
flags for module targets and OS thread identifiers, and validated TelemetryLimits safety
budgets cleanly while bootstrap helpers enforce fail-closed filter validation without
copying oversized directives and reject unsupported ANSI configuration before touching
process-wide tracing state.

Purpose: Local workspace subscriber configuration builder for init_global_tracing and
with_captured_tracing enforcing fail-closed directive bounds and single-owner isolation.

Implements:
Clone, Debug, Default, Eq, and PartialEq.

Technical Details:
External Service: Host process tracing subscriber configuration translated to hachi-observability.
Client Library: hachi-observability (via to_upstream_options).
Serialization: Pure in-memory configuration struct; validated directives pass as UTF-8 strings.
Authentication: None - configuration builder requires no credentials.

Integration Approach:
- Build via SubscriberOptions::new() and fluent with_* setters at composition roots or tests.
- Pass by reference into init_global_tracing or with_captured_tracing.

Performance Considerations:
Connection pooling: None.
Timeout: Zero runtime blocking.
Throughput: Zero heap allocation for default options and oversized invalid filter directives.

Error Handling:
- Oversized directives (> MAX_ALLOWED_FILTER_BYTES) mark ExceededHardCeiling without copying.
- Per-instance max_filter_bytes, printable ASCII, EnvFilter syntax, and with_ansi(true) fail closed on bootstrap.

Fields:
- default_level (private TelemetryLevel): fallback severity threshold when no directive is set.
- filter_directive (private FacadeFilterDirectiveState): bounded optional EnvFilter directive state.
- format (private TelemetryFormat): selected output formatter (Compact, Full, or opt-in Json).
- with_ansi (private bool): ANSI color escape toggle (must remain false unless ANSI support is built in).
- with_target (private bool): whether Rust module targets are rendered on log lines.
- with_thread_ids (private bool): whether OS thread identifiers are rendered on log lines.
- limits (private TelemetryLimits): validated per-instance filter byte cap and telemetry limits.

Methods:
- new() -> Self
- with_default_level(TelemetryLevel) -> Self
- with_filter_directive(&str) -> Self
- with_format(TelemetryFormat) -> Self
- with_ansi(bool) -> Self
- with_target(bool) -> Self
- with_thread_ids(bool) -> Self
- with_limits(TelemetryLimits) -> Self

Generics:
None - SubscriberOptions declares no generic type parameters.

Lifetimes:
None - SubscriberOptions owns its bounded directive state.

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
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SubscriberOptions {
    default_level: TelemetryLevel,
    filter_directive: FacadeFilterDirectiveState,
    format: TelemetryFormat,
    with_ansi: bool,
    with_target: bool,
    with_thread_ids: bool,
    limits: TelemetryLimits,
}

impl Default for SubscriberOptions {
    /*
    Description: Constructs the shipped safe default SubscriberOptions value configured with
    Info fallback severity, Compact plain-text output format, ANSI terminal escapes disabled,
    Rust module target display enabled, OS thread identifiers disabled, and shipped default
    TelemetryLimits safety budgets ready for immediate fail-closed subscriber bootstrap.

    Purpose: Implements Default for SubscriberOptions returning safe plain-text Compact
    logging defaults ready for immediate fail-closed global or scoped subscriber bootstrap
    at any composition root.

    Algorithm:
    Delegates directly to Self::new().

    External Operations:
    - Pure value construction with zero I/O.

    Data Serialization:
    Constructs a native builder struct in memory without wire or text serialization.

    Validation Steps:
    1. Return Self::new().

    Parameters:
    None.

    Returns:
    Default SubscriberOptions populated with safe plain-text logging defaults.

    Side Effects:
    Initializes a stack builder struct with zero heap allocations or global mutations.

    Technical Errors:
    - Infallible default constructor.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Default options always validate cleanly.

    Performance:
    O(1).

    Thread Safety:
    Pure value constructor producing an owned Send + Sync configuration struct.

    Technical Standards:
    Idiomatic Rust Default delegating to const Self::new().

    Generics:
    None.

    Lifetimes:
    None.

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
    fn default() -> Self {
        Self::new()
    }
}

impl SubscriberOptions {
    /*
    Description: Constructs shipped default SubscriberOptions as a const value configured
    with Info fallback severity, no explicit filter directive, Compact single-line output,
    ANSI escapes disabled, Rust module targets enabled, thread IDs disabled, and shipped
    default TelemetryLimits so composition roots bootstrap clean logs with zero allocations.

    Purpose: Constructs safe default SubscriberOptions with zero heap allocation so services
    and test harnesses bootstrap structured tracing cleanly or customize individual fields via
    fluent builder setters.

    Algorithm:
    Initializes all fields with documented safe defaults.

    External Operations:
    - Pure const struct initialization; zero I/O.

    Data Serialization:
    Constructs a native configuration struct in memory without wire or text serialization.

    Validation Steps:
    1. Populate fields with shipped defaults.

    Parameters:
    None.

    Returns:
    Self populated with safe plain-text logging and TelemetryLimits defaults.

    Side Effects:
    Initializes a stack configuration value with zero heap allocations or global mutations.

    Technical Errors:
    - Infallible const constructor.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returned options pass fail-closed subscriber bootstrap validation.

    Performance:
    O(1) const initialization.

    Thread Safety:
    Pure const constructor returning an owned Send + Sync configuration struct.

    Technical Standards:
    Fluent const builder entry point.

    Generics:
    None.

    Lifetimes:
    None.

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
    #[must_use]
    pub const fn new() -> Self {
        Self {
            default_level: TelemetryLevel::Info,
            filter_directive: FacadeFilterDirectiveState::Unset,
            format: TelemetryFormat::Compact,
            with_ansi: false,
            with_target: true,
            with_thread_ids: false,
            limits: TelemetryLimits::default_limits(),
        }
    }

    /*
    Description: Replaces the fallback local domain TelemetryLevel threshold applied whenever
    no explicit filter_directive string is configured on this SubscriberOptions builder and
    returns the updated builder by value so services and test harnesses tune default minimum
    verbosity cleanly without hand-constructing raw tracing-subscriber EnvFilter directive
    strings.

    Purpose: Configures the fallback TelemetryLevel severity threshold on SubscriberOptions
    so callers adjust minimum log verbosity deterministically without hand-authoring
    EnvFilter directive syntax strings.

    Algorithm:
    Assigns self.default_level = level and returns Self.

    External Operations:
    - Pure value mutation; zero I/O.

    Data Serialization:
    Updates an in-memory severity field without performing wire or text serialization.

    Validation Steps:
    1. Store local domain TelemetryLevel directly.

    Parameters:
    - level: Fallback TelemetryLevel severity threshold.

    Returns:
    Updated Self carrying the caller-supplied fallback severity threshold.

    Side Effects:
    Mutates owned builder value in place with zero heap allocations.

    Technical Errors:
    - Infallible setter.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: default_level updated to level.

    Performance:
    O(1) const update.

    Thread Safety:
    Consumes owned Self by value; no shared mutable state is accessed.

    Technical Standards:
    Const fluent builder setter.

    Generics:
    None.

    Lifetimes:
    None.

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
    #[must_use]
    pub const fn with_default_level(mut self, level: TelemetryLevel) -> Self {
        self.default_level = level;
        self
    }

    /*
    Description: Attaches an explicit EnvFilter directive string (such as "info" or
    "my_service=debug,warn") to this SubscriberOptions builder and returns the updated value
    for fluent chaining. Strict validation against limits.max_filter_bytes(), printable ASCII
    hygiene, and EnvFilter syntax executes fail-closed inside init_global_tracing or
    with_captured_tracing before installing any subscriber.

    Purpose: Sets an explicit EnvFilter directive string on SubscriberOptions that is
    validated fail-closed against TelemetryLimits and printable ASCII rules prior to handing
    any directive text to hachi-observability subscriber initialization.

    Algorithm:
    Clones directive into Some(directive.to_string()) and returns Self.

    External Operations:
    - Pure value mutation; directive parsing occurs later on bootstrap.

    Data Serialization:
    Copies the UTF-8 directive string into owned memory without wire serialization.

    Validation Steps:
    1. Store owned directive String for fail-closed validation during bootstrap.

    Parameters:
    - directive: Candidate EnvFilter directive string slice.

    Returns:
    Updated Self storing the candidate filter directive string for bootstrap validation.

    Side Effects:
    Allocates owned String copy of directive on the heap.

    Technical Errors:
    - Infallible setter; malformed directives fail closed at init_global_tracing or with_captured_tracing.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: filter_directive holds Some(directive).

    Performance:
    O(directive.len()).

    Thread Safety:
    Consumes owned Self by value; no shared mutable state is accessed.

    Technical Standards:
    Fluent builder setter deferring validation to fail-closed bootstrap boundary.

    Generics:
    None.

    Lifetimes:
    Borrows directive only during String copy.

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
    #[must_use]
    pub fn with_filter_directive(mut self, directive: &str) -> Self {
        if directive.len() > MAX_ALLOWED_FILTER_BYTES {
            self.filter_directive = FacadeFilterDirectiveState::ExceededHardCeiling;
        } else {
            self.filter_directive = FacadeFilterDirectiveState::Value(directive.to_string());
        }
        self
    }

    /*
    Description: Selects the structured tracing-subscriber output format rendered for emitted
    log and span records (Compact single-line text, Full multi-field text, or opt-in
    feature-gated Json records when the json feature is enabled on this owning crate edge)
    and returns the updated SubscriberOptions builder by value for fluent composition-root
    configuration.

    Purpose: Configures the structured output format rendered by the tracing subscriber so
    services choose Compact or Full plain text by default or opt-in JSON logs when the json
    feature is enabled on this owning crate.

    Algorithm:
    Assigns self.format = format and returns Self.

    External Operations:
    - Pure value mutation; zero I/O.

    Data Serialization:
    Selects formatter mode applied during subscriber initialization.

    Validation Steps:
    1. Store TelemetryFormat directly.

    Parameters:
    - format: Selected TelemetryFormat renderer.

    Returns:
    Updated Self carrying the selected TelemetryFormat output renderer.

    Side Effects:
    Mutates owned builder value in place with zero heap allocations.

    Technical Errors:
    - Infallible setter.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: format updated to format.

    Performance:
    O(1) const update.

    Thread Safety:
    Consumes owned Self by value; no shared mutable state is accessed.

    Technical Standards:
    Const fluent builder setter.

    Generics:
    None.

    Lifetimes:
    None.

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
    #[must_use]
    pub const fn with_format(mut self, format: TelemetryFormat) -> Self {
        self.format = format;
        self
    }

    /*
    Description: Enables or disables ANSI terminal escape codes on formatted tracing
    subscriber output lines and returns the updated SubscriberOptions builder by value.
    Leaving ANSI disabled by default ensures log collectors, container files, and automated
    scoped test captures receive clean plain UTF-8 without control-code clutter.

    Purpose: Configures ANSI color escape output on SubscriberOptions so operators enable
    terminal colors interactively while keeping production log collectors and captured test
    output free of escape-sequence noise.

    Algorithm:
    Assigns self.with_ansi = enabled and returns Self.

    External Operations:
    - Pure value mutation; zero I/O.

    Data Serialization:
    Controls ANSI escape emission in subscriber formatter.

    Validation Steps:
    1. Store boolean flag directly.

    Parameters:
    - enabled: True to emit ANSI escapes, false for plain text.

    Returns:
    Updated Self carrying the updated ANSI escape preference flag.

    Side Effects:
    Mutates owned builder value in place with zero heap allocations.

    Technical Errors:
    - Infallible setter.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: with_ansi updated to enabled.

    Performance:
    O(1) const update.

    Thread Safety:
    Consumes owned Self by value; no shared mutable state is accessed.

    Technical Standards:
    Const fluent builder setter.

    Generics:
    None.

    Lifetimes:
    None.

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
    #[must_use]
    pub const fn with_ansi(mut self, enabled: bool) -> Self {
        self.with_ansi = enabled;
        self
    }

    /*
    Description: Enables or disables rendering of the Rust module target label on each
    formatted tracing subscriber log line and returns the updated SubscriberOptions builder
    by value so production deployments retain subsystem provenance while CLI tools can omit
    verbose target prefixes cleanly.

    Purpose: Configures whether Rust module target labels appear on formatted subscriber
    records so composition roots retain subsystem attribution in production logs or omit
    target prefixes in compact CLI output.

    Algorithm:
    Assigns self.with_target = enabled and returns Self.

    External Operations:
    - Pure value mutation; zero I/O.

    Data Serialization:
    Controls target field rendering in subscriber formatter.

    Validation Steps:
    1. Store boolean flag directly.

    Parameters:
    - enabled: True to include Rust module targets on formatted lines.

    Returns:
    Updated Self carrying the updated module target display preference.

    Side Effects:
    Mutates owned builder value in place with zero heap allocations.

    Technical Errors:
    - Infallible setter.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: with_target updated to enabled.

    Performance:
    O(1) const update.

    Thread Safety:
    Consumes owned Self by value; no shared mutable state is accessed.

    Technical Standards:
    Const fluent builder setter.

    Generics:
    None.

    Lifetimes:
    None.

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
    #[must_use]
    pub const fn with_target(mut self, enabled: bool) -> Self {
        self.with_target = enabled;
        self
    }

    /*
    Description: Enables or disables rendering of OS thread identifiers on each formatted
    tracing subscriber log line and returns the updated SubscriberOptions builder by value
    so multi-threaded backend services, SDK runtimes, and concurrent worker pools can
    disambiguate interleaved structured event streams cleanly during production incident
    diagnosis and troubleshooting.

    Purpose: Configures OS thread identifier rendering on SubscriberOptions so concurrent
    backend services and runtime worker pools correlate interleaved log lines cleanly during
    incident investigation.

    Algorithm:
    Assigns self.with_thread_ids = enabled and returns Self.

    External Operations:
    - Pure value mutation; zero I/O.

    Data Serialization:
    Controls thread ID rendering in subscriber formatter.

    Validation Steps:
    1. Store boolean flag directly.

    Parameters:
    - enabled: True to include OS thread IDs on formatted lines.

    Returns:
    Updated Self carrying the updated OS thread identifier display preference.

    Side Effects:
    Mutates owned builder value in place with zero heap allocations.

    Technical Errors:
    - Infallible setter.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: None.
    - Post: with_thread_ids updated to enabled.

    Performance:
    O(1) const update.

    Thread Safety:
    Consumes owned Self by value; no shared mutable state is accessed.

    Technical Standards:
    Const fluent builder setter.

    Generics:
    None.

    Lifetimes:
    None.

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
    #[must_use]
    pub const fn with_thread_ids(mut self, enabled: bool) -> Self {
        self.with_thread_ids = enabled;
        self
    }

    /*
    Description: Attaches a validated local domain TelemetryLimits safety budget onto this
    SubscriberOptions builder and returns the updated builder by value so global and scoped
    subscriber bootstrap enforce caller-tightened max_filter_bytes caps fail-closed before
    handing any caller-supplied filter directive text to pinned hachi-observability for
    EnvFilter parsing and subscriber registration.

    Purpose: Configures custom validated TelemetryLimits on SubscriberOptions so
    init_global_tracing and with_captured_tracing enforce caller-tightened
    max_filter_bytes caps fail-closed prior to parsing directives.

    Algorithm:
    Assigns self.limits = limits and returns Self.

    External Operations:
    - Pure value mutation; zero I/O.

    Data Serialization:
    Stores validated usize limit fields in memory without wire or text serialization.

    Validation Steps:
    1. Store validated TelemetryLimits directly.

    Parameters:
    - limits: Validated local domain TelemetryLimits.

    Returns:
    Updated Self carrying the caller-supplied validated TelemetryLimits budget.

    Side Effects:
    Mutates owned builder value in place with zero heap allocations.

    Technical Errors:
    - Infallible setter.

    Domain Errors:
    None.

    Retry Handling:
    None.

    Pre/Post Conditions:
    - Pre: Caller provides validated TelemetryLimits.
    - Post: limits updated to limits.

    Performance:
    O(1) const update.

    Thread Safety:
    Consumes owned Self by value; no shared mutable state is accessed.

    Technical Standards:
    Const fluent builder setter.

    Generics:
    None.

    Lifetimes:
    None.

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
    #[must_use]
    pub const fn with_limits(mut self, limits: TelemetryLimits) -> Self {
        self.limits = limits;
        self
    }
}

/*
Purpose: Installs the process-wide global tracing subscriber fail-closed from validated
local SubscriberOptions via single-owner hachi-observability without panicking on duplicate
initialization or leaking third-party tracing-subscriber error types across workspace layers,
giving backend, SDK, and runtime entry points deterministic structured logging startup
validation and clean domain error propagation.

Usage Context:
Invoked once during application, SDK runtime, or service binary bootstrap at the composition
root before wiring TracingTelemetry into domain and application handlers.

Transformation Logic:
1. Convert local SubscriberOptions into pinned UpstreamSubscriberOptions via to_upstream_options while preserving fallback level, filter directive, format, display flags, and validated TelemetryLimits.
2. Invoke hachi_observability::init_global_tracing(&upstream) to validate and register the global dispatcher once.
3. Translate any UpstreamError into local domain ObservabilityError via map_error.

Parameters:
- options: Borrowed SubscriberOptions specifying fallback level, optional filter directive, format, and limits.

Return Value:
Returns Ok(()) when the process-wide global tracing subscriber is registered cleanly, or
Err(ObservabilityError) classifying invalid filter directives, duplicate initialization, or
subscriber setup failure without panicking.

Side Effects:
Registers the process-wide global tracing subscriber once per OS process; subsequent calls
leave the existing subscriber intact and return ObservabilityError::SubscriberAlreadyInitialized.

Error Handling:
Validates filter byte bounds, printable ASCII hygiene, and EnvFilter syntax fail-closed,
mapping invalid directives to ObservabilityError::InvalidFilterDirective, duplicate global
registration to ObservabilityError::SubscriberAlreadyInitialized, and underlying installation
failures to ObservabilityError::SubscriberInitFailed without panicking.

Panics:
Never panics; all directive validation and duplicate global subscriber registration failures
return typed domain ObservabilityError values.

Thread Safety:
Safe to invoke from any startup thread because process-wide tracing dispatcher registration
uses internal synchronization inside tracing::subscriber::set_global_default.

Generics:
None - init_global_tracing declares no generic type parameters.

Lifetimes:
Borrows options only for the duration of subscriber initialization.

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
pub fn init_global_tracing(options: &SubscriberOptions) -> Result<(), ObservabilityError> {
    let upstream = to_upstream_options(options)?;
    upstream_init_global_tracing(&upstream).map_err(map_error)
}

/*
Purpose: Executes caller action under a thread-scoped tracing subscriber configured from
validated local SubscriberOptions via pinned hachi-observability, returning up to 64 KiB of
bounded formatted Compact, Full, or opt-in Json output without mutating global process
subscriber state so parallel unit and integration tests verify real log output safely.

Usage Context:
Invoked in unit and integration tests or scoped diagnostics requiring real formatted log
output assertions safely across parallel test threads without installing a global subscriber.

Transformation Logic:
1. Convert local SubscriberOptions into pinned UpstreamSubscriberOptions via to_upstream_options preserving severity, optional filter directive, output format, display flags, and validated TelemetryLimits.
2. Execute action under hachi_observability::with_captured_tracing(&upstream, action) with a 64 KiB bounded capture writer.
3. Translate any UpstreamError into local domain ObservabilityError via map_error.

Parameters:
- options: Borrowed SubscriberOptions configuring severity filter, format, display flags, and limits.
- action: Closure executed once while the thread-scoped tracing dispatcher is active.

Return Value:
Returns Ok(String) containing at most 64 KiB of bounded formatted UTF-8 output emitted during
action, or Err(ObservabilityError::InvalidFilterDirective) when filter validation or parsing
fails before executing action.

Side Effects:
Temporarily installs a thread-scoped tracing dispatcher on the calling OS thread for the
duration of action and restores the previous thread dispatcher cleanly upon exit or unwind.

Error Handling:
Validates filter length, printable ASCII hygiene, and EnvFilter syntax fail-closed, returning
ObservabilityError::InvalidFilterDirective on failure and saturating capture cleanly at 64 KiB.

Panics:
Never panics inside subscriber setup or bounded capture; propagates only panics originating
from the caller's action closure while restoring the calling thread's dispatcher cleanly.

Thread Safety:
Scoped strictly to the calling OS thread so parallel test threads run independent scoped
captures concurrently without mutating global subscriber state.

Generics:
- F: FnOnce() closure executed under the thread-scoped tracing subscriber.

Lifetimes:
Borrows options only during scoped subscriber construction.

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
pub fn with_captured_tracing<F>(
    options: &SubscriberOptions,
    action: F,
) -> Result<String, ObservabilityError>
where
    F: FnOnce(),
{
    let upstream = to_upstream_options(options)?;
    upstream_with_captured_tracing(&upstream, action).map_err(map_error)
}

/*
Purpose: Estimates the occupied-record byte footprint of one retained span name string in
RecordingTelemetry by summing std::mem::size_of::<String>() and name.len() saturatingly
(excluding allocator metadata and spare ring capacity) so span-name retention enforces the
exact same shared TelemetryLimits::max_recorded_bytes() ceiling as queued TelemetryEvent
records without allocating heap memory or risking usize arithmetic overflow.

Usage Context:
Private accounting helper invoked by RecordingTelemetry::emit and
RecordingTelemetry::with_span whenever span names enter or are evicted from the bounded
FIFO ring buffer inside this single-owner observability infrastructure facade.

Transformation Logic:
Computes the occupied-record byte estimate by reading the compile-time stack size
std::mem::size_of::<String>() and adding the borrowed UTF-8 slice length name.len() via
const saturating_add so queued span names account deterministically for both their owned
String header words and heap buffer bytes without including allocator metadata or spare
VecDeque ring capacity.

Parameters:
- name: Borrowed validated span name string slice whose occupied-record byte size is estimated.

Return Value:
Returns the saturating usize occupied-record byte estimate for storing name as an owned
String inside RecordingTelemetry::state.span_names (excluding allocator metadata and spare
ring capacity).

Side Effects:
Pure const computation performing zero heap allocations, zero memory writes, zero locks,
and zero I/O.

Error Handling:
Infallible pure const saturating arithmetic over usize values with zero fallible branches,
zero runtime error conditions, and zero overflow risk; even extreme slice lengths saturate
cleanly at usize::MAX without wrapping, aborting, or returning an error type across any
supported target architecture.

Panics:
Never panics; saturating_add prevents arithmetic overflow across all architectures.

Thread Safety:
Pure stateless const function borrowing only an immutable &str slice; safely callable
concurrently from any thread without synchronization.

Generics:
None - span_name_estimated_bytes declares no generic type parameters.

Lifetimes:
Borrows name only for the duration of reading name.len().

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
const fn span_name_estimated_bytes(name: &str) -> usize {
    std::mem::size_of::<String>().saturating_add(name.len())
}

/*
Purpose: Translates local domain TelemetryLevel values deterministically 1-to-1 into pinned
hachi_observability::TelemetryLevel values as a zero-overhead const mapping so the
single-owner observability infrastructure facade delegates severity interest checks, event
emission, span dispatch, and subscriber options cleanly without leaking foreign severity
enums across workspace layers.

Usage Context:
Private helper called by TracingTelemetry, NoopTelemetry, SubscriberOptions conversion, and
lossless event and span translators inside this facade module.

Transformation Logic:
Performs an exhaustive compile-time 1-to-1 const match mapping local domain TelemetryLevel
variants Trace, Debug, Info, Warn, and Error directly onto their identical
UpstreamTelemetryLevel counterparts in registers without branches or allocations.

Parameters:
- level: Local domain TelemetryLevel severity variant to translate.

Return Value:
Returns the exact corresponding UpstreamTelemetryLevel Copy variant preserving the total
severity ordering Trace < Debug < Info < Warn < Error with zero heap allocations.

Side Effects:
Pure const value transformation producing zero memory writes, zero allocations, and zero I/O.

Error Handling:
Infallible pure const value mapping across exhaustive closed enum variants; every possible
local TelemetryLevel variant maps uniquely to its matching upstream severity with zero
failure paths.

Panics:
Never panics; exhaustive compile-time match covers all five TelemetryLevel variants.

Thread Safety:
Pure stateless const function operating exclusively on Copy values; trivially safe across
all concurrent threads without synchronization.

Generics:
None - map_level declares no generic type parameters.

Lifetimes:
None - operates strictly on Copy enum values.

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
const fn map_level(level: TelemetryLevel) -> UpstreamTelemetryLevel {
    match level {
        TelemetryLevel::Trace => UpstreamTelemetryLevel::Trace,
        TelemetryLevel::Debug => UpstreamTelemetryLevel::Debug,
        TelemetryLevel::Info => UpstreamTelemetryLevel::Info,
        TelemetryLevel::Warn => UpstreamTelemetryLevel::Warn,
        TelemetryLevel::Error => UpstreamTelemetryLevel::Error,
    }
}

/*
Purpose: Translates pinned hachi_observability::ObservabilityError variants cleanly 1-to-1
into this workspace's local domain ObservabilityError enum as a zero-overhead const helper
so no external crate error type ever escapes the single-owner observability infrastructure
facade into composition roots, application services, or test suites across workspace targets.

Usage Context:
Private error-boundary helper used by init_global_tracing and with_captured_tracing to
translate upstream subscriber bootstrap errors into local domain ObservabilityError values.

Transformation Logic:
Performs an exhaustive compile-time const match mapping all seven UpstreamError variants
directly onto their exact local domain ObservabilityError counterparts without lossy
catch-all arms, string allocations, or diagnostic truncation.

Parameters:
- err: Upstream hachi_observability::ObservabilityError value returned by bootstrap helpers.

Return Value:
Returns the exact matching local domain ObservabilityError Copy enum variant preserving full
failure classification for callers and composition-root error mappers with zero allocations.

Side Effects:
Pure const value transformation producing zero memory writes, zero allocations, and zero I/O.

Error Handling:
Infallible pure const variant mapper covering all seven closed UpstreamError variants
exhaustively at compile time, preserving exact failure classification without introducing
any new runtime error conditions.

Panics:
Never panics; exhaustive compile-time match covers every variant of UpstreamError.

Thread Safety:
Pure stateless const function operating exclusively on Copy enum values; safely callable
concurrently from any thread without synchronization.

Generics:
None - map_error declares no generic type parameters.

Lifetimes:
None - operates strictly on Copy enum values.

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
const fn map_error(err: UpstreamError) -> ObservabilityError {
    match err {
        UpstreamError::InvalidSpanName => ObservabilityError::InvalidSpanName,
        UpstreamError::InvalidAttributeKey => ObservabilityError::InvalidAttributeKey,
        UpstreamError::InvalidCorrelationId => ObservabilityError::InvalidCorrelationId,
        UpstreamError::InvalidLimitConfig => ObservabilityError::InvalidLimitConfig,
        UpstreamError::InvalidFilterDirective => ObservabilityError::InvalidFilterDirective,
        UpstreamError::SubscriberAlreadyInitialized => {
            ObservabilityError::SubscriberAlreadyInitialized
        }
        UpstreamError::SubscriberInitFailed => ObservabilityError::SubscriberInitFailed,
        UpstreamError::UnsupportedConfiguration => ObservabilityError::UnsupportedConfiguration,
    }
}

/*
Purpose: Converts validated local domain TelemetryLimits fields cleanly into pinned
hachi_observability::TelemetryLimits so upstream live tracing adapters and subscriber filter
validators enforce the caller's exact per-instance attribute, key, value, message, span
name, nesting depth, correlation ID, recording capacity, and filter directive budgets without
coupling domain code upward.

Usage Context:
Private translation helper invoked by TracingTelemetry::with_limits and to_upstream_options
when forwarding validated caller limits into hachi-observability.

Transformation Logic:
Starts from UpstreamTelemetryLimits::default_limits() and chains all nine validated with_*
setters for attributes, keys, values, messages, span names, depth, correlation IDs, recording
capacity, and filter bytes.

Parameters:
- limits: Validated local domain TelemetryLimits value to translate.

Return Value:
Returns an UpstreamTelemetryLimits value carrying every validated limit field from limits so
upstream adapters enforce the caller's exact safety budget without heap allocation.

Side Effects:
Pure stack-value computation performing zero heap allocations, zero locking, and zero I/O.

Error Handling:
Local TelemetryLimits already satisfies identical hard safety ceilings; falls back cleanly to
UpstreamTelemetryLimits::default_limits() instead of panicking if ceilings ever diverged.

Panics:
Never panics; handles any theoretical mismatch via unwrap_or_else fallback to shipped defaults.

Thread Safety:
Pure stateless stack-value helper operating exclusively on Copy structs; safely callable
concurrently from any thread without synchronization.

Generics:
None - map_limits declares no generic type parameters.

Lifetimes:
None - operates strictly on Copy TelemetryLimits structs.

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
fn map_limits(limits: TelemetryLimits) -> UpstreamTelemetryLimits {
    UpstreamTelemetryLimits::default_limits()
        .with_max_attributes_per_record(limits.max_attributes_per_record())
        .and_then(|l| l.with_max_key_bytes(limits.max_key_bytes()))
        .and_then(|l| l.with_max_value_bytes(limits.max_value_bytes()))
        .and_then(|l| l.with_max_message_bytes(limits.max_message_bytes()))
        .and_then(|l| l.with_max_span_name_bytes(limits.max_span_name_bytes()))
        .and_then(|l| l.with_max_span_depth(limits.max_span_depth()))
        .and_then(|l| l.with_max_correlation_id_bytes(limits.max_correlation_id_bytes()))
        .and_then(|l| l.with_max_recorded_events(limits.max_recorded_events()))
        .and_then(|l| l.with_max_recorded_bytes(limits.max_recorded_bytes()))
        .and_then(|l| l.with_max_filter_bytes(limits.max_filter_bytes()))
        .unwrap_or_else(|_| UpstreamTelemetryLimits::default_limits())
}

/*
Purpose: Validates local SubscriberOptions fail-closed before performing any heap allocation
and translates valid configurations into pinned hachi_observability::SubscriberOptions
preserving fallback severity, optional bounded EnvFilter directive text, TelemetryFormat
renderer selection, module target and thread-ID display flags, and validated
TelemetryLimits safety budgets so subscriber bootstrap delegates cleanly behind this
single-owner infrastructure facade without leaking external builder types across backend,
SDK, or runtime workspace layers.

Usage Context:
Private helper called by init_global_tracing and with_captured_tracing immediately prior to
invoking hachi-observability subscriber initialization functions.

Transformation Logic:
1. Reject options.with_ansi == true immediately with UnsupportedConfiguration.
2. Validate filter_directive against ExceededHardCeiling, limits.max_filter_bytes(), non-empty,
   and printable ASCII BEFORE allocating UpstreamSubscriberOptions.
3. Construct UpstreamSubscriberOptions populated with mapped fields and validated directive.

Parameters:
- options: Borrowed local SubscriberOptions configuration to validate and translate.

Return Value:
Returns Ok(UpstreamSubscriberOptions) preserving every valid display flag, format choice,
TelemetryLimits budget, and optional filter directive, or Err(ObservabilityError) before any
heap allocation when ANSI or filter validation fails.

Side Effects:
Allocates a bounded String copy strictly after validation succeeds; performs zero I/O or
allocations on validation errors.

Error Handling:
Fails closed prior to allocating upstream configuration objects by returning
ObservabilityError::UnsupportedConfiguration whenever options.with_ansi is enabled in a build
without ANSI support and returning ObservabilityError::InvalidFilterDirective whenever the
directive exceeded hard ceilings, per-instance max_filter_bytes, or printable ASCII rules.

Panics:
Never panics; every invalid configuration path returns a typed domain ObservabilityError.

Thread Safety:
Pure stateless translation function borrowing an immutable SubscriberOptions reference; safely
callable concurrently from any thread without shared mutable state.

Generics:
None - to_upstream_options declares no generic type parameters.

Lifetimes:
Borrows options only for the duration of validating and constructing UpstreamSubscriberOptions.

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
fn to_upstream_options(
    options: &SubscriberOptions,
) -> Result<UpstreamSubscriberOptions, ObservabilityError> {
    if options.with_ansi {
        return Err(ObservabilityError::UnsupportedConfiguration);
    }
    let validated_directive = match &options.filter_directive {
        FacadeFilterDirectiveState::Unset => None,
        FacadeFilterDirectiveState::ExceededHardCeiling => {
            return Err(ObservabilityError::InvalidFilterDirective);
        }
        FacadeFilterDirectiveState::Value(directive) => {
            if directive.is_empty()
                || directive.len() > options.limits.max_filter_bytes()
                || directive.trim().is_empty()
                || !directive.bytes().all(|b| (0x20..=0x7E).contains(&b))
            {
                return Err(ObservabilityError::InvalidFilterDirective);
            }
            Some(directive.as_str())
        }
    };
    let mut upstream = UpstreamSubscriberOptions::new()
        .with_default_level(map_level(options.default_level))
        .with_format(options.format)
        .with_ansi(false)
        .with_target(options.with_target)
        .with_thread_ids(options.with_thread_ids)
        .with_limits(map_limits(options.limits));
    if let Some(directive) = validated_directive {
        upstream = upstream.with_filter_directive(directive);
    }
    Ok(upstream)
}

/*
Purpose: Projects a single already-validated, control-character-sanitized, and automatically
sensitive-key-redacted local domain TelemetryAttribute by reference into a zero-allocation
Copy hachi_observability::BorrowedAttribute so TracingTelemetry::emit and
TracingTelemetry::with_span forward attributes lazily into pinned upstream borrowed tracing
adapters with zero String clones, zero Vec copies, zero synthetic dropped-attribute replay
caps, and exact dropped-attribute preservation across backend, SDK, and runtime targets.

Usage Context:
Private zero-copy projection helper passed to Iterator::map inside TracingTelemetry::emit
and lazily inside TracingTelemetry::with_span strictly after severity and span-depth gates pass.

Transformation Logic:
Borrows the validated attribute key slice directly via attr.key() without copying and
exhaustively matches attr.value() across Text, Int, Uint, Bool, and Redacted into the exact
corresponding Copy UpstreamBorrowedAttributeValue variant so redacted keys stay
UpstreamBorrowedAttributeValue::Redacted with zero secret exposure or heap allocation.

Parameters:
- attr: Borrowed validated local domain TelemetryAttribute to project without allocation.

Return Value:
Returns a Copy UpstreamBorrowedAttribute referencing attr's key and scalar or borrowed text
value directly with zero heap allocations or secret exposure.

Side Effects:
Pure zero-allocation stack projection performing zero heap writes, locks, or I/O.

Error Handling:
Infallible exhaustive match over all five closed AttributeValue variants preserving exact
key borrows, numeric scalars, booleans, text slices, and redacted placeholders with zero
fallible branches, zero runtime error conditions, and zero precision loss.

Panics:
Never panics; operates strictly on borrowed slices and primitive Copy scalars.

Thread Safety:
Pure stateless projection reading only an immutable TelemetryAttribute reference; safely
callable concurrently from any thread without synchronization.

Generics:
None - map_borrowed_attribute declares no generic type parameters.

Lifetimes:
Ties the returned UpstreamBorrowedAttribute lifetime directly to the borrowed TelemetryAttribute.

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
fn map_borrowed_attribute(attr: &TelemetryAttribute) -> UpstreamBorrowedAttribute<'_> {
    let value = match attr.value() {
        AttributeValue::Text(s) => UpstreamBorrowedAttributeValue::Text(s.as_str()),
        AttributeValue::Int(v) => UpstreamBorrowedAttributeValue::Int(*v),
        AttributeValue::Uint(v) => UpstreamBorrowedAttributeValue::Uint(*v),
        AttributeValue::Bool(v) => UpstreamBorrowedAttributeValue::Bool(*v),
        AttributeValue::Redacted => UpstreamBorrowedAttributeValue::Redacted,
    };
    UpstreamBorrowedAttribute {
        key: attr.key(),
        value,
    }
}
