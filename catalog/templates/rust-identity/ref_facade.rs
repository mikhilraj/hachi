//! Purpose: Implements thin single-owner infrastructure identity facades wrapping the pinned
//! external hachi-identity factories and bridging them cleanly to this workspace's own
//! domain IdFactory (or shared_kernel_domain::IdFactory) without leaking external crates.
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

use hachi_identity::{
    SequenceIdFactory as UpstreamSequenceIdFactory, UlidIdFactory as UpstreamUlidIdFactory,
    UuidIdFactory as UpstreamUuidIdFactory, UuidV4IdFactory as UpstreamUuidV4IdFactory,
};
use {{domain_crate}}::IdFactory;

/*
Description: UuidIdFactory is the thin single-owner RFC 9562 UUIDv7 infrastructure facade
wrapping the pinned external hachi_identity::UuidIdFactory and implementing this
workspace's local domain IdFactory (or shared_kernel_domain::IdFactory) trait cleanly.
Centralizing the sole external hachi-identity import strictly inside this owning
infrastructure crate preserves Hachi's single-owner dependency firewall across backend,
SDK, and runtime targets, keeps uuid completely out of domain and application crates,
delivers monotonic sub-millisecond RFC 9562 UUIDv7 generation backed by OS CSPRNG entropy,
and compiles down to zero-overhead inline forwarding with zero heap allocations in release builds.

Purpose: Live RFC 9562 UUIDv7 single-owner facade delegating time-ordered 128-bit ID
generation to hachi_identity::UuidIdFactory and exposing it through this workspace's
domain IdFactory trait at the infrastructure boundary.

Implements:
IdFactory (workspace domain identity port trait) along with Debug and Default.

Technical Details:
External Service: Host OS CSPRNG and UTC wall clock accessed via pinned hachi-identity.
Client Library: hachi-identity (encapsulating uuid v4/v7 strictly behind its own owner crate).
Serialization: Returns raw big-endian [u8; 16] RFC 9562 UUIDv7 payloads without allocation.
Authentication: None - host entropy and wall-clock reads require no credentials.

Integration Approach:
- Own the sole workspace dependency edge on hachi-identity inside this shared infrastructure crate.
- Delegate new_id() via #[inline] forwarding to hachi_identity::UuidIdFactory::mint_v7.

Performance Considerations:
Connection pooling: None - lightweight synchronized in-memory v7 context with no open handles.
Timeout: Bounded by the host OS CSPRNG and wall-clock calls performed synchronously in-process.
Throughput: Allocation-free monotonic RFC 9562 UUIDv7 generation across concurrent threads.

Error Handling:
- IdFactory::new_id returns [u8; 16] directly; supported UTC wall-clock interval is [1..=2^48 - 1] milliseconds (pre-epoch, epoch-zero, >= 2^48 ms, adjusted-timestamp overflow, and OS CSPRNG failure in uuid/getrandom panic fail-closed), monotonicity holds strictly in one instance's mutex serialization order, uniqueness across independent instances is probabilistic, and uuid::ContextV7 reseeding may invoke OS CSPRNG under the mutex while trailing random bits run outside it.

Fields:
- inner: private hachi_identity::UuidIdFactory monotonic UUIDv7 generator instance.

Methods:
- new() -> Self: constructs a live monotonic RFC 9562 UUIDv7 single-owner facade.
- new_id(&self) -> [u8; 16]: mints a fresh 128-bit UUIDv7 payload via IdFactory.

Generics:
None - UuidIdFactory declares no generic type parameters.

Lifetimes:
None - UuidIdFactory owns its inner generator with no lifetime parameters.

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
pub struct UuidIdFactory {
    inner: UpstreamUuidIdFactory,
}

impl UuidIdFactory {
    /*
    Description: Constructs a live monotonic RFC 9562 UUIDv7 single-owner facade wrapping
    hachi_identity::UuidIdFactory without allocating heap memory, opening handles, or
    invoking host entropy during construction. Marking this constructor const and inline
    lets composition roots across backend, SDK, and runtime targets wire IdFactory cleanly.

    Purpose: Constructs a live RFC 9562 UUIDv7 single-owner facade delegating ID generation
    to hachi_identity::UuidIdFactory so composition roots mint time-ordered 128-bit IDs
    without importing external identifier crates directly.

    Algorithm:
    Straightforward implementation initializing Self with inner = UpstreamUuidIdFactory::new().

    External Operations:
    - Pure in-memory const construction; performs zero OS CSPRNG or clock reads.

    Data Serialization:
    Constructs a native facade handle in memory without wire or text serialization.

    Validation Steps:
    1. Initialize the private hachi_identity::UuidIdFactory inner generator directly.

    Parameters:
    None - this constructor takes no explicit arguments.

    Returns:
    Self representing the constructed live RFC 9562 UUIDv7 single-owner facade.

    Side Effects:
    Pure const initialization producing zero heap allocations or OS calls.

    Technical Errors:
    - Infallible const constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returns a valid UuidIdFactory ready to serve concurrent IdFactory::new_id calls.

    Performance:
    O(1) zero-cost const construction with zero allocations.

    Thread Safety:
    Internally synchronized; safe to construct and share concurrently across threads.

    Technical Standards:
    Uses Rust const fn, #[must_use], and #[inline] behind a single-owner facade.

    Generics:
    None - new declares no generic type parameters.

    Lifetimes:
    None - new introduces no lifetime parameters.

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
            inner: UpstreamUuidIdFactory::new(),
        }
    }
}

impl IdFactory for UuidIdFactory {
    /*
    Description: Mints a fresh time-ordered, sub-millisecond monotonic RFC 9562 UUIDv7
    128-bit identifier payload by forwarding inline to hachi_identity::UuidIdFactory::mint_v7
    while keeping external uuid types and OS entropy details strictly isolated behind this
    single-owner infrastructure facade so domain and application crates receive raw [u8; 16]
    bytes with zero heap allocations.

    Purpose: Implements the workspace IdFactory contract for live RFC 9562 UUIDv7 minting
    so domain factories and application handlers construct globally unique identifiers
    without coupling to external identifier crates.

    Algorithm:
    Single inline delegation calling self.inner.mint_v7() and returning raw [u8; 16] bytes.

    External Operations:
    - Reads host UTC wall time and OS CSPRNG entropy via pinned hachi-identity.

    Data Serialization:
    Returns a raw big-endian 16-byte array without text formatting or heap allocation.

    Validation Steps:
    1. Delegate to inner.mint_v7() which guarantees RFC 9562 version 7 and variant 10 bits.

    Parameters:
    None - takes only the shared receiver reference (&self).

    Returns:
    [u8; 16] holding a fresh RFC 9562 UUIDv7 byte array.

    Side Effects:
    Reads host UTC wall time, advances monotonic sub-ms state, and consumes OS CSPRNG entropy.

    Technical Errors:
    - Trait signature returns [u8; 16] directly; pre-epoch clocks clamp to epoch zero, and OS CSPRNG failure in uuid/getrandom panics fail-closed.

    Domain Errors:
    None - IdFactory::new_id returns [u8; 16] directly without a domain Result wrapper.

    Retry Handling:
    None - infallible local minting requires no retries.

    Pre/Post Conditions:
    - Pre: Receiver holds an initialized UuidIdFactory facade.
    - Post: Returned 16-byte array has RFC 9562 version 7 and variant bits set.

    Performance:
    O(1) inline forwarding with zero heap allocations.

    Thread Safety:
    Synchronized via inner Mutex<ContextV7>; safe concurrently across threads.

    Technical Standards:
    Zero-overhead #[inline] delegation behind Hachi's single-owner firewall.

    Generics:
    None - new_id declares no generic type parameters.

    Lifetimes:
    None - uses only the elided &self receiver lifetime.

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
    fn new_id(&self) -> [u8; 16] {
        self.inner.mint_v7()
    }
}

/*
Description: UuidV4IdFactory is the thin single-owner RFC 9562 UUIDv4 infrastructure facade
wrapping the pinned external hachi_identity::UuidV4IdFactory and implementing this
workspace's local domain IdFactory (or shared_kernel_domain::IdFactory) trait whenever
callers explicitly require purely random non-timestamped 128-bit identifiers. Centralizing
the sole external hachi-identity dependency strictly inside this owning infrastructure
crate preserves Hachi's single-owner firewall across backend, SDK, and runtime targets,
keeps uuid out of domain and application crates, draws 122 bits of host OS CSPRNG entropy,
and compiles to zero-overhead inline forwarding with zero heap allocations.

Purpose: Live RFC 9562 UUIDv4 single-owner facade delegating random 128-bit ID generation
to hachi_identity::UuidV4IdFactory behind this workspace's domain IdFactory boundary.

Implements:
IdFactory (workspace domain identity port trait) along with Clone, Copy, Debug, and Default.

Technical Details:
External Service: Host OS CSPRNG entropy accessed via pinned hachi-identity.
Client Library: hachi-identity (encapsulating uuid v4 strictly behind its own owner crate).
Serialization: Returns raw [u8; 16] RFC 9562 UUIDv4 bytes with 122 bits of CSPRNG entropy.
Authentication: None - host entropy reads require no credentials.

Integration Approach:
- Delegate new_id() via #[inline] forwarding to hachi_identity::UuidV4IdFactory::mint_v4.

Performance Considerations:
Connection pooling: None - zero-sized stateless facade with zero open handles.
Timeout: Bounded by the host OS CSPRNG call performed synchronously in-process.
Throughput: Lock-free and allocation-free across concurrent threads.

Error Handling:
- IdFactory::new_id returns [u8; 16] directly; uniqueness across independent generators is probabilistic, and OS CSPRNG failure in uuid/getrandom panics fail-closed.

Fields:
- inner: private zero-sized hachi_identity::UuidV4IdFactory generator handle.

Methods:
- new() -> Self: constructs a zero-sized RFC 9562 UUIDv4 single-owner facade.
- new_id(&self) -> [u8; 16]: mints a fresh random 128-bit UUIDv4 payload via IdFactory.

Generics:
None - UuidV4IdFactory declares no generic type parameters.

Lifetimes:
None - UuidV4IdFactory is a zero-sized Copy facade with no lifetime parameters.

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
pub struct UuidV4IdFactory {
    inner: UpstreamUuidV4IdFactory,
}

impl UuidV4IdFactory {
    /*
    Description: Constructs a zero-sized stateless live RFC 9562 UUIDv4 single-owner facade
    wrapping hachi_identity::UuidV4IdFactory without allocating heap memory, opening
    handles, or invoking OS entropy during construction. Marking this constructor const and
    inline lets composition roots across backend, SDK, and runtime targets wire IdFactory
    statically without importing external identifier crates directly.

    Purpose: Constructs a zero-sized live RFC 9562 UUIDv4 facade for composition-root wiring.

    Algorithm:
    Straightforward implementation initializing Self with inner = UpstreamUuidV4IdFactory::new().

    External Operations:
    - Pure in-memory const construction; performs zero OS CSPRNG reads.

    Data Serialization:
    Constructs a zero-sized native facade handle in memory without wire serialization.

    Validation Steps:
    1. Initialize the private zero-sized hachi_identity::UuidV4IdFactory handle directly.

    Parameters:
    None - takes no explicit arguments.

    Returns:
    Self representing the constructed live RFC 9562 UUIDv4 facade.

    Side Effects:
    Pure const initialization with zero allocations or state mutations.

    Technical Errors:
    - Infallible zero-sized const constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returns a valid stateless UuidV4IdFactory ready to serve IdFactory::new_id calls.

    Performance:
    O(1) zero-cost const construction.

    Thread Safety:
    Stateless Copy facade safe across all threads.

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
            inner: UpstreamUuidV4IdFactory::new(),
        }
    }
}

impl IdFactory for UuidV4IdFactory {
    /*
    Description: Mints a fresh cryptographically random RFC 9562 UUIDv4 128-bit payload
    carrying 122 bits of host OS CSPRNG entropy by forwarding inline to
    hachi_identity::UuidV4IdFactory::mint_v4 behind this single-owner infrastructure facade
    so domain and application callers receive raw [u8; 16] bytes with zero heap allocations
    and zero direct uuid dependency edges.

    Purpose: Implements the workspace IdFactory contract for random RFC 9562 UUIDv4 minting.

    Algorithm:
    Single inline delegation calling self.inner.mint_v4() and returning raw [u8; 16] bytes.

    External Operations:
    - Reads 122 bits of host OS CSPRNG entropy via pinned hachi-identity.

    Data Serialization:
    Returns raw [u8; 16] bytes in memory without heap allocation or text formatting.

    Validation Steps:
    1. Delegate to inner.mint_v4() which guarantees RFC 9562 version 4 and variant 10 bits.

    Parameters:
    None - takes only the shared receiver reference (&self).

    Returns:
    [u8; 16] holding a fresh RFC 9562 UUIDv4 byte array.

    Side Effects:
    Draws host OS CSPRNG entropy via pinned hachi-identity.

    Technical Errors:
    - Trait signature returns [u8; 16] directly; OS CSPRNG failure in uuid/getrandom panics fail-closed.

    Domain Errors:
    None - IdFactory::new_id returns [u8; 16] directly without a domain Result wrapper.

    Retry Handling:
    None - infallible local minting requires no retries.

    Pre/Post Conditions:
    - Pre: Receiver holds a valid UuidV4IdFactory instance.
    - Post: Returned 16-byte array has RFC 9562 version 4 and variant bits set.

    Performance:
    O(1) inline forwarding with zero heap allocations.

    Thread Safety:
    Stateless Copy facade safe concurrently across threads.

    Technical Standards:
    Zero-overhead #[inline] delegation behind Hachi's single-owner firewall.

    Generics:
    None - new_id declares no generic type parameters.

    Lifetimes:
    None - uses only the elided &self receiver lifetime.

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
    fn new_id(&self) -> [u8; 16] {
        self.inner.mint_v4()
    }
}

/*
Description: UlidIdFactory is the thin single-owner monotonic ULID infrastructure facade
wrapping the pinned external hachi_identity::UlidIdFactory and implementing this
workspace's local domain IdFactory (or shared_kernel_domain::IdFactory) trait to produce
strictly increasing, lexicographically sortable 128-bit ULID payloads combining a 48-bit
UTC millisecond timestamp with 80 unbiased OS CSPRNG random bits. Centralizing the sole
external hachi-identity dependency strictly inside this owning infrastructure crate
enforces Hachi's single-owner firewall across backend, SDK, and runtime targets, keeps
domain and application crates pure, and preserves strict thread-safe monotonicity cleanly.

Purpose: Live monotonic ULID single-owner facade delegating 48-bit timestamp plus 80-bit
random ULID minting to hachi_identity::UlidIdFactory behind the workspace IdFactory port.

Implements:
IdFactory (workspace domain identity port trait) along with Debug and Default.

Technical Details:
External Service: Host UTC wall clock and OS CSPRNG entropy accessed via hachi-identity.
Client Library: hachi-identity (monotonic ULID generator over single-owner uuid entropy).
Serialization: Returns big-endian [u8; 16] payloads matching Crockford Base32 sort order.
Authentication: None - local clock and entropy require no credentials.

Integration Approach:
- Delegate new_id() via #[inline] forwarding to hachi_identity::UlidIdFactory::mint_ulid.

Performance Considerations:
Connection pooling: None - lightweight in-memory mutex state with zero heap allocations.
Timeout: Synchronous mutex critical section plus OS CSPRNG read on first call or millisecond advance.
Throughput: Single-lock monotonic increment path with 80-bit CSPRNG sampling outside the mutex on millisecond advances.

Error Handling:
- IdFactory::new_id returns [u8; 16] directly; monotonicity holds strictly within one instance's lock serialization order, uniqueness across independent instances is probabilistic, logical carry into (last_ms + 1, 0) on 80-bit suffix overflow is an explicit monotonic extension to the reference ULID algorithm, poisoned mutexes recover cleanly, and OS CSPRNG failure or 128-bit exhaustion at (MAX_TIMESTAMP_MS, 2^80 - 1) panics fail-closed rather than repeating or descending.

Fields:
- inner: private hachi_identity::UlidIdFactory monotonic ULID generator instance.

Methods:
- new() -> Self: constructs a monotonic ULID single-owner facade.
- new_id(&self) -> [u8; 16]: mints the next strictly monotonic 128-bit ULID via IdFactory.

Generics:
None - UlidIdFactory declares no generic type parameters.

Lifetimes:
None - UlidIdFactory owns its inner generator with no lifetime parameters.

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
pub struct UlidIdFactory {
    inner: UpstreamUlidIdFactory,
}

impl UlidIdFactory {
    /*
    Description: Constructs a fresh monotonic ULID single-owner facade wrapping
    hachi_identity::UlidIdFactory without allocating heap memory, opening file handles, or
    invoking host clock or OS CSPRNG syscalls during construction. Marking this constructor
    const and inline lets composition roots across backend, SDK, and runtime targets wire
    strictly monotonic ULID generation statically without importing external crates directly.

    Purpose: Constructs a monotonic ULID single-owner facade for composition-root wiring.

    Algorithm:
    Straightforward implementation initializing Self with inner = UpstreamUlidIdFactory::new().

    External Operations:
    - Pure in-memory const construction; performs zero OS clock or CSPRNG reads.

    Data Serialization:
    Constructs a native facade handle in memory without wire serialization.

    Validation Steps:
    1. Initialize the private hachi_identity::UlidIdFactory inner generator directly.

    Parameters:
    None - takes no explicit arguments.

    Returns:
    Self representing the constructed monotonic ULID facade.

    Side Effects:
    Pure const initialization with zero heap allocations or OS calls.

    Technical Errors:
    - Infallible const constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returns a valid UlidIdFactory ready to serve concurrent monotonic IdFactory calls.

    Performance:
    O(1) zero-cost const construction.

    Thread Safety:
    Internally synchronized; safe to share concurrently across threads.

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
            inner: UpstreamUlidIdFactory::new(),
        }
    }
}

impl IdFactory for UlidIdFactory {
    /*
    Description: Mints the next strictly monotonic 128-bit ULID byte payload combining a
    48-bit UTC millisecond timestamp and 80 unbiased random bits by forwarding inline to
    hachi_identity::UlidIdFactory::mint_ulid behind this single-owner infrastructure facade
    so domain and application workflows obtain lexicographically sortable raw [u8; 16]
    identifiers with zero heap allocations.

    Purpose: Implements the workspace IdFactory contract for strictly monotonic ULID minting.

    Algorithm:
    Single inline delegation calling self.inner.mint_ulid() and returning big-endian [u8; 16].

    External Operations:
    - Reads host UTC wall time and OS CSPRNG entropy when the millisecond advances.

    Data Serialization:
    Returns raw big-endian [u8; 16] bytes without heap allocation or text formatting.

    Validation Steps:
    1. Delegate to inner.mint_ulid() preserving strict byte and Crockford Base32 monotonicity.

    Parameters:
    None - takes only the shared receiver reference (&self).

    Returns:
    [u8; 16] holding a strictly monotonic 128-bit ULID payload.

    Side Effects:
    Advances the synchronized monotonic ULID cursor and reads host clock/entropy as needed.

    Technical Errors:
    - Trait signature returns [u8; 16] directly; OS CSPRNG failure in uuid/getrandom or 128-bit monotonic ULID exhaustion at MAX_TIMESTAMP_MS panics fail-closed rather than returning a repeated or descending ID.

    Domain Errors:
    None - IdFactory::new_id returns [u8; 16] directly without a domain Result wrapper.

    Retry Handling:
    None - local minting requires no retries.

    Pre/Post Conditions:
    - Pre: Receiver holds an initialized UlidIdFactory instance.
    - Post: Returned 16-byte array strictly exceeds all prior values from this instance in lock serialization order unless 128-bit space is exhausted.

    Performance:
    O(1) inline forwarding with zero heap allocations.

    Thread Safety:
    Synchronized via inner Mutex; safe concurrently across threads.

    Technical Standards:
    Zero-overhead #[inline] delegation behind Hachi's single-owner firewall.

    Generics:
    None - new_id declares no generic type parameters.

    Lifetimes:
    None - uses only the elided &self receiver lifetime.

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
    fn new_id(&self) -> [u8; 16] {
        self.inner.mint_ulid()
    }
}

/*
Description: SequenceIdFactory is the thin deterministic lock-free atomic test-double
infrastructure facade wrapping the pinned external hachi_identity::SequenceIdFactory and
implementing this workspace's local domain IdFactory (or shared_kernel_domain::IdFactory)
trait so unit tests, integration suites, and deterministic replay harnesses produce
reproducible, collision-free 128-bit identifiers across concurrent threads without invoking
host OS randomness or wall-clock time. Centralizing the sole external hachi-identity import
strictly inside this owning infrastructure crate enforces Hachi's single-owner firewall
across backend, SDK, and runtime targets while keeping test wiring fast, predictable,
thread-safe, and allocation-free across every workspace layer.

Purpose: Deterministic test-double single-owner facade delegating lock-free atomic
sequence generation to hachi_identity::SequenceIdFactory behind the workspace IdFactory port.

Implements:
IdFactory (workspace domain identity port trait) along with Debug and Default.

Technical Details:
External Service: None - pure in-memory atomic counter via pinned hachi-identity.
Client Library: hachi-identity (std::sync::atomic::AtomicU64 sequence generator).
Serialization: Packs big-endian (prefix: u64, counter: u64) into [u8; 16].
Authentication: None - pure in-memory test double requires no credentials.

Integration Approach:
- Instantiate SequenceIdFactory::new(prefix, start) in test harnesses and inject via IdFactory.

Performance Considerations:
Connection pooling: None - single 16-byte atomic counter in memory.
Timeout: None - lock-free nanosecond atomic increment.
Throughput: Lock-free, zero-allocation deterministic ID generation across test threads.

Error Handling:
- Infallible contract matching IdFactory.

Fields:
- inner: private hachi_identity::SequenceIdFactory deterministic atomic counter instance.

Methods:
- new(u64, u64) -> Self: constructs a deterministic SequenceIdFactory starting at (prefix, start).
- new_id(&self) -> [u8; 16]: atomically emits the next deterministic 16-byte ID via IdFactory.

Generics:
None - SequenceIdFactory declares no generic type parameters.

Lifetimes:
None - SequenceIdFactory owns its inner atomic generator with no lifetime parameters.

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
pub struct SequenceIdFactory {
    inner: UpstreamSequenceIdFactory,
}

impl SequenceIdFactory {
    /*
    Description: Constructs a deterministic lock-free SequenceIdFactory single-owner test
    facade wrapping hachi_identity::SequenceIdFactory with the caller-supplied 64-bit
    big-endian prefix and initial counter value so unit tests, integration suites, and
    offline replay harnesses across backend, SDK, and runtime targets emit repeatable
    128-bit identifiers with zero OS randomness or heap allocations.

    Purpose: Constructs a deterministic test-double IdFactory facade starting at (prefix, start).

    Algorithm:
    Straightforward implementation initializing Self with inner = UpstreamSequenceIdFactory::new(prefix, start).

    External Operations:
    - Pure in-memory const construction; performs zero OS or RNG calls.

    Data Serialization:
    Stores big-endian prefix and atomic counter natively in memory without wire serialization.

    Validation Steps:
    1. Forward prefix and start directly into UpstreamSequenceIdFactory::new.

    Parameters:
    - prefix: Fixed high 64-bit big-endian prefix stored in bytes 0..8.
    - start: Initial low 64-bit counter emitted by the first new_id() call.

    Returns:
    Self representing the constructed deterministic SequenceIdFactory facade.

    Side Effects:
    Pure const initialization with zero heap allocations.

    Technical Errors:
    - Infallible const constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: None.
    - Post: First new_id() returns big-endian (prefix, start) and increments sequentially.

    Performance:
    O(1) zero-cost const construction.

    Thread Safety:
    Lock-free AtomicU64 safe to share across concurrent test threads.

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
    pub const fn new(prefix: u64, start: u64) -> Self {
        Self {
            inner: UpstreamSequenceIdFactory::new(prefix, start),
        }
    }
}

impl IdFactory for SequenceIdFactory {
    /*
    Description: Atomically emits the next deterministic 16-byte identifier packing the
    fixed 64-bit big-endian prefix and sequentially incremented 64-bit counter by forwarding
    inline to hachi_identity::SequenceIdFactory::next_bytes behind this single-owner
    infrastructure facade so concurrent test threads obtain reproducible, unique [u8; 16]
    identifiers with zero heap allocations or OS randomness.

    Purpose: Implements the workspace IdFactory contract for deterministic test ID generation.

    Algorithm:
    Single inline delegation calling self.inner.next_bytes() and returning big-endian [u8; 16].

    External Operations:
    - Pure in-memory atomic fetch_add; performs zero OS or network operations.

    Data Serialization:
    Packs big-endian (prefix, counter) directly into a stack [u8; 16] array.

    Validation Steps:
    1. Delegate to inner.next_bytes() returning exact sequential big-endian bytes.

    Parameters:
    None - takes only the shared receiver reference (&self).

    Returns:
    [u8; 16] containing big-endian prefix in bytes 0..8 and atomic counter in bytes 8..16.

    Side Effects:
    Increments the internal AtomicU64 counter by 1 via Ordering::SeqCst.

    Technical Errors:
    - Infallible lock-free atomic increment; no technical failure modes exist.

    Domain Errors:
    None - infallible IdFactory::new_id returns [u8; 16] directly.

    Retry Handling:
    None - infallible atomic counter requires no retries.

    Pre/Post Conditions:
    - Pre: Receiver holds an initialized SequenceIdFactory facade.
    - Post: Returns deterministic unique sequential 16-byte payload and advances counter.

    Performance:
    O(1) inline lock-free atomic fetch_add with zero heap allocations.

    Thread Safety:
    Lock-free AtomicU64 safe concurrently across threads.

    Technical Standards:
    Zero-overhead #[inline] delegation behind Hachi's single-owner firewall.

    Generics:
    None - new_id declares no generic type parameters.

    Lifetimes:
    None - uses only the elided &self receiver lifetime.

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
    fn new_id(&self) -> [u8; 16] {
        self.inner.next_bytes()
    }
}
