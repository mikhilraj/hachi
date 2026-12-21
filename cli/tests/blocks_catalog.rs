//! Comprehensive end-to-end acceptance tests for Hachi's shared building-block catalog,
//! covering discovery scaling (6 / 100 / 1,000 entries under a hard 4 KiB cap), local-owner-first
//! MCP workflow integration, populated `rust-runtime` standalone copy & reference modes,
//! populated `rust-backend` `shared-kernel-domain` reuse without duplicate domain types,
//! transactional `hachi_apply_plan` safety (stale approval rejection, rollback, upgrade/downgrade),
//! B2 feature-gating + incompatible external owner conflict enforcement, and `--release` overhead.

use shared_digest_infrastructure::sha256_hex;
use shared_serialization_infrastructure::serde_json::{self, Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "hachi-blocks-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn stack_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("stack root")
        .to_path_buf()
}

fn hachi_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hachi"))
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, content).unwrap();
}

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .output()
        .expect("git execution");
    assert!(
        out.status.success(),
        "git {:?} failed in {}: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn run_hachi(repo: &Path, args: &[&str]) -> (bool, String, String) {
    let out = Command::new(hachi_bin())
        .current_dir(repo)
        .env("HACHI_LOCAL_PATH", stack_root())
        .args(["--offline", "--repo-dir"])
        .arg(repo)
        .args(args)
        .output()
        .expect("hachi execution");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn canonical_manifest_sha(entries: &[(String, String)]) -> String {
    let mut map: BTreeMap<&str, &str> = BTreeMap::new();
    for (p, h) in entries {
        map.insert(p.as_str(), h.as_str());
    }
    let mut out = String::new();
    for (p, h) in map {
        out.push_str(p);
        out.push(':');
        out.push_str(h);
        out.push('\n');
    }
    sha256_hex(out.as_bytes())
}

/// Initializes a minimal git-tracked consumer repo pinned to the local Hachi stack.
fn init_consumer_repo(root: &Path, active_targets: &[&str]) {
    write_file(
        &root.join(".hachi/hachi.toml"),
        "[hachi]\nrepo = \"https://github.com/mikhilraj/hachi.git\"\nversion = \"v1.4.6\"\n",
    );
    write_file(
        &root.join(".hachi/config/project.toml"),
        "[project]\nname = \"sample\"\ndisplay_name = \"Sample\"\nenv_prefix = \"SAMPLE\"\nc_prefix = \"sample\"\nkotlin_base_package = \"org.example.sample\"\n",
    );
    let targets_toml = active_targets
        .iter()
        .map(|t| format!("\"{t}\""))
        .collect::<Vec<_>>()
        .join(", ");
    write_file(
        &root.join(".hachi/product/product.toml"),
        &format!("[targets]\nactive = [{targets_toml}]\n"),
    );
    run_git(root, &["init", "-q"]);
    run_git(root, &["config", "user.name", "Rusty"]);
    run_git(
        root,
        &[
            "config",
            "user.email",
            "5301274+mikhilraj@users.noreply.github.com",
        ],
    );
}

fn git_track_all(root: &Path) {
    run_git(root, &["add", "-A"]);
}

/// Builds a self-contained, offline clean git repository for `hachi-clock` inside `dir`
/// (zero network, zero sibling checkout, compliant rust-runtime doc comments, canonical
/// `clock-domain`/`clock-infrastructure` member names, and lossless signed pre-epoch millis)
/// and returns `(repo_dir, git_rev, dist_files, dist_tree_sha256)`.
fn create_self_contained_clock_distribution(
    dir: &Path,
    version: &str,
) -> (PathBuf, String, Vec<(String, String)>, String) {
    let repo_dir = dir.join(format!("hachi-clock-{version}"));
    fs::create_dir_all(&repo_dir).unwrap();

    let files: Vec<(&str, String)> = vec![
        (
            "NOTICE",
            format!("hachi-clock {version}\nCopyright 2026 OpenGigantic\nLicensed under Apache-2.0.\n"),
        ),
        (
            "runtime/Cargo.toml",
            format!(
                "[workspace]\nresolver = \"3\"\nmembers = [\"crates/clock/domain\", \"crates/clock/infrastructure\"]\n\n[workspace.package]\nversion = \"{version}\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n\n[workspace.dependencies]\nclock-domain = {{ version = \"{version}\", path = \"crates/clock/domain\" }}\nclock-infrastructure = {{ version = \"{version}\", path = \"crates/clock/infrastructure\" }}\n\n[package]\nname = \"hachi-clock\"\nversion.workspace = true\nedition.workspace = true\nrust-version.workspace = true\nlicense.workspace = true\n\n[lib]\nname = \"hachi_clock\"\npath = \"src/lib.rs\"\n\n[dependencies]\nclock-domain.workspace = true\nclock-infrastructure.workspace = true\n"
            ),
        ),
        (
            "runtime/src/lib.rs",
            "pub use clock_domain::{ClockError, ClockPort, Timestamp};\npub use clock_infrastructure::{FixedClock, FixedSignedWallClock, FixedWallClock, StdClockError, StdWallClock, SystemClock};\n".into(),
        ),
        (
            "runtime/crates/clock/domain/Cargo.toml",
            "[package]\nname = \"clock-domain\"\nversion.workspace = true\nedition.workspace = true\nrust-version.workspace = true\nlicense.workspace = true\n\n[lib]\nname = \"clock_domain\"\n".into(),
        ),
        (
            "runtime/crates/clock/domain/src/lib.rs",
            r####"//! Purpose: Exposes the pure domain clock module tree (errors, interfaces, models) with
//! zero external dependencies so domain and application crates depend strictly on abstract
//! clock contracts rather than operating-system time APIs across backend, SDK, and runtime
//! targets.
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
Module Title: Clock Domain Errors Module

Module Description: Declares the domain clock errors submodule containing the pure ClockError
enum without leaking operating-system or third-party provider failure types into domain and
application crates across any workspace consuming this clock port.

Purpose: Declares the domain clock errors submodule containing the pure ClockError enum
without leaking operating-system or third-party provider failure types into domain and
application crates across any workspace consuming this clock port in backend, SDK, and
runtime architectures while keeping failure semantics explicit, portable, and zero-dependency.

Architecture Layer: Domain layer (shared clock capability).

Bounded Context: Shared portable wall-clock and deterministic time observation context.

Domain Responsibility: Exposes pure clock observation failure variants used by domain ports
and application workflows without exposing platform-specific system time errors.

Business Rules:
- Clock observation errors must remain pure domain outcomes with zero external crate types.
- No operating-system error text or std::time::SystemTimeError may cross the domain boundary.

Cross-Cutting Usage: Imported by application services, domain ports, and infrastructure clock
adapters translating host time failures into portable domain outcomes.

Key Constants: No standalone numeric constants are declared in this module; it exports pure typed domain error items exclusively.

Usage Guidelines:
- Depend on ClockError through the crate root re-export or errors submodule in application code.
- Translate provider errors into ClockError strictly inside the owning infrastructure adapter.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod errors;

/*
Module Title: Clock Domain Interfaces Module

Module Description: Declares the domain clock interfaces submodule containing the inward
Hexagonal ClockPort trait implemented by concrete infrastructure providers and deterministic
test doubles while keeping business logic decoupled from host system clocks.

Purpose: Declares the domain clock interfaces submodule containing the inward Hexagonal
ClockPort trait implemented by concrete infrastructure providers and deterministic test
doubles while keeping business logic decoupled from host system clocks across backend,
SDK, and runtime workspaces with zero external dependencies.

Architecture Layer: Domain layer (shared clock capability).

Bounded Context: Shared portable wall-clock and deterministic time observation context.

Domain Responsibility: Defines the abstract inward port boundary through which domain and
application logic observes UTC wall-clock time without importing std::time.

Business Rules:
- Domain and application crates must read wall-clock time solely through ClockPort.
- Concrete host-clock implementations must live strictly in the infrastructure layer.

Cross-Cutting Usage: Consumed as &dyn ClockPort or generic bounds by every application use
case and implemented solely by infrastructure live and test clock adapters.

Key Constants: No standalone numeric constants are declared in this module; it exports abstract Hexagonal clock port trait definitions exclusively.

Usage Guidelines:
- Inject ClockPort into application use cases via constructor or parameter dependency injection.
- Never call SystemTime::now directly from domain or application crates.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod interfaces;

/*
Module Title: Clock Domain Models Module

Module Description: Declares the domain clock models submodule containing the immutable UTC
Timestamp value object and saturating millisecond arithmetic helpers shared cleanly across
pure domain entities and portable runtime state transitions.

Purpose: Declares the domain clock models submodule containing the immutable UTC Timestamp
value object and saturating millisecond arithmetic helpers shared cleanly across pure
domain entities and portable runtime state transitions in backend, SDK, and runtime
workspaces with zero third-party dependencies.

Architecture Layer: Domain layer (shared clock capability).

Bounded Context: Shared portable wall-clock and deterministic time observation context.

Domain Responsibility: Owns the immutable UTC Unix epoch millisecond Timestamp value object
and overflow-safe monotonic arithmetic operations used across domain models.

Business Rules:
- Timestamps represent whole UTC milliseconds since the Unix epoch with saturating arithmetic.
- Elapsed duration calculations must saturate safely at zero when clocks shift backwards.

Cross-Cutting Usage: Shared across domain aggregates, application leases, expiries, audit
events, and infrastructure clock adapters translating raw millisecond counts.

Key Constants: No standalone numeric constants are declared in this module; it exports immutable domain Timestamp value objects exclusively.

Usage Guidelines:
- Construct UTC timestamps explicitly via Timestamp::from_unix_millis and inspect raw milliseconds strictly through as_unix_millis across serialization, wire protocol, and adapter layers.
- Use saturating_add_millis and saturating_elapsed_since for every deadline, lease expiry, and TTL calculation so arithmetic never wraps or panics on backward host clock adjustments.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod models;

pub use errors::ClockError;
pub use interfaces::ClockPort;
pub use models::Timestamp;
"####.into(),
        ),
        (
            "runtime/crates/clock/domain/src/errors/mod.rs",
            r####"//! Purpose: Groups pure domain clock error types inside the errors module directory so
//! callers import ClockError through a clean module boundary with zero external dependencies.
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
Module Title: Clock Error Submodule Declaration

Module Description: Declares the clock_error submodule holding the pure domain ClockError enum
and its standard Display and Error trait implementations so domain and application callers
handle wall-clock observation failures explicitly, deterministically, and portably.

Purpose: Declares the clock_error submodule holding the pure domain ClockError enum and
its standard Display and Error trait implementations so domain and application callers
handle clock observation failures explicitly and portably across backend, SDK, and runtime
targets without depending on operating-system error representations.

Architecture Layer: Domain layer (errors module).

Bounded Context: Shared portable wall-clock and deterministic time observation context.

Domain Responsibility: Organizes and re-exports the ClockError failure vocabulary representing
out-of-range or pre-epoch wall-clock observations for all consumers of ClockPort.

Business Rules Enforced:
- Clock failures must be represented explicitly via typed domain error variants rather than panics.
- Error variants must remain free of infrastructure details or unstructured diagnostic strings.

Error Categories:
- Epoch Range Failures: host wall clock positioned before the Unix epoch (BeforeUnixEpoch).
- Numeric Capacity Failures: millisecond duration exceeding u64 bounds (TimestampOverflow).

Error Context: Surfaced whenever ClockPort::now observes a host operating-system wall clock positioned outside the valid unsigned 64-bit Unix epoch millisecond domain, allowing calling services to reject time-sensitive mutations explicitly rather than operating on corrupted timestamps.

Key Errors:
- ClockError::BeforeUnixEpoch: host system clock reports an instant earlier than 1970-01-01T00:00:00Z.
- ClockError::TimestampOverflow: elapsed Unix milliseconds exceed u64::MAX capacity.

Recovery Patterns:
- Log the domain failure category at the application boundary and abort time-sensitive mutations.
- Surface a host-clock skew diagnostic to operators rather than falling back to zero silently.

Usage Context: Re-exported by errors/mod.rs and the domain crate root so application handlers, domain services, and owning infrastructure clock adapters share one canonical error type when mapping host wall-clock anomalies across backend, SDK, and runtime boundaries.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod clock_error;

pub use clock_error::ClockError;
"####.into(),
        ),
        (
            "runtime/crates/clock/domain/src/errors/clock_error.rs",
            r####"//! Purpose: Defines the pure domain ClockError enum capturing unobservable or out-of-range
//! wall-clock readings without leaking operating-system or provider-specific failure types
//! across the domain layer boundary.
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

use std::fmt;

/*
Purpose: ClockError is the dedicated pure domain error enum for wall-clock observation
through ClockPort across backend, SDK, and runtime workspaces. It captures the two concrete
domain outcomes that prevent constructing a valid unsigned UTC Unix epoch millisecond
Timestamp: a host system clock positioned before the Unix epoch or an elapsed millisecond
count exceeding unsigned 64-bit integer capacity. Keeping ClockError as a small Copy enum
derived with Clone, Copy, Debug, Eq, and PartialEq guarantees zero heap allocation, zero
third-party dependencies, and strict separation from std::time::SystemTimeError so business
logic handles clock anomalies explicitly without panicking or coupling to infrastructure.

Error Categories:
- Epoch Boundary Failures: host system clock reports a time preceding 1970-01-01T00:00:00Z (BeforeUnixEpoch).
- Numeric Overflow Failures: elapsed milliseconds exceed representable unsigned 64-bit capacity (TimestampOverflow).

Business Implications:
- Prevents silent fallback to epoch zero which would corrupt lease expiries, audit ordering, and TTL checks.
- Keeps time-dependent domain workflows panic-free even on misconfigured devices with backward host clocks.
- Allows application boundaries to reject sensitive state transitions cleanly when wall-clock integrity fails.

Recovery Guidance:
- Epoch Boundary Failures: reject the time-sensitive operation, surface a host clock skew warning, and retry only after host NTP synchronization.
- Numeric Overflow Failures: treat as a severe host clock misconfiguration, abort the write, and alert operators or the host runtime.

Usage Context: Returned by ClockPort::now implementations in infrastructure adapters and
matched by application services validating wall-clock availability before stamping domain records.

Variants:
- BeforeUnixEpoch: indicates the host wall clock reported an instant prior to Unix epoch.
- TimestampOverflow: indicates the millisecond count since Unix epoch exceeded u64::MAX.

Generics:
None - ClockError declares no generic type parameters.

Lifetimes:
None - ClockError is a Copy value type with no lifetime parameters.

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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ClockError {
    BeforeUnixEpoch,
    TimestampOverflow,
}

impl fmt::Display for ClockError {
    /*
    Purpose: Formats this ClockError variant into a concise, deterministic, human-readable
    diagnostic message written directly to the caller's formatter without allocating
    intermediate heap strings or leaking operating-system error types across domain
    boundaries. This implementation ensures every logging facade, test assertion, and
    application error wrapper renders stable, predictable descriptions for both pre-epoch
    and millisecond-overflow clock failures across all supported Rust targets.

    Algorithm:
    Straightforward implementation matching each ClockError variant directly to its static
    diagnostic string literal via f.write_str.

    Parameters:
    - f: Target mutable formatter receiving the rendered static diagnostic text.

    Returns:
    fmt::Result indicating whether writing the static diagnostic message to the formatter succeeded.

    Error Handling:
    Propagates fmt::Error directly from Formatter::write_str if the underlying output sink fails.

    Pre/Post Conditions:
    - Pre: Caller supplies a valid mutable std::fmt::Formatter sink.
    - Post: Writes exact static diagnostic text for the active variant without mutating self.

    Side Effects:
    - Writes UTF-8 diagnostic characters into the caller-supplied formatter buffer.

    Performance:
    O(1) time and zero heap allocations using static string slices.

    Generics:
    None - fmt declares no generic type parameters.

    Lifetimes:
    None - uses only the elided anonymous lifetime on the standard fmt::Formatter reference.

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
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BeforeUnixEpoch => f.write_str("system clock returned time before Unix epoch"),
            Self::TimestampOverflow => f.write_str("clock timestamp overflowed u64 milliseconds"),
        }
    }
}

impl std::error::Error for ClockError {}
"####.into(),
        ),
        (
            "runtime/crates/clock/domain/src/interfaces/mod.rs",
            r####"//! Purpose: Groups inward Hexagonal domain clock port traits inside the interfaces module
//! directory so application and infrastructure crates depend strictly on abstract contracts.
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
Module Purpose: Declares and re-exports the clock_port submodule containing the inward
Hexagonal ClockPort domain trait so backend, SDK, and runtime workspaces decouple every
time-dependent domain service and application workflow from host operating-system clocks.
Live operating-system adapters and atomic deterministic test doubles implement this trait
strictly inside the owning shared infrastructure crate with zero third-party dependencies
leaking into pure domain crates.

Purpose: Declares the clock_port submodule exporting the inward Hexagonal ClockPort trait
implemented by live operating-system clock adapters and deterministic test doubles inside
the infrastructure layer without coupling callers to std::time or external packages across
backend, SDK, and runtime targets.

Contract Philosophy: Wall-clock observation is an impure external host dependency that
breaks determinism whenever invoked directly inside business rules or application use
cases. Modeling time access strictly as a narrow, pure, object-safe inward trait with
Send + Sync bounds keeps domain logic reproducible under unit testing, isolates platform
clock calls inside infrastructure adapters, and preserves clean dependency inversion across
every target workspace without introducing framework or third-party runtime crates.

Design Principles:
- Keep the port minimal with a single infallible-signature or typed-Result read operation.
- Enforce Send + Sync so shared clock adapters work seamlessly across async runtimes and threads.
- Keep zero external crate dependencies on the trait definition and its return types.

Key Contracts:
- ClockPort: inward Hexagonal trait returning Result<Timestamp, ClockError> for current UTC time.

Implementation Location: Implemented strictly inside the owning shared infrastructure clock
crate (SystemClock for host wall time and FixedClock for deterministic tests).

Related Modules:
- errors::clock_error: defines ClockError returned when host time is out of valid bounds.
- models::timestamp: defines the immutable UTC Timestamp value object returned by ClockPort.

Usage Patterns:
- Accept &dyn ClockPort, Arc<dyn ClockPort>, or generic ClockPort bounds in application services,
  lease managers, and domain workflows so production composition roots inject SystemClock
  without altering business logic.
- Inject FixedClock inside unit and integration tests to anchor initial timestamps explicitly
  and advance simulated time deterministically across threads without sleeping or flaking.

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
pub mod clock_port;

pub use clock_port::ClockPort;
"####.into(),
        ),
        (
            "runtime/crates/clock/domain/src/interfaces/clock_port.rs",
            r####"//! Purpose: Declares the inward Hexagonal domain ClockPort trait so domain services and
//! application workflows observe wall-clock time strictly through an abstract interface
//! decoupled from standard-library system time and concrete runtime providers.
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

use crate::{ClockError, Timestamp};

/*
Description: ClockPort is the inward Hexagonal domain port trait through which domain
services, application use cases, and portable runtime workflows observe the current UTC
wall-clock instant as an immutable Timestamp value object. Declaring this port as a
Send + Sync object-safe trait inside the zero-dependency domain crate ensures business
logic never calls std::time::SystemTime::now directly, while concrete infrastructure
adapters supply either live host wall-clock reads or deterministic atomic test clocks
without changing application code or violating dependency direction rules.

Purpose: Inward Hexagonal domain port for observing current UTC wall-clock time as a pure
Timestamp value object while allowing infrastructure layers to supply live operating-system
clocks or deterministic test doubles without altering business rules across backend, SDK,
and runtime workspaces.

Contract Guarantees:
- Implementations must be thread-safe (Send + Sync) and free of panics on valid host clocks.
- Every successful observation returns whole UTC milliseconds since the Unix epoch.
- Out-of-range host wall clocks return explicit ClockError variants rather than silently clamping.

Implementation Responsibilities:
- Live adapters must read host UTC wall time and translate system clock errors to ClockError.
- Test doubles must provide deterministic atomic reads without touching operating-system time.

Persistence Rules:
ClockPort defines a strictly read-only transient wall-clock observation boundary that
never owns database connections, filesystem handles, or durable transaction state. Any
implementation must refrain from writing records, creating sidecar files, mutating
persistent caches, or opening storage locks during time reads. Callers that persist
timestamps returned by ClockPort are solely responsible for transactional ordering and
durable storage within their respective repository boundaries across backend, SDK, and
runtime workspaces.

Usage Context: Injected as &dyn ClockPort, Arc<dyn ClockPort>, or generic bounds into
application services, lease validators, and audit-stamping workflows.

Methods:
- now(&self) -> Result<Timestamp, ClockError>: reads the current UTC wall-clock instant.

Generics:
None - ClockPort declares no generic type parameters.

Lifetimes:
None - ClockPort introduces no explicit lifetime parameters.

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
pub trait ClockPort: Send + Sync {
    /*
    Description: Observes the current UTC wall-clock instant through this abstract Hexagonal
    domain port and returns an immutable Timestamp value object representing whole
    milliseconds elapsed since the Unix epoch. Isolating time reads behind this method
    enables deterministic testing with FixedClock and clean error handling whenever host
    system clocks drift prior to the Unix epoch or exceed representable millisecond bounds.

    Purpose: Observes the current UTC wall-clock instant through this Hexagonal domain port
    so business rules and application workflows read consistent millisecond timestamps
    without coupling directly to operating-system time APIs across backend, SDK, and
    runtime targets.

    Algorithm:
    Concrete infrastructure adapters read either the host operating-system UTC wall clock
    via std::time::SystemTime::now() or an in-memory sequentially consistent atomic counter,
    validate Unix epoch millisecond bounds, and return either Timestamp or a typed ClockError
    without mutating domain state or panicking.

    Parameters:
    None - this method takes only the shared receiver reference (&self) with no explicit arguments.

    Returns:
    Result<Timestamp, ClockError> containing an immutable UTC Unix epoch millisecond Timestamp
    value object on success, or a typed ClockError variant whenever the host wall clock falls
    before the Unix epoch or overflows representable 64-bit millisecond bounds.

    Errors:
    Returns ClockError::BeforeUnixEpoch or ClockError::TimestampOverflow when the host clock is out of range.

    Persistence Errors:
    No storage or database persistence errors can occur during ClockPort::now because wall-clock
    observation reads transient operating-system time or an in-memory atomic counter exclusively
    without opening files, sockets, or database transactions.

    Persistence Impact:
    Zero persistent storage impact occurs when invoking ClockPort::now; reading wall-clock time
    writes no database rows, appends no WAL frames, touches no local filesystem paths, and
    creates no transactional or schema side effects across any workspace layer.

    Persistence Rules:
    This port enforces a strictly read-only transient observation contract across backend, SDK,
    and runtime workspaces: implementations must never persist timestamps to disk, mutate
    database state, acquire storage locks, or couple host wall-clock reads to repository
    transactions or durable caches during execution.

    Persistence Standards:
    Pure in-memory and OS-clock boundary with no schema, migration, or storage serialization requirements.

    Validation Steps:
    1. Read the underlying host clock or deterministic counter without panicking.
    2. Verify the elapsed duration is at or after the Unix epoch and fits within u64 milliseconds.

    Pre-conditions:
    - The concrete clock adapter has been initialized cleanly by the composition root or deterministic
      test harness and remains valid for shared concurrent read access through &self.

    Post-conditions:
    - Returns either an immutable UTC Unix epoch millisecond Timestamp value object or an explicit
      typed ClockError variant without mutating domain state, panicking, or performing storage writes.

    Side Effects:
    Read-only observation with zero mutation to domain state, global variables, or persistent storage.

    Performance:
    O(1) time and zero heap allocations; live reads perform a single OS clock syscall or vDSO read.

    Thread Safety:
    Safe for concurrent calls from multiple threads via the trait's Send + Sync supertraits.

    Generics:
    None - now declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    fn now(&self) -> Result<Timestamp, ClockError>;
}
"####.into(),
        ),
        (
            "runtime/crates/clock/domain/src/models/mod.rs",
            r####"//! Purpose: Groups pure domain clock value objects inside the models module directory so
//! domain and application crates share immutable UTC timestamp semantics with zero external
//! dependencies.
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
Module Title: Clock Domain Timestamp Model Submodule

Module Description: Declares the timestamp submodule holding the immutable UTC Timestamp
value object and saturating millisecond arithmetic helpers shared cleanly across pure
domain entities, application use cases, and portable runtime workflows with zero external
dependencies.

Purpose: Declares the timestamp submodule holding the immutable UTC Timestamp value object
and saturating millisecond arithmetic helpers shared cleanly across pure domain entities
and portable runtime workflows with zero external dependencies across backend, SDK, and
runtime targets.

Architecture Layer: Domain layer (models module).

Bounded Context: Shared portable wall-clock and deterministic time observation context.

Domain Responsibility: Encapsulates whole UTC Unix epoch millisecond representation, ordering,
equality, and overflow-safe saturating millisecond arithmetic inside an immutable value type.

Business Rules:
- Timestamp arithmetic must always saturate cleanly at zero and u64::MAX without wrapping.
- Internal millisecond representation remains private behind from_unix_millis and as_unix_millis.

Key Aggregates:
- Timestamp (value object): immutable whole UTC Unix epoch millisecond timestamp supporting
  const construction, ordering, display formatting, and saturating deadline arithmetic.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod timestamp;

pub use timestamp::Timestamp;
"####.into(),
        ),
        (
            "runtime/crates/clock/domain/src/models/timestamp.rs",
            r####"//! Purpose: Defines the pure domain UTC Timestamp value object and saturating millisecond
//! arithmetic so domain entities and application workflows compare and advance time without
//! depending on operating-system clocks or third-party crates.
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

use std::fmt;

/*
Purpose: Timestamp is the dedicated immutable pure domain value object representing whole
UTC milliseconds elapsed since the Unix epoch (1970-01-01T00:00:00Z) across backend, SDK,
and runtime workspaces that do not already share a workspace kernel Timestamp type.
Encapsulating the private u64 millisecond count strictly behind explicit from_unix_millis
and as_unix_millis methods enforces unit clarity at compile time, prevents accidental
mixing of seconds and milliseconds, and provides overflow-safe saturating_add_millis and
backward-clock-safe saturating_elapsed_since arithmetic with zero heap allocations, zero
third-party crates, and total value-based ordering and hashing semantics across every layer.

Aggregate Boundaries: Standalone immutable value object owned by the shared clock domain
context; embedded by value inside domain aggregates, lease records, expiry tokens, and
audit envelopes across bounded contexts without managing an independent aggregate lifecycle
or identity, and freely copied across threads and application boundaries.

Business Rules:
- All timestamps represent whole UTC milliseconds elapsed since 1970-01-01T00:00:00Z.
- Forward millisecond addition saturates cleanly at u64::MAX without overflowing or panicking.
- Elapsed duration subtraction saturates safely at zero when comparing against a later instant.

Invariants:
- Value is immutable after construction and freely copyable across threads and layers.
- Ordering (Ord/PartialOrd) and hashing (Hash/Eq) match exact unsigned millisecond chronology.

Implements:
Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd, and fmt::Display.

Fields:
- unix_millis (private u64): stores the exact count of whole UTC milliseconds elapsed since
  the Unix epoch (1970-01-01T00:00:00Z), kept private so all external construction, inspection,
  and saturating arithmetic flows strictly through the published Timestamp methods.

Methods:
- from_unix_millis(u64) -> Self: constructs a Timestamp from whole UTC milliseconds.
- as_unix_millis(self) -> u64: returns the stored UTC Unix epoch millisecond count.
- saturating_add_millis(self, u64) -> Self: adds a duration clamped at u64::MAX.
- saturating_elapsed_since(self, Self) -> u64: computes non-negative elapsed milliseconds.
- fmt(&self, &mut Formatter) -> fmt::Result: renders whole milliseconds with an ms suffix.

Generics:
None - Timestamp declares no generic type parameters.

Lifetimes:
None - Timestamp is a Copy value object with no lifetime parameters.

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
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Timestamp {
    unix_millis: u64,
}

impl Timestamp {
    /*
    Purpose: Constructs an immutable Timestamp value object directly from a caller-supplied
    whole UTC Unix epoch millisecond count without performing heap allocation, system clock
    I/O, or fallible parsing. Exposing a const constructor preserves unit clarity at compile
    time so pure domain entities, deterministic test fixtures, and infrastructure clock
    adapters wrap raw unsigned millisecond counts consistently across backend, SDK, and
    runtime workspaces.

    Parameters:
    - unix_millis: Whole UTC milliseconds elapsed since the Unix epoch.

    Returns:
    Self representing the constructed immutable UTC Timestamp value object.

    Business Rules Applied:
    - Wraps whole UTC Unix epoch milliseconds without implicit unit scaling or timezone offset.

    Business Impact:
    Prevents seconds-versus-milliseconds confusion across domain deadlines and event stamps.

    Domain Errors:
    None - constructing a Timestamp from any u64 value is infallible.

    Validation Steps:
    1. Accept any valid u64 millisecond count directly into the private unix_millis field.

    Pre/Post Conditions:
    - Pre: Caller provides whole UTC milliseconds since Unix epoch.
    - Post: Returned Timestamp preserves the exact unix_millis value via as_unix_millis.

    Side Effects:
    None - pure const value construction with no state mutation.

    Performance:
    O(1) zero-cost const construction compiled to a single register move.

    Thread Safety:
    Pure value construction; safe to invoke concurrently from any thread or const context.

    Generics:
    None - from_unix_millis declares no generic type parameters.

    Lifetimes:
    None - from_unix_millis introduces no lifetime parameters.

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
    #[must_use]
    #[inline]
    pub const fn from_unix_millis(unix_millis: u64) -> Self {
        Self { unix_millis }
    }

    /*
    Purpose: Exposes the underlying whole UTC Unix epoch millisecond count stored inside
    this immutable Timestamp value object so infrastructure adapters, wire serializers, and
    audit loggers inspect raw millisecond time without breaking encapsulation or exposing a
    public tuple field. Providing a const, inline accessor guarantees zero runtime overhead
    across hot paths while preserving a stable domain contract across backend, SDK, and
    runtime targets.

    Parameters:
    None - takes only the Copy value receiver (self) with no explicit arguments.

    Returns:
    u64 holding the whole UTC milliseconds elapsed since the Unix epoch.

    Business Rules Applied:
    - Exposes canonical UTC millisecond units without timezone conversion or mutation.

    Business Impact:
    Ensures wire DTOs, storage columns, and tests serialize consistent millisecond chronology.

    Domain Errors:
    None - reading the stored u64 millisecond count is infallible.

    Validation Steps:
    1. Return the encapsulated unix_millis field verbatim.

    Pre/Post Conditions:
    - Pre: Self is a valid Timestamp value object.
    - Post: Returns the exact unsigned millisecond value supplied at construction.

    Side Effects:
    None - pure const read with zero side effects.

    Performance:
    O(1) zero-cost inline register read with zero allocations.

    Thread Safety:
    Pure Copy value read; safe to invoke concurrently from any thread.

    Generics:
    None - as_unix_millis declares no generic type parameters.

    Lifetimes:
    None - as_unix_millis introduces no lifetime parameters.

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
    #[must_use]
    #[inline]
    pub const fn as_unix_millis(self) -> u64 {
        self.unix_millis
    }

    /*
    Purpose: Advances this immutable Timestamp forward by a caller-supplied millisecond
    duration using saturating unsigned 64-bit arithmetic, clamping cleanly at u64::MAX
    instead of wrapping or panicking. This helper lets domain policies compute lease
    expiries, retry deadlines, and cache TTL bounds safely across pure domain logic without
    relying on checked-overflow boilerplate or risking arithmetic wrap-around vulnerabilities.

    Parameters:
    - delta_millis: Millisecond duration to add monotonically to this timestamp.

    Returns:
    Self representing the advanced Timestamp clamped cleanly at u64::MAX milliseconds.

    Business Rules Applied:
    - Deadlines and expiries advance monotonically and saturate at u64::MAX on overflow.

    Business Impact:
    Prevents integer wrap-around from turning far-future deadlines into expired timestamps.

    Domain Errors:
    None - saturating addition is total and infallible for all u64 inputs.

    Validation Steps:
    1. Compute self.unix_millis.saturating_add(delta_millis) without overflow panics.

    Pre/Post Conditions:
    - Pre: Caller provides a non-negative millisecond offset.
    - Post: Returned Timestamp is greater than or equal to self and at most u64::MAX.

    Side Effects:
    None - pure const arithmetic returning a new value without mutating self.

    Performance:
    O(1) single-instruction saturating integer addition with zero allocations.

    Thread Safety:
    Pure Copy value computation; safe for concurrent invocation from any thread.

    Generics:
    None - saturating_add_millis declares no generic type parameters.

    Lifetimes:
    None - saturating_add_millis introduces no lifetime parameters.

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
    #[must_use]
    #[inline]
    pub const fn saturating_add_millis(self, delta_millis: u64) -> Self {
        Self {
            unix_millis: self.unix_millis.saturating_add(delta_millis),
        }
    }

    /*
    Purpose: Computes the non-negative elapsed milliseconds between an earlier baseline
    Timestamp and this Timestamp, saturating safely to zero whenever wall-clock NTP
    adjustments move host time backwards. Using saturating subtraction ensures timeout
    checks, rate-limit windows, and retry age measurements stay deterministic and completely
    free of underflow panics in domain and application workflows.

    Parameters:
    - earlier: Baseline Timestamp subtracted from this Timestamp.

    Returns:
    u64 holding non-negative elapsed milliseconds saturated cleanly at zero.

    Business Rules Applied:
    - Backward wall-clock jumps yield zero elapsed milliseconds rather than underflowing.

    Business Impact:
    Keeps TTL expiration and latency age guards stable across host clock adjustments.

    Domain Errors:
    None - saturating subtraction is total and infallible for all Timestamp pairs.

    Validation Steps:
    1. Compute self.unix_millis.saturating_sub(earlier.unix_millis) clamped at zero.

    Pre/Post Conditions:
    - Pre: Both self and earlier are valid Timestamp value objects.
    - Post: Returns zero if self <= earlier, otherwise exact difference in milliseconds.

    Side Effects:
    None - pure const calculation with zero state mutations.

    Performance:
    O(1) single-instruction saturating subtraction with zero allocations.

    Thread Safety:
    Pure Copy value computation; safe for concurrent invocation from any thread.

    Generics:
    None - saturating_elapsed_since declares no generic type parameters.

    Lifetimes:
    None - saturating_elapsed_since introduces no lifetime parameters.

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
    #[must_use]
    #[inline]
    pub const fn saturating_elapsed_since(self, earlier: Self) -> u64 {
        self.unix_millis.saturating_sub(earlier.unix_millis)
    }
}

impl fmt::Display for Timestamp {
    /*
    Purpose: Formats this immutable Timestamp as its raw whole UTC millisecond count
    followed by the literal `ms` suffix directly into the caller-supplied formatter without
    allocating temporary heap strings or importing calendar formatting crates. Keeping
    Display minimal, unambiguous, and deterministic ensures structured diagnostics and test
    assertions remain consistent across backend, SDK, and runtime targets.

    Parameters:
    - f: Target mutable formatter receiving the rendered millisecond timestamp text.

    Returns:
    fmt::Result indicating whether writing the formatted millisecond representation succeeded.

    Business Rules Applied:
    - Renders canonical numeric UTC milliseconds with an explicit `ms` unit suffix.

    Business Impact:
    Prevents ambiguous unitless timestamps in diagnostic logs and assertion failures.

    Domain Errors:
    None - formatting failures propagate only fmt::Error from the destination sink.

    Validation Steps:
    1. Write self.unix_millis followed by `ms` directly into the formatter.

    Pre/Post Conditions:
    - Pre: Caller provides a valid mutable std::fmt::Formatter target.
    - Post: Writes decimal milliseconds plus `ms` without mutating self.

    Side Effects:
    - Writes UTF-8 characters into the caller-supplied formatter buffer.

    Performance:
    O(1) bounded integer formatting with zero heap allocations.

    Thread Safety:
    Takes an immutable &self reference; safe for concurrent formatting across threads.

    Generics:
    None - fmt declares no generic type parameters.

    Lifetimes:
    None - uses only the elided anonymous lifetime on the standard fmt::Formatter reference.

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
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}ms", self.unix_millis)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_arithmetic_is_monotonic_and_saturating() {
        let t0 = Timestamp::from_unix_millis(1_700_000_000_000);
        let t1 = t0.saturating_add_millis(250);
        assert_eq!(t1.as_unix_millis(), 1_700_000_000_250);
        assert_eq!(t1.saturating_elapsed_since(t0), 250);
        assert_eq!(t0.saturating_elapsed_since(t1), 0);
        assert_eq!(
            Timestamp::from_unix_millis(u64::MAX).saturating_add_millis(10),
            Timestamp::from_unix_millis(u64::MAX)
        );
    }
}
"####.into(),
        ),
        (
            "runtime/crates/clock/infrastructure/Cargo.toml",
            "[package]\nname = \"clock-infrastructure\"\nversion.workspace = true\nedition.workspace = true\nrust-version.workspace = true\nlicense.workspace = true\n\n[lib]\nname = \"clock_infrastructure\"\n\n[dependencies]\nclock-domain.workspace = true\n".into(),
        ),
        (
            "runtime/crates/clock/infrastructure/src/lib.rs",
            "pub mod adapters;\npub use adapters::{FixedClock, FixedSignedWallClock, FixedWallClock, StdClockError, StdWallClock, SystemClock};\n".into(),
        ),
        (
            "runtime/crates/clock/infrastructure/src/adapters/mod.rs",
            "pub mod provider;\npub use provider::{FixedSignedWallClock, FixedWallClock, StdClockError, StdWallClock};\nuse clock_domain::{ClockError, ClockPort, Timestamp};\n\n#[derive(Clone, Copy, Debug, Default)]\npub struct SystemClock { inner: StdWallClock }\nimpl SystemClock { #[inline] pub const fn new() -> Self { Self { inner: StdWallClock::new() } } }\nimpl ClockPort for SystemClock {\n    #[inline]\n    fn now(&self) -> Result<Timestamp, ClockError> {\n        self.inner.now_unix_millis().map(Timestamp::from_unix_millis).map_err(|e| match e {\n            StdClockError::BeforeUnixEpoch => ClockError::BeforeUnixEpoch,\n            StdClockError::TimestampOverflow => ClockError::TimestampOverflow,\n        })\n    }\n}\n\n#[derive(Debug)]\npub struct FixedClock { inner: FixedWallClock }\nimpl FixedClock {\n    #[inline] pub const fn new(initial: Timestamp) -> Self { Self { inner: FixedWallClock::new(initial.as_unix_millis()) } }\n    #[inline] pub fn advance_millis(&self, delta: u64) -> Timestamp { Timestamp::from_unix_millis(self.inner.advance_millis(delta)) }\n}\nimpl ClockPort for FixedClock {\n    #[inline] fn now(&self) -> Result<Timestamp, ClockError> { Ok(Timestamp::from_unix_millis(self.inner.now_unix_millis())) }\n}\n".into(),
        ),
        (
            "runtime/crates/clock/infrastructure/src/adapters/provider.rs",
            r####"//! Purpose: Implements raw operating-system and atomic fixed wall-clock millisecond
//! primitives so consumer workspaces with an existing kernel Timestamp type can adapt
//! wall-clock observation cleanly without introducing duplicate domain Timestamp types.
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

use std::fmt;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/*
Purpose: StdClockError is the dedicated low-level infrastructure error enum representing
host operating-system wall-clock observation failures before an owning adapter translates
them into a consumer workspace's domain ClockError or signed kernel timestamp fallback
policy. Separating StdClockError cleanly from domain error vocabularies ensures raw
std::time::SystemTimeError details never leak past the provider layer while preserving
exact, exhaustive distinction between pre-epoch host system clocks and 64-bit millisecond
capacity overflows with zero heap allocations, zero panics, and zero third-party
dependencies across backend, SDK, and runtime targets.

Error Categories:
- Epoch Range Failures: host system time precedes 1970-01-01T00:00:00Z (BeforeUnixEpoch).
- Numeric Overflow Failures: elapsed milliseconds exceed 64-bit integer range (TimestampOverflow).

Business Implications:
- Prevents silent epoch-zero fallback in unsigned adapters that would corrupt expiries and audit logs.
- Preserves clean translation into consumer domain error vocabularies at the adapter boundary.

Caller Implications:
- Owning infrastructure facades must map StdClockError into the workspace's ClockError or signed fallback policy.
- Domain and application crates must never import StdClockError directly.

Recovery Guidance:
- Epoch Range Failures: map to ClockError::BeforeUnixEpoch or use signed conversion when pre-epoch timestamps are valid.
- Numeric Overflow Failures: map to ClockError::TimestampOverflow and alert host operators of clock skew.

Usage Context: Returned by StdWallClock wall-clock observation methods and matched solely
inside owning infrastructure clock facades.

Variants:
- BeforeUnixEpoch: host SystemTime precedes UNIX_EPOCH during unsigned conversion.
- TimestampOverflow: elapsed or pre-epoch milliseconds exceed target 64-bit integer bounds.

Generics:
None - StdClockError declares no generic type parameters.

Lifetimes:
None - StdClockError is a Copy value enum with no lifetime parameters.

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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StdClockError {
    BeforeUnixEpoch,
    TimestampOverflow,
}

impl fmt::Display for StdClockError {
    /*
    Description: Formats this StdClockError variant into a deterministic static diagnostic
    string written directly into the caller-supplied formatter without heap allocation or
    exposure of std::time::SystemTimeError internals. Keeping provider diagnostics static
    and concise ensures adapter logs and test assertions stay predictable across all Rust
    targets.

    Purpose: Formats this StdClockError variant into a human-readable diagnostic message
    written directly to the supplied formatter without allocating temporary strings or
    exposing low-level standard-library SystemTimeError types across infrastructure
    boundaries in backend, SDK, and runtime workspaces.

    Algorithm:
    Straightforward implementation matching each StdClockError variant to its static string
    literal via Formatter::write_str.

    External Operations:
    - Pure in-memory formatting operation; performs zero operating-system or network calls.

    Data Serialization:
    Plain UTF-8 diagnostic text written directly to the formatter stream without wire encoding.

    Validation Steps:
    1. Match the active StdClockError variant exhaustively.
    2. Write the corresponding static diagnostic description to the formatter.

    Parameters:
    - f: Target mutable formatter receiving the diagnostic error message.

    Returns:
    fmt::Result indicating whether writing the error message succeeded.

    Side Effects:
    - Writes UTF-8 characters into the caller-supplied formatter buffer.

    Technical Errors:
    - std::fmt::Error: returned if the caller's formatter sink rejects the write.

    Domain Errors:
    None - Display formatting returns fmt::Result rather than domain errors.

    Retry Handling:
    None - formatting is deterministic and not retried by this method.

    Pre/Post Conditions:
    - Pre: Caller supplies a valid mutable std::fmt::Formatter sink.
    - Post: Writes exact static diagnostic text without modifying self.

    Performance:
    O(1) time and zero heap allocations using static string slices.

    Thread Safety:
    Takes an immutable &self reference; safe for concurrent calls across threads.

    Technical Standards:
    Follows standard Rust std::fmt::Display conventions with zero allocations.

    Generics:
    None - fmt declares no generic type parameters.

    Lifetimes:
    None - uses only the elided anonymous lifetime on the standard fmt::Formatter reference.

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
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BeforeUnixEpoch => f.write_str("host clock precedes Unix epoch"),
            Self::TimestampOverflow => f.write_str("host clock milliseconds overflowed u64"),
        }
    }
}

impl std::error::Error for StdClockError {}

/*
Description: StdWallClock is the zero-sized live operating-system wall-clock primitive
backed exclusively by std::time::SystemTime. It converts host wall-clock observations into
either whole unsigned 64-bit Unix epoch milliseconds or lossless floor-rounded signed
64-bit Unix epoch milliseconds without allocating heap memory, storing mutable state,
opening persistent handles, or importing any external crate. Infrastructure clock facades
wrap StdWallClock directly so backend, SDK, and runtime workspaces bridge host UTC time
into their local domain or shared-kernel clock contracts with zero runtime overhead,
deterministic pre-epoch rounding, and clean error boundaries across every supported platform.

Purpose: Zero-sized live wall-clock primitive backed by std::time::SystemTime returning
whole Unix epoch milliseconds so infrastructure facades can bridge host time into any
target's domain or kernel clock port without heap allocation or foreign domain types.

Implements:
Inherent provider struct implementing Clone, Copy, Debug, and Default; wrapped by owning
infrastructure ClockPort and shared_kernel_domain::Clock adapters.

Technical Details:
External Service: Host operating-system UTC wall clock via std::time::SystemTime.
Client Library: Rust standard library (std::time) with zero third-party crates.
Serialization: Integer Unix epoch milliseconds (u64 unsigned and i64 floor-rounded signed).
Authentication: None - host wall-clock reads require no credentials.

Integration Approach:
- Invoke SystemTime::now() on demand at each observation without background polling threads.
- Convert Duration relative to UNIX_EPOCH into checked u64 or floor-rounded i64 milliseconds.
- Surface range violations via StdClockError instead of panicking.

Performance Considerations:
Connection pooling: None - stateless zero-sized handle with no open handles or pools.
Timeout: Bounded by the host OS clock_gettime / vDSO syscall (sub-microsecond latency).
Throughput: Lock-free and zero-allocation per observation.

Error Handling:
- SystemTimeError on unsigned reads mapped to StdClockError::BeforeUnixEpoch.
- Integer narrowing failure on millisecond conversion mapped to StdClockError::TimestampOverflow.

Fields:
Zero-sized unit struct storing no runtime fields; all host time reads delegate directly to
std::time::SystemTime::now() on demand.

Methods:
- new() -> Self: constructs a zero-sized StdWallClock handle.
- now_unix_millis(&self) -> Result<u64, StdClockError>: reads unsigned Unix epoch milliseconds.
- system_time_to_unix_millis_signed(SystemTime) -> Result<i64, StdClockError>: pure floor-rounded signed conversion.
- now_unix_millis_signed(&self) -> Result<i64, StdClockError>: reads floor-rounded signed Unix epoch milliseconds.

Generics:
None - StdWallClock declares no generic type parameters.

Lifetimes:
None - StdWallClock is a zero-sized Copy unit struct with no lifetime parameters.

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
#[derive(Clone, Copy, Debug, Default)]
pub struct StdWallClock;

impl StdWallClock {
    /*
    Description: Constructs a zero-sized live StdWallClock provider handle ready to observe
    host operating-system UTC time through std::time::SystemTime without allocating heap
    memory, opening operating-system descriptors, or storing mutable state. Marking this
    constructor const and inline allows infrastructure facades and composition roots across
    all targets to initialize live clocks statically with zero runtime cost.

    Purpose: Constructs a zero-sized live StdWallClock primitive ready to read host
    operating-system time without allocating memory, caching mutable state, or opening
    operating-system handles during composition-root assembly.

    Algorithm:
    Straightforward implementation returning the zero-sized Self unit value.

    External Operations:
    - Pure in-memory const construction; performs zero operating-system clock calls.

    Data Serialization:
    Native zero-sized unit handle construction requiring no wire or text serialization.

    Validation Steps:
    1. Return the stateless zero-sized StdWallClock unit handle.

    Parameters:
    None - this constructor takes no arguments.

    Returns:
    Self representing the constructed zero-sized live StdWallClock primitive.

    Side Effects:
    Pure const initialization with zero mutation to process, heap, or system state.

    Technical Errors:
    - Infallible const unit-struct construction; no technical failure modes exist.

    Domain Errors:
    None - this constructor is infallible and returns Self directly.

    Retry Handling:
    None - infallible zero-cost constructor requires no retry logic.

    Pre/Post Conditions:
    - Pre: None.
    - Post: Returns a valid stateless StdWallClock handle ready for concurrent reads.

    Performance:
    O(1) zero-size, zero-instruction const initialization.

    Thread Safety:
    Stateless Copy type; safe to construct and share across any number of threads.

    Technical Standards:
    Uses Rust const fn and #[must_use] with zero external dependencies.

    Generics:
    None - new declares no generic type parameters.

    Lifetimes:
    None - new introduces no lifetime parameters.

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
    #[must_use]
    #[inline]
    pub const fn new() -> Self {
        Self
    }

    /*
    Description: Reads the current host operating-system UTC wall clock via
    std::time::SystemTime::now() and converts the elapsed duration since UNIX_EPOCH into
    whole unsigned 64-bit milliseconds. Whenever the host clock sits before the Unix epoch
    or exceeds unsigned 64-bit millisecond bounds, it returns an explicit StdClockError
    variant instead of panicking so owning infrastructure adapters map failures cleanly.

    Purpose: Reads the host operating-system wall clock via std::time::SystemTime and
    converts the duration since UNIX_EPOCH into whole unsigned 64-bit milliseconds so
    infrastructure adapters translate host time without panicking.

    Algorithm:
    1. Call SystemTime::now().duration_since(UNIX_EPOCH).
    2. Map pre-epoch SystemTimeError to StdClockError::BeforeUnixEpoch.
    3. Narrow elapsed.as_millis() via u64::try_from, mapping overflow to TimestampOverflow.

    External Operations:
    - Reads the host operating-system wall clock via std::time::SystemTime::now().

    Data Serialization:
    Returns a native u64 Unix epoch millisecond count directly without wire serialization.

    Validation Steps:
    1. Verify the host instant is at or after UNIX_EPOCH.
    2. Verify whole milliseconds fit strictly within u64 bounds.

    Parameters:
    None - takes only the shared &self receiver reference.

    Returns:
    Result<u64, StdClockError> holding whole UTC Unix epoch milliseconds.

    Errors:
    Returns StdClockError::BeforeUnixEpoch or StdClockError::TimestampOverflow when the host clock is out of range.

    Side Effects:
    Read-only operating-system wall-clock query producing zero state mutations.

    Technical Errors:
    - StdClockError::BeforeUnixEpoch: host clock returned a SystemTime prior to UNIX_EPOCH.
    - StdClockError::TimestampOverflow: elapsed milliseconds exceeded u64::MAX.

    Domain Errors:
    None - provider returns StdClockError; owning facades translate to domain ClockError.

    Retry Handling:
    None - caller or application boundary decides whether to retry after host clock sync.

    Pre/Post Conditions:
    - Pre: Host operating system provides a readable wall clock.
    - Post: Returns whole UTC milliseconds since UNIX_EPOCH or an explicit StdClockError.

    Performance:
    O(1) time and zero heap allocations; single OS clock_gettime / vDSO read.

    Thread Safety:
    Stateless &self method; safe for concurrent invocation across threads.

    Technical Standards:
    Uses checked u64::try_from narrowing with zero unchecked casts or unwrap calls.

    Generics:
    None - now_unix_millis declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    #[inline]
    pub fn now_unix_millis(&self) -> Result<u64, StdClockError> {
        let elapsed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| StdClockError::BeforeUnixEpoch)?;
        u64::try_from(elapsed.as_millis()).map_err(|_| StdClockError::TimestampOverflow)
    }

    /*
    Description: Converts any std::time::SystemTime instant into signed 64-bit whole Unix
    epoch milliseconds using exact floor rounding toward negative infinity. Post-epoch
    instants truncate sub-millisecond nanoseconds downward toward zero as usual, while any
    pre-epoch instant carrying non-zero sub-millisecond nanoseconds rounds down by one
    millisecond so instants such as one nanosecond before UNIX_EPOCH evaluate cleanly to -1
    rather than collapsing to 0.

    Purpose: Converts a std::time::SystemTime instant into signed 64-bit whole Unix epoch
    milliseconds rounded strictly toward negative infinity (floor), ensuring instants like
    one nanosecond before UNIX_EPOCH produce -1 instead of truncating toward zero to 0.

    Algorithm:
    1. Measure instant.duration_since(UNIX_EPOCH).
    2. For Ok(elapsed), narrow elapsed.as_millis() to i64 via checked try_from.
    3. For Err(before), compute whole milliseconds plus 1 when subsec_nanos % 1_000_000 > 0.
    4. Map exact i64::MAX + 1 magnitude to i64::MIN; otherwise negate checked i64 magnitude.

    External Operations:
    - Pure in-memory conversion over the caller-supplied SystemTime; performs zero OS calls.

    Data Serialization:
    Produces a native floor-rounded signed i64 Unix epoch millisecond count without wire encoding.

    Validation Steps:
    1. Check checked_add when adding the sub-millisecond floor carry on pre-epoch durations.
    2. Check signed 64-bit range boundaries including exact i64::MIN representation.

    Parameters:
    - instant: Host SystemTime instant converted relative to UNIX_EPOCH.

    Returns:
    Result<i64, StdClockError> holding floor-rounded signed UTC Unix epoch milliseconds.

    Errors:
    Returns StdClockError::TimestampOverflow when the instant exceeds signed 64-bit millisecond range.

    Side Effects:
    Pure deterministic arithmetic conversion producing zero state changes or I/O.

    Technical Errors:
    - StdClockError::TimestampOverflow: instant falls outside representable i64 millisecond range.

    Domain Errors:
    None - provider returns StdClockError; owning facades handle kernel fallback policy.

    Retry Handling:
    None - pure deterministic function requires no retry handling.

    Pre/Post Conditions:
    - Pre: Caller provides any valid std::time::SystemTime value.
    - Post: Returns floor((instant - UNIX_EPOCH) / 1ms) as i64 or TimestampOverflow.

    Performance:
    O(1) arithmetic with zero heap allocations and zero system calls.

    Thread Safety:
    Pure stateless associated function; safe for concurrent calls from any thread.

    Technical Standards:
    Enforces exact floor-toward-negative-infinity rounding and checked i64 conversion.

    Generics:
    None - system_time_to_unix_millis_signed declares no generic type parameters.

    Lifetimes:
    None - system_time_to_unix_millis_signed introduces no lifetime parameters.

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
    #[inline]
    pub fn system_time_to_unix_millis_signed(instant: SystemTime) -> Result<i64, StdClockError> {
        match instant.duration_since(UNIX_EPOCH) {
            Ok(elapsed) => {
                i64::try_from(elapsed.as_millis()).map_err(|_| StdClockError::TimestampOverflow)
            }
            Err(before) => {
                let dur: Duration = before.duration();
                let whole_ms = dur.as_millis();
                let extra_ns = dur.subsec_nanos() % 1_000_000;
                // Floor toward -infinity: any sub-millisecond fraction before UNIX_EPOCH rounds down by 1 ms.
                let mag = whole_ms
                    .checked_add(u128::from(extra_ns > 0))
                    .ok_or(StdClockError::TimestampOverflow)?;
                if mag == (i64::MAX as u128) + 1 {
                    Ok(i64::MIN)
                } else {
                    i64::try_from(mag)
                        .map(|positive| -positive)
                        .map_err(|_| StdClockError::TimestampOverflow)
                }
            }
        }
    }

    /*
    Description: Reads the host operating-system UTC wall clock via std::time::SystemTime::now()
    and delegates conversion to system_time_to_unix_millis_signed so shared-kernel Timestamp(i64)
    adapters receive exact floor-rounded signed Unix epoch milliseconds. Both post-epoch and
    fractional pre-epoch instants remain lossless without truncating sub-millisecond negative
    durations toward zero or leaking standard-library error types.

    Purpose: Reads the host operating-system wall clock via std::time::SystemTime and
    converts the signed duration relative to UNIX_EPOCH into floor-rounded signed 64-bit
    Unix milliseconds so kernel Timestamp(i64) adapters preserve post-epoch and fractional
    pre-epoch instants cleanly without truncating sub-millisecond negatives toward zero.

    Algorithm:
    Straightforward implementation delegating SystemTime::now() directly into
    Self::system_time_to_unix_millis_signed.

    External Operations:
    - Reads the host operating-system wall clock via std::time::SystemTime::now().

    Data Serialization:
    Returns a native floor-rounded signed i64 Unix epoch millisecond value without wire encoding.

    Validation Steps:
    1. Read current host SystemTime.
    2. Validate signed 64-bit millisecond range via system_time_to_unix_millis_signed.

    Parameters:
    None - takes only the shared &self receiver reference.

    Returns:
    Result<i64, StdClockError> holding floor-rounded signed UTC Unix epoch milliseconds.

    Errors:
    Returns StdClockError::TimestampOverflow when the host clock exceeds signed 64-bit millisecond range.

    Side Effects:
    Read-only host wall-clock observation producing zero state mutations.

    Technical Errors:
    - StdClockError::TimestampOverflow: host clock lies outside representable i64 milliseconds.

    Domain Errors:
    None - provider returns StdClockError; owning facades apply target-specific mapping.

    Retry Handling:
    None - read-only wall-clock observation performs no automatic retries.

    Pre/Post Conditions:
    - Pre: Host operating system provides a readable wall clock.
    - Post: Returns floor-rounded signed Unix epoch milliseconds or TimestampOverflow.

    Performance:
    O(1) time and zero heap allocations; single host OS wall-clock query.

    Thread Safety:
    Stateless &self method; safe for concurrent invocation across threads.

    Technical Standards:
    Uses checked signed floor conversion with zero panics or external crates.

    Generics:
    None - now_unix_millis_signed declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    #[inline]
    pub fn now_unix_millis_signed(&self) -> Result<i64, StdClockError> {
        Self::system_time_to_unix_millis_signed(SystemTime::now())
    }
}

/*
Description: FixedWallClock is a thread-safe atomic deterministic unsigned wall-clock
primitive engineered specifically for unit and integration testing across backend, SDK,
and runtime workspaces. Backed by a single private AtomicU64 counter accessed strictly
with sequentially consistent memory ordering, it delivers lock-free timestamp reads and
saturating compare-and-exchange millisecond advancement so time-sensitive workflows,
lease expiries, cache TTLs, and retry backoffs execute deterministically and reproducibly
across concurrent threads without sleeping, mutating global test fixtures, allocating
heap memory, importing third-party crates, or consulting ambient host system clocks.

Purpose: Thread-safe atomic deterministic wall-clock primitive for unit and integration
testing, exposing lock-free reads and saturating monotonic millisecond increments so
time-sensitive workflows stay reproducible without sleeping or mutating global state.

Implements:
Inherent atomic test primitive implementing Debug, Send, and Sync; wrapped by owning
infrastructure FixedClock adapters.

Technical Details:
External Service: None - pure in-memory atomic simulation primitive for deterministic tests.
Client Library: Rust standard library (std::sync::atomic::AtomicU64) with zero external crates.
Serialization: Unsigned 64-bit Unix epoch milliseconds held in memory.
Authentication: None - in-memory test primitive requires no authentication.

Integration Approach:
- Seed an initial unsigned Unix epoch millisecond value at construction time.
- Read simulated wall time lock-free via SeqCst atomic load.
- Advance simulated time monotonically via a saturating compare-and-exchange loop.

Performance Considerations:
Connection pooling: None - single inline AtomicU64 word with zero heap allocation.
Timeout: None - lock-free atomic operations complete in nanoseconds.
Throughput: Contention-free reads and bounded CAS retries under concurrent test updates.

Error Handling:
- Arithmetic overflow on advance_millis saturates cleanly at u64::MAX without panicking.

Fields:
- current_millis: private AtomicU64 storing the current simulated UTC millisecond timestamp.

Methods:
- new(u64) -> Self: initializes the atomic unsigned clock at initial_millis.
- now_unix_millis(&self) -> u64: loads the current simulated unsigned millisecond timestamp.
- advance_millis(&self, u64) -> u64: atomically advances simulated time saturated at u64::MAX.

Generics:
None - FixedWallClock declares no generic type parameters.

Lifetimes:
None - FixedWallClock owns its AtomicU64 counter with no lifetime parameters.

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
#[derive(Debug)]
pub struct FixedWallClock {
    current_millis: AtomicU64,
}

impl FixedWallClock {
    /*
    Description: Constructs a deterministic atomic FixedWallClock primitive seeded at the
    caller's exact unsigned Unix epoch millisecond value. Because initialization is const
    and stores only a single AtomicU64 counter with zero heap allocations, test suites across
    backend, SDK, and runtime crates can instantiate isolated deterministic clocks cheaply
    without touching ambient operating-system time or sharing global fixtures.

    Purpose: Constructs a deterministic atomic FixedWallClock primitive initialized to the
    supplied Unix epoch millisecond count so test harnesses simulate monotonic time across
    threads without touching host operating-system clocks.

    Algorithm:
    Straightforward implementation wrapping initial_millis inside AtomicU64::new.

    External Operations:
    - Pure in-memory AtomicU64 initialization; performs zero operating-system calls.

    Data Serialization:
    Stores raw unsigned u64 Unix epoch milliseconds directly in memory without wire encoding.

    Validation Steps:
    1. Accept any valid u64 initial timestamp without fallible checks.

    Parameters:
    - initial_millis: Starting UTC Unix epoch millisecond timestamp for simulation.

    Returns:
    Self representing the initialized deterministic FixedWallClock primitive.

    Side Effects:
    Allocates no heap memory and initializes only the newly returned owned instance.

    Technical Errors:
    - Infallible in-memory const constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: Caller supplies the desired starting unsigned millisecond timestamp.
    - Post: Immediate call to now_unix_millis returns initial_millis.

    Performance:
    O(1) const initialization with zero heap allocations.

    Thread Safety:
    Constructs an owned Send + Sync instance safe to share across threads via Arc.

    Technical Standards:
    Uses Rust std::sync::atomic::AtomicU64 with const fn and #[must_use].

    Generics:
    None - new declares no generic type parameters.

    Lifetimes:
    None - new introduces no lifetime parameters.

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
    #[must_use]
    #[inline]
    pub const fn new(initial_millis: u64) -> Self {
        Self {
            current_millis: AtomicU64::new(initial_millis),
        }
    }

    /*
    Description: Loads the current simulated unsigned UTC Unix epoch millisecond timestamp
    from the internal AtomicU64 counter using sequentially consistent atomic ordering. Using
    Ordering::SeqCst ensures every concurrent test thread observes a single global linear
    progression of simulated wall-clock time immediately after another thread calls
    advance_millis without locks or operating-system calls.

    Purpose: Loads the current simulated UTC Unix epoch millisecond timestamp using
    sequentially consistent atomic ordering so concurrent test threads observe a single
    linear progression of simulated wall-clock time.

    Algorithm:
    Straightforward implementation calling self.current_millis.load(Ordering::SeqCst).

    External Operations:
    - Pure in-memory AtomicU64 read; performs zero operating-system or network calls.

    Data Serialization:
    Returns the raw unsigned u64 millisecond timestamp directly without wire encoding.

    Validation Steps:
    1. Perform a sequentially consistent atomic load of current_millis.

    Parameters:
    None - takes only the shared &self receiver reference.

    Returns:
    u64 holding the current simulated UTC Unix epoch millisecond timestamp.

    Side Effects:
    Read-only atomic memory load producing zero state mutations.

    Technical Errors:
    - Infallible lock-free atomic load; no technical failure modes exist.

    Domain Errors:
    None - returns u64 directly without domain error states.

    Retry Handling:
    None - single lock-free atomic load requires no retries.

    Pre/Post Conditions:
    - Pre: Self is an initialized FixedWallClock instance.
    - Post: Returns the latest committed simulated unsigned millisecond timestamp.

    Performance:
    O(1) single atomic load instruction with zero allocations.

    Thread Safety:
    Lock-free SeqCst load; safe for concurrent calls from any number of threads.

    Technical Standards:
    Uses Ordering::SeqCst for linearizable multi-threaded test observation.

    Generics:
    None - now_unix_millis declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    #[must_use]
    #[inline]
    pub fn now_unix_millis(&self) -> u64 {
        self.current_millis.load(Ordering::SeqCst)
    }

    /*
    Description: Atomically advances the simulated unsigned wall clock by a millisecond delta
    using a compare-and-exchange loop with saturating unsigned addition. Unlike unchecked
    fetch_add, saturating compare-and-exchange guarantees concurrent test increments clamp
    cleanly at u64::MAX without ever wrapping around to zero or panicking under extreme
    boundary tests across backend, SDK, and runtime suites.

    Purpose: Atomically advances the simulated wall clock by a millisecond delta using a
    saturating compare-and-exchange loop so concurrent test increments clamp cleanly at
    u64::MAX without ever wrapping or panicking.

    Algorithm:
    1. Load prev with Ordering::SeqCst.
    2. Compute next = prev.saturating_add(delta_millis).
    3. Attempt compare_exchange(prev, next, SeqCst, SeqCst); retry with observed value on contention.

    External Operations:
    - Pure in-memory AtomicU64 compare-and-exchange; performs zero operating-system calls.

    Data Serialization:
    Returns the updated raw unsigned u64 millisecond timestamp directly without wire encoding.

    Validation Steps:
    1. Apply saturating_add so the counter never overflows or wraps past u64::MAX.

    Parameters:
    - delta_millis: Millisecond duration added monotonically to the simulated clock.

    Returns:
    u64 holding the newly updated simulated UTC Unix epoch millisecond timestamp.

    Side Effects:
    - Atomically advances self.current_millis forward by delta_millis (clamped at u64::MAX).

    Technical Errors:
    - Infallible saturating atomic CAS loop; no technical failure modes exist.

    Domain Errors:
    None - returns u64 directly without domain error states.

    Retry Handling:
    Loops strictly on compare_exchange contention until the atomic update succeeds.

    Pre/Post Conditions:
    - Pre: Caller provides a non-negative millisecond duration.
    - Post: Stored timestamp is monotonically >= prior value and <= u64::MAX.

    Performance:
    O(1) uncontended lock-free CAS with zero heap allocations.

    Thread Safety:
    Linearizable SeqCst compare-and-exchange; safe for concurrent mutation across threads.

    Technical Standards:
    Uses saturating compare_exchange to eliminate unsigned wrap-around hazards.

    Generics:
    None - advance_millis declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    #[inline]
    pub fn advance_millis(&self, delta_millis: u64) -> u64 {
        let mut prev = self.current_millis.load(Ordering::SeqCst);
        loop {
            let next = prev.saturating_add(delta_millis);
            match self.current_millis.compare_exchange(
                prev,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return next,
                Err(actual) => prev = actual,
            }
        }
    }
}

/*
Description: FixedSignedWallClock is a thread-safe atomic deterministic signed wall-clock
primitive engineered specifically for consumer workspaces whose shared-kernel Timestamp
stores signed 64-bit Unix epoch milliseconds. Backed by a single private AtomicI64
counter accessed strictly with sequentially consistent memory ordering, it preserves
negative pre-1970 timestamps losslessly while supporting saturating monotonic unsigned
millisecond increments cleanly across the Unix epoch boundary so historical dates, lease
expiries, and cross-epoch transitions execute reproducibly without locks, heap
allocations, external crates, global fixtures, or ambient operating-system clock
dependency across backend, SDK, and runtime test suites.

Purpose: Thread-safe atomic signed deterministic wall-clock primitive for workspaces whose
kernel Timestamp uses signed 64-bit Unix epoch milliseconds, preserving negative pre-epoch
timestamps losslessly alongside saturating monotonic millisecond increments across threads.

Implements:
Inherent signed atomic test primitive implementing Debug, Send, and Sync; wrapped by
owning shared-kernel infrastructure FixedClock adapters.

Technical Details:
External Service: None - pure in-memory atomic simulation primitive for deterministic tests.
Client Library: Rust standard library (std::sync::atomic::AtomicI64) with zero external crates.
Serialization: Signed 64-bit Unix epoch milliseconds held in memory.
Authentication: None - in-memory test primitive requires no authentication.

Integration Approach:
- Seed any signed i64 Unix epoch millisecond value including negative pre-epoch instants.
- Read simulated wall time lock-free via SeqCst atomic load.
- Advance monotonically by unsigned milliseconds using saturating_add_unsigned in a CAS loop.

Performance Considerations:
Connection pooling: None - single inline AtomicI64 word with zero heap allocation.
Timeout: None - lock-free atomic operations complete in nanoseconds.
Throughput: Contention-free reads and bounded CAS retries under concurrent test updates.

Error Handling:
- Arithmetic overflow on advance_millis saturates cleanly at i64::MAX without wrapping or panicking.

Fields:
- current_millis: private AtomicI64 storing the current simulated signed UTC millisecond timestamp.

Methods:
- new(i64) -> Self: initializes the signed atomic clock at initial_millis.
- now_unix_millis(&self) -> i64: loads the current simulated signed millisecond timestamp.
- advance_millis(&self, u64) -> i64: atomically advances simulated time saturated at i64::MAX.

Generics:
None - FixedSignedWallClock declares no generic type parameters.

Lifetimes:
None - FixedSignedWallClock owns its AtomicI64 counter with no lifetime parameters.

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
#[derive(Debug)]
pub struct FixedSignedWallClock {
    current_millis: AtomicI64,
}

impl FixedSignedWallClock {
    /*
    Description: Constructs a deterministic signed atomic FixedSignedWallClock primitive
    seeded at an exact signed 64-bit Unix epoch millisecond value. Because the counter stores
    any i64 value verbatim without clamping negatives to zero, backend and kernel test suites
    verify pre-epoch historical timestamps, epoch crossings, and post-epoch deadlines
    deterministically with zero heap allocations and zero host clock calls.

    Purpose: Constructs a deterministic signed atomic FixedSignedWallClock primitive
    initialized to an exact signed 64-bit Unix epoch millisecond value, preserving both
    negative pre-epoch and positive post-epoch timestamps cleanly for kernel tests.

    Algorithm:
    Straightforward implementation wrapping initial_millis inside AtomicI64::new.

    External Operations:
    - Pure in-memory AtomicI64 initialization; performs zero operating-system calls.

    Data Serialization:
    Stores raw signed i64 Unix epoch milliseconds directly in memory without wire encoding.

    Validation Steps:
    1. Accept any valid i64 initial timestamp including negative pre-epoch instants.

    Parameters:
    - initial_millis: Exact signed UTC Unix epoch millisecond timestamp for simulation.

    Returns:
    Self representing the initialized deterministic FixedSignedWallClock primitive.

    Side Effects:
    Allocates no heap memory and initializes only the newly returned owned instance.

    Technical Errors:
    - Infallible in-memory const constructor; no technical failure modes exist.

    Domain Errors:
    None - infallible constructor returns Self directly.

    Retry Handling:
    None - infallible constructor requires no retries.

    Pre/Post Conditions:
    - Pre: Caller supplies any starting signed i64 Unix epoch millisecond value.
    - Post: Immediate call to now_unix_millis returns initial_millis verbatim.

    Performance:
    O(1) const initialization with zero heap allocations.

    Thread Safety:
    Constructs an owned Send + Sync instance safe to share across threads via Arc.

    Technical Standards:
    Uses Rust std::sync::atomic::AtomicI64 with const fn and #[must_use].

    Generics:
    None - new declares no generic type parameters.

    Lifetimes:
    None - new introduces no lifetime parameters.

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
    #[must_use]
    #[inline]
    pub const fn new(initial_millis: i64) -> Self {
        Self {
            current_millis: AtomicI64::new(initial_millis),
        }
    }

    /*
    Description: Loads the current simulated signed UTC Unix epoch millisecond timestamp
    from the internal AtomicI64 counter using sequentially consistent atomic ordering. Using
    Ordering::SeqCst guarantees all concurrent kernel test threads observe a single coherent
    signed timeline including negative pre-epoch timestamps immediately after updates via
    advance_millis without locks or operating-system calls.

    Purpose: Loads the current simulated signed UTC Unix epoch millisecond timestamp using
    sequentially consistent atomic ordering so concurrent test threads observe a single
    linear progression of simulated kernel wall-clock timestamps without race conditions.

    Algorithm:
    Straightforward implementation calling self.current_millis.load(Ordering::SeqCst).

    External Operations:
    - Pure in-memory AtomicI64 read; performs zero operating-system or network calls.

    Data Serialization:
    Returns the raw signed i64 millisecond timestamp directly without wire encoding.

    Validation Steps:
    1. Perform a sequentially consistent atomic load of current_millis.

    Parameters:
    None - takes only the shared &self receiver reference.

    Returns:
    i64 holding the current simulated signed UTC Unix epoch millisecond timestamp.

    Side Effects:
    Read-only atomic memory load producing zero state mutations.

    Technical Errors:
    - Infallible lock-free atomic load; no technical failure modes exist.

    Domain Errors:
    None - returns i64 directly without domain error states.

    Retry Handling:
    None - single lock-free atomic load requires no retries.

    Pre/Post Conditions:
    - Pre: Self is an initialized FixedSignedWallClock instance.
    - Post: Returns the latest committed signed millisecond timestamp verbatim.

    Performance:
    O(1) single atomic load instruction with zero allocations.

    Thread Safety:
    Lock-free SeqCst load; safe for concurrent calls from any number of threads.

    Technical Standards:
    Uses Ordering::SeqCst for linearizable multi-threaded test observation.

    Generics:
    None - now_unix_millis declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    #[must_use]
    #[inline]
    pub fn now_unix_millis(&self) -> i64 {
        self.current_millis.load(Ordering::SeqCst)
    }

    /*
    Description: Atomically advances this signed deterministic wall clock monotonically by
    an unsigned millisecond duration using Rust's saturating_add_unsigned inside a
    compare-and-exchange loop. Concurrent increments cross from negative pre-epoch instants
    through zero into positive post-epoch timestamps cleanly and clamp safely at i64::MAX
    without signed overflow, wrap-around, or panics in boundary tests.

    Purpose: Atomically advances this signed deterministic wall clock by an unsigned
    millisecond delta using saturating signed arithmetic so concurrent increments cross
    the Unix epoch smoothly and clamp cleanly at i64::MAX without overflow or panics.

    Algorithm:
    1. Load prev with Ordering::SeqCst.
    2. Compute next = prev.saturating_add_unsigned(delta_millis).
    3. Attempt compare_exchange(prev, next, SeqCst, SeqCst); retry with observed value on contention.

    External Operations:
    - Pure in-memory AtomicI64 compare-and-exchange; performs zero operating-system calls.

    Data Serialization:
    Returns the updated raw signed i64 millisecond timestamp directly without wire encoding.

    Validation Steps:
    1. Apply saturating_add_unsigned so signed timestamps never overflow past i64::MAX.

    Parameters:
    - delta_millis: Unsigned millisecond duration added monotonically to this simulated clock.

    Returns:
    i64 holding the newly updated simulated signed UTC Unix epoch millisecond timestamp.

    Side Effects:
    - Atomically advances self.current_millis forward by delta_millis (clamped at i64::MAX).

    Technical Errors:
    - Infallible saturating atomic CAS loop; no technical failure modes exist.

    Domain Errors:
    None - returns i64 directly without domain error states.

    Retry Handling:
    Loops strictly on compare_exchange contention until the atomic update succeeds.

    Pre/Post Conditions:
    - Pre: Caller provides an unsigned millisecond delta.
    - Post: Stored timestamp is monotonically >= prior value and <= i64::MAX.

    Performance:
    O(1) uncontended lock-free CAS with zero heap allocations.

    Thread Safety:
    Linearizable SeqCst compare-and-exchange; safe for concurrent mutation across threads.

    Technical Standards:
    Uses saturating_add_unsigned inside compare_exchange for overflow-safe epoch crossing.

    Generics:
    None - advance_millis declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    #[inline]
    pub fn advance_millis(&self, delta_millis: u64) -> i64 {
        let mut prev = self.current_millis.load(Ordering::SeqCst);
        loop {
            let next = prev.saturating_add_unsigned(delta_millis);
            match self.current_millis.compare_exchange(
                prev,
                next,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return next,
                Err(actual) => prev = actual,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_primitive_returns_post_2020_millis() {
        let now = StdWallClock::new().now_unix_millis().expect("system time");
        assert!(now > 1_577_836_800_000);
        let signed = StdWallClock::new()
            .now_unix_millis_signed()
            .expect("signed system time");
        assert!(signed > 1_577_836_800_000);
    }

    #[test]
    fn fixed_primitive_advances_atomically_and_saturates() {
        let clock = FixedWallClock::new(1_000);
        assert_eq!(clock.now_unix_millis(), 1_000);
        assert_eq!(clock.advance_millis(500), 1_500);
        assert_eq!(clock.now_unix_millis(), 1_500);
        let max_clock = FixedWallClock::new(u64::MAX - 5);
        assert_eq!(max_clock.advance_millis(100), u64::MAX);
    }

    #[test]
    fn signed_conversion_floors_fractional_pre_epoch_instants_toward_negative_infinity() {
        assert_eq!(
            StdWallClock::system_time_to_unix_millis_signed(UNIX_EPOCH),
            Ok(0)
        );
        assert_eq!(
            StdWallClock::system_time_to_unix_millis_signed(UNIX_EPOCH + Duration::from_nanos(1)),
            Ok(0)
        );
        assert_eq!(
            StdWallClock::system_time_to_unix_millis_signed(UNIX_EPOCH - Duration::from_nanos(1)),
            Ok(-1)
        );
        assert_eq!(
            StdWallClock::system_time_to_unix_millis_signed(UNIX_EPOCH - Duration::from_millis(1)),
            Ok(-1)
        );
        assert_eq!(
            StdWallClock::system_time_to_unix_millis_signed(
                UNIX_EPOCH - Duration::from_millis(1) - Duration::from_nanos(1)
            ),
            Ok(-2)
        );
        assert_eq!(
            StdWallClock::system_time_to_unix_millis_signed(
                UNIX_EPOCH - Duration::from_millis(1500)
            ),
            Ok(-1500)
        );
    }

    #[test]
    fn fixed_signed_primitive_preserves_negative_pre_epoch_timestamps() {
        let clock = FixedSignedWallClock::new(-5_000);
        assert_eq!(clock.now_unix_millis(), -5_000);
        assert_eq!(clock.advance_millis(2_000), -3_000);
        assert_eq!(clock.advance_millis(4_000), 1_000);
        let max_clock = FixedSignedWallClock::new(i64::MAX - 5);
        assert_eq!(max_clock.advance_millis(100), i64::MAX);
    }
}
"####.into(),
        ),
    ];

    let mut dist_digests = Vec::new();
    for (rel, body) in &files {
        write_file(&repo_dir.join(rel), body);
        dist_digests.push(((*rel).to_string(), sha256_hex(body.as_bytes())));
    }
    let dist_tree = canonical_manifest_sha(&dist_digests);

    run_git(&repo_dir, &["init", "-q"]);
    run_git(&repo_dir, &["config", "user.name", "Rusty"]);
    run_git(
        &repo_dir,
        &[
            "config",
            "user.email",
            "5301274+mikhilraj@users.noreply.github.com",
        ],
    );
    run_git(&repo_dir, &["add", "."]);
    run_git(&repo_dir, &["commit", "-q", "-m", "feat: clean export"]);
    let rev = run_git(&repo_dir, &["rev-parse", "HEAD"]);
    (repo_dir, rev, dist_digests, dist_tree)
}

/// Builds an external catalog layer pointing at the self-contained offline clock distribution.
fn write_external_clock_catalog(
    dir: &Path,
    version: &str,
    dist_repo: &Path,
    rev: &str,
    dist_digests: &[(String, String)],
    dist_tree_sha: &str,
) -> PathBuf {
    let cat_dir = dir.join(format!("ext-catalog-{version}"));
    let tpl_src = stack_root().join("catalog/templates/rust-clock");
    let tpl_dest = cat_dir.join("templates/rust-clock");
    fs::create_dir_all(&tpl_dest).unwrap();

    let mut tpl_digests = Vec::new();
    let mut tpl_names: Vec<String> = fs::read_dir(&tpl_src)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    tpl_names.sort();
    for name in tpl_names {
        let bytes = fs::read(tpl_src.join(&name)).unwrap();
        fs::write(tpl_dest.join(&name), &bytes).unwrap();
        tpl_digests.push((name, sha256_hex(&bytes)));
    }
    let tpl_tree_sha = canonical_manifest_sha(&tpl_digests);

    let mut manifest = format!(
        r#"schema_version = 1
id = "rust-clock"
version = "{version}"
title = "Hexagonal UTC Wall Clock"
summary = "Zero-dep wall clock and deterministic FixedClock."
category = "clock"
capability = "clock"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "std"
targets = ["rust-backend", "rust-sdk", "rust-runtime"]
msrv = "1.89"
license = "Apache-2.0"
availability = "installable"
features = ["wall-clock", "fixed-test-clock", "kernel-reuse"]
tags = ["clock", "time", "timestamp"]
requires_blocks = []
wraps_external = []
incompatible_external_owners = []
supported_modes = ["reference", "copy"]
default_mode = "reference"
reuse_kernel_port = true

[target_slots]
rust-backend = "time"
rust-runtime = "clock"
rust-sdk = "clock"

[provenance]
repo = "file://{repo}"
subdir = "."
tag = "v{version}"
rev = "{rev}"
distribution_tree_sha256 = "{dist_tree_sha}"
templates_dir = "templates/rust-clock"
templates_tree_sha256 = "{tpl_tree_sha}"
notice_path = "NOTICE"
update_policy = "pinned"

[reference]
package_name = "hachi-clock"
package_version = "{version}"
default_features = false
optional_features = []

[reference.target_gated_features]

[[reference.facade_files]]
source = "ref_lib.rs"
dest = "src/lib.rs"

[[reference.facade_files]]
source = "ref_adapters_mod.rs"
dest = "src/adapters/mod.rs"

[[reference.facade_files]]
source = "ref_facade.rs"
dest = "src/adapters/facade.rs"

[[reference.kernel_facade_files]]
source = "ref_lib.rs"
dest = "src/lib.rs"

[[reference.kernel_facade_files]]
source = "ref_adapters_mod.rs"
dest = "src/adapters/mod.rs"

[[reference.kernel_facade_files]]
source = "ref_kernel_facade.rs"
dest = "src/adapters/facade.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/lib.rs"
dest = "src/lib.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/errors/mod.rs"
dest = "src/errors/mod.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/errors/clock_error.rs"
dest = "src/errors/clock_error.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/interfaces/mod.rs"
dest = "src/interfaces/mod.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/interfaces/clock_port.rs"
dest = "src/interfaces/clock_port.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/models/mod.rs"
dest = "src/models/mod.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/models/timestamp.rs"
dest = "src/models/timestamp.rs"

[[copy_files]]
from = "template"
source = "copy_lib.rs"
dest = "src/lib.rs"

[[copy_files]]
from = "template"
source = "copy_adapters_mod.rs"
dest = "src/adapters/mod.rs"

[[copy_files]]
from = "template"
source = "copy_facade.rs"
dest = "src/adapters/facade.rs"

[[copy_files]]
from = "distribution"
source = "runtime/crates/clock/infrastructure/src/adapters/provider.rs"
dest = "src/adapters/provider.rs"

[[kernel_copy_files]]
from = "template"
source = "copy_lib.rs"
dest = "src/lib.rs"

[[kernel_copy_files]]
from = "template"
source = "copy_adapters_mod.rs"
dest = "src/adapters/mod.rs"

[[kernel_copy_files]]
from = "template"
source = "copy_kernel_facade.rs"
dest = "src/adapters/facade.rs"

[[kernel_copy_files]]
from = "distribution"
source = "runtime/crates/clock/infrastructure/src/adapters/provider.rs"
dest = "src/adapters/provider.rs"
"#,
        repo = dist_repo.display()
    );

    for (p, h) in &tpl_digests {
        manifest.push_str(&format!(
            "\n[[template_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
        ));
    }
    for (p, h) in dist_digests {
        manifest.push_str(&format!(
            "\n[[distribution_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
        ));
    }
    write_file(&cat_dir.join("blocks/rust-clock.toml"), &manifest);
    cat_dir
}

/// Minimal stdio JSON-RPC MCP client for real subprocess testing.
struct McpClient {
    child: Child,
    reader: BufReader<std::process::ChildStdout>,
    next_id: u64,
}

impl McpClient {
    fn spawn() -> Self {
        Self::spawn_with_args(&["mcp", "--offline"])
    }

    fn spawn_online() -> Self {
        Self::spawn_with_args(&["mcp"])
    }

    fn spawn_with_args(args: &[&str]) -> Self {
        let mut child = Command::new(hachi_bin())
            .env("HACHI_LOCAL_PATH", stack_root())
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hachi mcp");
        let stdout = child.stdout.take().unwrap();
        let mut client = Self {
            child,
            reader: BufReader::new(stdout),
            next_id: 1,
        };
        let init = client.send(json!({
            "jsonrpc": "2.0",
            "id": 0,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "blocks-test", "version": "1.0" }
            }
        }));
        assert_eq!(init["result"]["protocolVersion"], "2025-11-25");
        client
    }

    fn list_tools(&mut self) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/list",
            "params": {}
        }))
    }

    fn send(&mut self, frame: Value) -> Value {
        let stdin = self.child.stdin.as_mut().unwrap();
        writeln!(stdin, "{frame}").unwrap();
        stdin.flush().unwrap();
        let mut line = String::new();
        self.reader.read_line(&mut line).unwrap();
        serde_json::from_str(&line).expect("valid JSON-RPC line")
    }

    fn call(&mut self, name: &str, args: Value) -> (Value, String) {
        let id = self.next_id;
        self.next_id += 1;
        let resp = self.send(json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "tools/call",
            "params": { "name": name, "arguments": args }
        }));
        let text = resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        (resp, text)
    }

    fn finish(mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

#[test]
fn discovery_scaling_hard_4kib_cap_folded_exclusions_cursor_and_ambiguity_at_6_100_1000() {
    let tmp = TempDir::new("scaling");
    let repo = tmp.path().join("consumer");
    init_consumer_repo(&repo, &["rust-runtime", "rust-backend"]);

    // 1. Live stack catalog (6 entries) under hard 4096-byte budget.
    let t0 = Instant::now();
    let (ok, out_6, err_6) = run_hachi(
        &repo,
        &[
            "blocks",
            "search",
            "--target",
            "rust-runtime",
            "--msrv",
            "1.89",
            "--max-bytes",
            "4096",
            "--format",
            "json",
        ],
    );
    let cold_6_ms = t0.elapsed().as_millis();
    assert!(ok, "search 6 failed: {err_6}");
    let out_6_trimmed = out_6.trim_end();
    assert!(
        out_6_trimmed.len() <= 4096,
        "6-entry response exceeded 4096 bytes: {}",
        out_6_trimmed.len()
    );
    let v6: Value = serde_json::from_str(out_6_trimmed).unwrap();
    assert_eq!(
        v6["budget"]["used_bytes"].as_u64(),
        Some(out_6_trimmed.len() as u64)
    );
    assert_eq!(v6["hits"][0]["id"], "rust-clock");
    assert_eq!(v6["hits"][0]["availability"], "installable");
    // `rust-oidc` (MSRV 1.90) is folded into `excluded_by_reason`!
    assert!(v6["excluded_count"].as_u64().unwrap() >= 1);
    assert!(v6["excluded_by_reason"].is_object());

    // Verify `installable_only` filters metadata_only blocks cleanly.
    let (ok_inst, out_inst, _) = run_hachi(
        &repo,
        &[
            "blocks",
            "search",
            "--installable-only",
            "--max-bytes",
            "4096",
            "--format",
            "json",
        ],
    );
    assert!(ok_inst);
    let v_inst: Value = serde_json::from_str(&out_inst).unwrap();
    assert!(
        v_inst["hits"]
            .as_array()
            .unwrap()
            .iter()
            .all(|h| h["availability"] == "installable")
    );
    assert!(
        v_inst["excluded_by_reason"]["metadata_only"]
            .as_u64()
            .unwrap()
            >= 3
    );

    // 2. Synthetic 100-entry and 1,000-entry catalogs with JSON-escaping-heavy text + duplicate-id warning.
    for count in [100usize, 1000usize] {
        let extra_cat = tmp.path().join(format!("cat-{count}"));
        let mut idx = String::from(
            "schema_version = 1\ncatalog_id = \"scale-test\"\ncatalog_version = \"0.1.0\"\nindex_sha256 = \"\"\n",
        );
        // Include an intentional duplicate of `rust-clock` to verify ambiguous multi-source warning.
        idx.push_str(
            r#"
[[entries]]
id = "rust-clock"
version = "0.1.1"
manifest_path = "blocks/rust-clock.toml"
manifest_sha256 = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
title = "Override Clock \"quoted\" \\ escaped"
summary = "Duplicate layer test block with \"quotes\" and backslashes \\\\."
category = "clock"
capability = "clock"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "std"
targets = ["rust-runtime"]
msrv = "1.89"
license = "Apache-2.0"
availability = "metadata_only"
features = ["wall-clock"]
tags = ["clock", "time"]
requires_blocks = []
wraps_external = []
supported_modes = ["reference", "copy"]
default_mode = "reference"
reuse_kernel_port = true
"#,
        );
        for i in 0..count {
            let msrv = if i % 2 == 0 { "1.89" } else { "1.95" };
            let cap = if i % 3 == 0 { "clock" } else { "network" };
            idx.push_str(&format!(
                r#"
[[entries]]
id = "scale-{i:04}"
version = "0.1.0"
manifest_path = "blocks/scale-{i:04}.toml"
manifest_sha256 = "{i:064x}"
title = "Synthetic Block #{i} \"quote\" \\ path"
summary = "Verbose summary for scale block {i} testing strict UTF-8 & JSON escape byte bounding \"<escaped>\" \\\\."
category = "{cap}"
capability = "{cap}"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "synthetic"
targets = ["rust-runtime"]
msrv = "{msrv}"
license = "Apache-2.0"
availability = "metadata_only"
features = ["core"]
tags = ["{cap}", "scale"]
requires_blocks = []
wraps_external = []
supported_modes = ["reference"]
default_mode = "reference"
reuse_kernel_port = false
"#
            ));
        }
        write_file(&extra_cat.join("index.toml"), &idx);

        let t_cold = Instant::now();
        let (ok_s, out_s, err_s) = run_hachi(
            &repo,
            &[
                "blocks",
                "search",
                "clock",
                "--target",
                "rust-runtime",
                "--msrv",
                "1.89",
                "--limit",
                "50",
                "--max-bytes",
                "4096",
                "--extra-catalog",
                &extra_cat.display().to_string(),
                "--format",
                "json",
            ],
        );
        let cold_ms = t_cold.elapsed().as_millis();
        assert!(ok_s, "search {count} failed: {err_s}");
        let out_s_trimmed = out_s.trim_end();
        assert!(
            out_s_trimmed.len() <= 4096,
            "{count}-entry response exceeded hard 4096-byte cap: {}",
            out_s_trimmed.len()
        );
        let vs: Value = serde_json::from_str(out_s_trimmed).unwrap();
        assert_eq!(
            vs["budget"]["used_bytes"].as_u64(),
            Some(out_s_trimmed.len() as u64)
        );
        assert!(vs["excluded_count"].as_u64().unwrap() >= (count / 2) as u64);
        assert!(
            vs["excluded_by_reason"]["msrv_exceeds:1.89"]
                .as_u64()
                .unwrap()
                >= (count / 2) as u64
        );
        assert!(
            vs["warnings"].as_array().unwrap().iter().any(|w| w
                .as_str()
                .unwrap_or_default()
                .contains("ambiguous catalog block 'rust-clock'")),
            "missing ambiguous source warning: {}",
            vs["warnings"]
        );

        // Snapshot-bound cursor pagination works and rejects stale cursors.
        let cursor = vs["next_cursor"].as_str().expect("next_cursor expected");
        let t_warm = Instant::now();
        let (ok_p2, out_p2, err_p2) = run_hachi(
            &repo,
            &[
                "blocks",
                "search",
                "clock",
                "--target",
                "rust-runtime",
                "--msrv",
                "1.89",
                "--cursor",
                cursor,
                "--max-bytes",
                "4096",
                "--extra-catalog",
                &extra_cat.display().to_string(),
                "--format",
                "json",
            ],
        );
        let warm_ms = t_warm.elapsed().as_millis();
        assert!(ok_p2, "page 2 failed: {err_p2}");
        assert!(out_p2.trim_end().len() <= 4096);
        let vp2: Value = serde_json::from_str(&out_p2).unwrap();
        assert_ne!(vs["hits"][0]["id"], vp2["hits"][0]["id"]);

        let (ok_stale, _, err_stale) = run_hachi(
            &repo,
            &[
                "blocks",
                "search",
                "clock",
                "--cursor",
                "deadbeef00000000:1",
                "--extra-catalog",
                &extra_cat.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(!ok_stale, "stale cursor must be rejected");
        assert!(
            err_stale.contains("stale continuation cursor"),
            "{err_stale}"
        );

        eprintln!(
            "[blocks-scale] entries={count} bytes={} cold_ms={cold_ms} warm_ms={warm_ms} (6-entry cold_ms={cold_6_ms})",
            out_s.len()
        );
    }
}

#[test]
fn local_owner_first_mcp_workflow_and_project_context_integration() {
    let tmp = TempDir::new("mcp-flow");
    let repo = tmp.path().join("consumer");
    init_consumer_repo(&repo, &["rust-runtime"]);
    write_file(
        &repo.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/shared/clock/infrastructure\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n",
    );
    write_file(
        &repo.join("runtime/crates/shared/clock/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-clock-infrastructure\"\nversion.workspace = true\nedition.workspace = true\n",
    );

    let mut mcp = McpClient::spawn();

    // 1. hachi_project_context advertises `capability_workflow`.
    let (ctx_resp, ctx_text) = mcp.call("hachi_project_context", json!({ "repo_path": repo }));
    assert_eq!(ctx_resp["result"]["isError"], false, "{ctx_text}");
    let ctx: Value = serde_json::from_str(&ctx_text).unwrap();
    let cap_steps = ctx["capability_workflow"]
        .as_array()
        .expect("capability_workflow array missing from hachi_project_context");
    assert_eq!(cap_steps.len(), 4);
    assert!(cap_steps.iter().any(|s| {
        s.as_str()
            .unwrap_or_default()
            .contains("hachi_blocks_search")
    }));
    assert!(cap_steps.iter().any(|s| {
        s.as_str()
            .unwrap_or_default()
            .contains("workflow=\"blocks\"")
    }));

    // 2. hachi_workflow_start(workflow="blocks") + submit + verify works cleanly.
    let (wf_resp, wf_text) = mcp.call(
        "hachi_workflow_start",
        json!({ "repo_dir": repo, "workflow": "blocks", "scope": "repository" }),
    );
    assert_eq!(wf_resp["result"]["isError"], false, "{wf_text}");
    let wf: Value = serde_json::from_str(&wf_text).unwrap();
    assert_eq!(wf["workflow"], "blocks");
    let token = wf["token"].as_str().unwrap().to_string();

    let (sub_resp, sub_text) = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "submit", "inputs": { "capability": "clock" } }),
    );
    assert_eq!(sub_resp["result"]["isError"], false, "{sub_text}");

    let (ver_resp, ver_text) = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "verify" }),
    );
    assert_eq!(ver_resp["result"]["isError"], false, "{ver_text}");
    let ver: Value = serde_json::from_str(&ver_text).unwrap();
    assert_eq!(ver["status"], "complete", "{ver}");

    // 3. hachi_blocks_search discovers local owner FIRST!
    let (search_resp, search_text) = mcp.call(
        "hachi_blocks_search",
        json!({ "repo_dir": repo, "query": "wall clock", "target": "rust-runtime", "max_bytes": 4096 }),
    );
    assert_eq!(search_resp["result"]["isError"], false, "{search_text}");
    assert!(search_text.len() <= 4096);
    let search_v: Value = serde_json::from_str(&search_text).unwrap();
    assert_eq!(search_v["recommended_action"], "reuse_local_owner");
    assert_eq!(
        search_v["local_owners"][0]["crate_path"],
        "runtime/crates/shared/clock/infrastructure"
    );

    mcp.finish();
}

#[test]
fn standalone_rust_runtime_copy_and_reference_populated_workspace_end_to_end() {
    let tmp = TempDir::new("runtime-modes");
    let (dist_repo, rev, dist_digests, dist_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &dist_repo,
        &rev,
        &dist_digests,
        &dist_tree,
    );
    let notice_sha = sha256_hex(fs::read(dist_repo.join("NOTICE")).unwrap());

    for mode in ["copy", "reference"] {
        let consumer = tmp.path().join(format!("consumer-{mode}"));
        init_consumer_repo(&consumer, &["rust-runtime"]);

        // Pre-populate realistic workspace: existing domain crate, comments, `default-features = false`,
        // Cargo `package = "..."` alias, custom `dependency-owners.toml` fields, and unrelated `.cargo/config.toml`.
        write_file(
            &consumer.join("runtime/Cargo.toml"),
            r#"# Existing user workspace header comment
[workspace]
resolver = "3"
members = [
    "crates/orders/domain",
]

[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.89"
license = "Apache-2.0"

[workspace.dependencies]
# Preserved alias & default-features = false entry
orders-domain = { path = "crates/orders/domain" }
custom-alias = { package = "orders-domain", path = "crates/orders/domain", default-features = false }
"#,
        );
        write_file(
            &consumer.join("runtime/crates/orders/domain/Cargo.toml"),
            "[package]\nname = \"orders-domain\"\nversion.workspace = true\nedition.workspace = true\nrust-version.workspace = true\nlicense.workspace = true\n",
        );
        write_file(
            &consumer.join("runtime/crates/orders/domain/src/lib.rs"),
            "pub mod models;\n",
        );
        write_file(
            &consumer.join("runtime/crates/orders/domain/src/models/mod.rs"),
            "pub mod order_tag;\n",
        );
        write_file(
            &consumer.join("runtime/crates/orders/domain/src/models/order_tag.rs"),
            "pub const ORDER_TAG: &str = \"v1\";\n",
        );
        write_file(
            &consumer.join("runtime/dependency-owners.toml"),
            "# User custom owners registry\n[owners.existing-custom]\ncrate_path = \"crates/orders/domain\"\nteam = \"core-orders\"\n",
        );
        let unrelated_cargo_cfg = "[build]\njobs = 2\n";
        write_file(
            &consumer.join("runtime/.cargo/config.toml"),
            unrelated_cargo_cfg,
        );

        // 1. Preview via MCP `hachi_blocks_install` (verify preview-only = ZERO disk mutations).
        let mut mcp = McpClient::spawn();
        let (prev_resp, prev_text) = mcp.call(
            "hachi_blocks_install",
            json!({
                "repo_dir": consumer,
                "id": "rust-clock",
                "target": "rust-runtime",
                "mode": mode,
                "extra_catalogs": [ext_cat.display().to_string()],
                "cache_dirs": [dist_repo.display().to_string()],
            }),
        );
        assert_eq!(
            prev_resp["result"]["isError"], false,
            "{mode} preview: {prev_text}"
        );
        let plan: Value = serde_json::from_str(&prev_text).unwrap();
        assert_eq!(plan["schema_version"], "hachi.change_plan/v1");
        assert!(plan["snapshot_id"].is_string());
        assert!(plan["contract_fingerprint"].is_string());
        assert_eq!(plan["conflicts"].as_array().unwrap().len(), 0);
        assert!(
            !consumer.join(".hachi/blocks.lock.toml").exists(),
            "preview must never write files"
        );

        // 2. Apply ONCE exclusively via transactional `hachi_apply_plan` (compact receipt, NO duplicate diffs!).
        let (apply_resp, apply_text) = mcp.call(
            "hachi_apply_plan",
            json!({
                "repo_dir": consumer,
                "plan": plan,
                "approve": true,
            }),
        );
        assert_eq!(
            apply_resp["result"]["isError"], false,
            "{mode} apply: {apply_text}"
        );
        let receipt: Value = serde_json::from_str(&apply_text).unwrap();
        assert_eq!(receipt["status"], "applied");
        assert!(
            receipt.get("operations").is_none(),
            "receipt must stay compact without duplicate diffs"
        );

        // 3. Verify non-destructive TOML preservation + NOTICE attribution!
        let ws_cargo = fs::read_to_string(consumer.join("runtime/Cargo.toml")).unwrap();
        assert!(ws_cargo.contains("# Existing user workspace header comment"));
        assert!(ws_cargo.contains("package = \"orders-domain\""));
        assert!(ws_cargo.contains("default-features = false"));
        let owners = fs::read_to_string(consumer.join("runtime/dependency-owners.toml")).unwrap();
        assert!(owners.contains("team = \"core-orders\""));
        assert!(owners.contains(&notice_sha));
        assert_eq!(
            fs::read_to_string(consumer.join("runtime/.cargo/config.toml")).unwrap(),
            unrelated_cargo_cfg
        );

        // 4. Verify `cargo test --workspace` compiles & passes on the real consumer!
        let cargo_out = Command::new("cargo")
            .current_dir(consumer.join("runtime"))
            .args(["test", "--workspace"])
            .output()
            .expect("cargo test consumer");
        assert!(
            cargo_out.status.success(),
            "{mode} consumer cargo test failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&cargo_out.stdout),
            String::from_utf8_lossy(&cargo_out.stderr)
        );

        // 5. Verify native `hachi boundaries` and `hachi module-files` PASS on the consumer!
        git_track_all(&consumer);
        let (ok_b, out_b, err_b) = run_hachi(&consumer, &["boundaries"]);
        assert!(ok_b, "{mode} boundaries failed:\n{out_b}\n{err_b}");
        let (ok_m, out_m, err_m) = run_hachi(&consumer, &["module-files"]);
        assert!(ok_m, "{mode} module-files failed:\n{out_m}\n{err_m}");

        // 6. Verify repeat install is 100% idempotent (0 create, 0 update, 0 conflicts).
        let (rep_resp, rep_text) = mcp.call(
            "hachi_blocks_install",
            json!({
                "repo_dir": consumer,
                "id": "rust-clock",
                "target": "rust-runtime",
                "mode": mode,
                "extra_catalogs": [ext_cat.display().to_string()],
                "cache_dirs": [dist_repo.display().to_string()],
            }),
        );
        assert_eq!(rep_resp["result"]["isError"], false, "{rep_text}");
        let rep: Value = serde_json::from_str(&rep_text).unwrap();
        assert_eq!(rep["summary"]["create"], 0);
        assert_eq!(rep["summary"]["update"], 0);
        assert_eq!(rep["conflicts"].as_array().unwrap().len(), 0);

        // 7. Verify `hachi_blocks_verify` PASSES when clean, catches wiring drift, AND catches local edits!
        let (ver_ok_resp, ver_ok_text) = mcp.call(
            "hachi_blocks_verify",
            json!({
                "repo_dir": consumer,
                "extra_catalogs": [ext_cat.display().to_string()],
                "cache_dirs": [dist_repo.display().to_string()],
            }),
        );
        assert_eq!(ver_ok_resp["result"]["isError"], false, "{ver_ok_text}");
        let ver_ok: Value = serde_json::from_str(&ver_ok_text).unwrap();
        assert_eq!(ver_ok["ok"], true);
        assert_eq!(ver_ok["wiring_drift_count"], 0);

        // Mutate `dependency-owners.toml` -> verify MUST fail with wiring drift!
        let saved_owners =
            fs::read_to_string(consumer.join("runtime/dependency-owners.toml")).unwrap();
        write_file(
            &consumer.join("runtime/dependency-owners.toml"),
            "[owners]\n",
        );
        let (ver_drift_resp, ver_drift_text) = mcp.call(
            "hachi_blocks_verify",
            json!({
                "repo_dir": consumer,
                "extra_catalogs": [ext_cat.display().to_string()],
                "cache_dirs": [dist_repo.display().to_string()],
            }),
        );
        assert_eq!(ver_drift_resp["result"]["isError"], true);
        let ver_drift: Value = serde_json::from_str(&ver_drift_text).unwrap();
        assert!(ver_drift["wiring_drift_count"].as_u64().unwrap() >= 1);
        write_file(
            &consumer.join("runtime/dependency-owners.toml"),
            &saved_owners,
        );

        // Edit a locked facade file -> verify reports `locally_modified` AND re-install refuses overwrite!
        let facade_path =
            consumer.join("runtime/crates/shared/clock/infrastructure/src/adapters/facade.rs");
        let original_facade = fs::read_to_string(&facade_path).unwrap();
        write_file(
            &facade_path,
            &format!("{original_facade}\n// user local edit\n"),
        );
        let (_, ver_mod_text) = mcp.call(
            "hachi_blocks_verify",
            json!({
                "repo_dir": consumer,
                "extra_catalogs": [ext_cat.display().to_string()],
                "cache_dirs": [dist_repo.display().to_string()],
            }),
        );
        let ver_mod: Value = serde_json::from_str(&ver_mod_text).unwrap();
        assert_eq!(ver_mod["modified_files"], 1);

        let (conf_resp, conf_text) = mcp.call(
            "hachi_blocks_install",
            json!({
                "repo_dir": consumer,
                "id": "rust-clock",
                "target": "rust-runtime",
                "mode": mode,
                "extra_catalogs": [ext_cat.display().to_string()],
                "cache_dirs": [dist_repo.display().to_string()],
            }),
        );
        assert_eq!(conf_resp["result"]["isError"], true);
        let conf: Value = serde_json::from_str(&conf_text).unwrap();
        assert_eq!(conf["conflicts"][0]["code"], "locally_modified");
        write_file(&facade_path, &original_facade);

        // 8. Negative boundary check: adding a forbidden cross-layer dependency (domain -> infrastructure)
        // MUST fail native `hachi boundaries`!
        let orders_cargo = consumer.join("runtime/crates/orders/domain/Cargo.toml");
        let orig_orders = fs::read_to_string(&orders_cargo).unwrap();
        write_file(
            &orders_cargo,
            &format!(
                "{orig_orders}\n[dependencies]\nshared-clock-infrastructure.workspace = true\n"
            ),
        );
        git_track_all(&consumer);
        let (ok_neg, _, _) = run_hachi(&consumer, &["boundaries"]);
        assert!(
            !ok_neg,
            "{mode} negative boundary check MUST fail when domain imports shared-clock-infrastructure"
        );
        write_file(&orders_cargo, &orig_orders);
        if mode == "reference" {
            // Negative S-65 single-owner firewall test: a second shared infra crate importing `hachi-clock`
            // MUST be rejected by unmodified native `hachi boundaries`!
            write_file(
                &consumer.join("runtime/crates/shared/other/infrastructure/Cargo.toml"),
                "[package]\nname = \"shared-other-infrastructure\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nhachi-clock.workspace = true\n",
            );
            write_file(
                &consumer.join("runtime/crates/shared/other/infrastructure/src/lib.rs"),
                "pub mod adapters;\n",
            );
            git_track_all(&consumer);
            let (ok_dup, out_dup, err_dup) = run_hachi(&consumer, &["boundaries"]);
            assert!(
                !ok_dup,
                "unmodified hachi boundaries MUST reject a second owner of external crate 'hachi-clock'"
            );
            let combined_dup = format!("{out_dup}{err_dup}");
            assert!(
                combined_dup.contains("external crate 'hachi-clock' already owned by"),
                "expected S-65 duplicate external owner diagnostic, got:\n{combined_dup}"
            );
            fs::remove_dir_all(consumer.join("runtime/crates/shared/other")).unwrap();
        }
        git_track_all(&consumer);

        mcp.finish();
        eprintln!(
            "[blocks-pilot] standalone rust-runtime mode={mode} preview_bytes={} receipt_bytes={}",
            prev_text.len(),
            apply_text.len()
        );
    }
}

#[test]
fn populated_rust_backend_reuses_shared_kernel_domain_without_duplicate_types() {
    let tmp = TempDir::new("backend-kernel");
    let (dist_repo, rev, dist_digests, dist_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &dist_repo,
        &rev,
        &dist_digests,
        &dist_tree,
    );

    for mode in ["copy", "reference"] {
        let consumer = tmp.path().join(format!("backend-{mode}"));
        init_consumer_repo(&consumer, &["_cross_target", "rust-backend"]);

        // Create real `contracts/crates/shared/kernel/domain` matching Hachi's canonical private-field
        // `Timestamp(i64)` with non-const `from_unix_millis`/`as_unix_millis` + `Clock` trait!
        write_file(
            &consumer.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n",
        );
        write_file(
            &consumer.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            "pub mod clock;\npub use clock::{Clock, Timestamp};\n",
        );
        write_file(
            &consumer.join("contracts/crates/shared/kernel/domain/src/clock.rs"),
            "#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]\npub struct Timestamp(i64);\n\nimpl Timestamp {\n    pub fn from_unix_millis(millis: i64) -> Self { Self(millis) }\n    pub fn as_unix_millis(&self) -> i64 { self.0 }\n}\n\npub trait Clock: Send + Sync {\n    fn now(&self) -> Timestamp;\n}\n",
        );
        write_file(
            &consumer.join("backend/Cargo.toml"),
            r#"[workspace]
resolver = "3"
members = ["crates/loans/application"]

[workspace.package]
version = "0.1.0"
edition = "2024"
rust-version = "1.89"
license = "Apache-2.0"

[workspace.dependencies]
shared-kernel-domain = { path = "../contracts/crates/shared/kernel/domain" }
loans-application = { path = "crates/loans/application" }
"#,
        );
        write_file(
            &consumer.join("backend/crates/loans/application/Cargo.toml"),
            "[package]\nname = \"loans-application\"\nversion.workspace = true\nedition.workspace = true\nrust-version.workspace = true\nlicense.workspace = true\n\n[dependencies]\nshared-kernel-domain.workspace = true\n",
        );
        write_file(
            &consumer.join("backend/crates/loans/application/src/lib.rs"),
            "pub mod services;\npub use services::stamp_loan;\n",
        );
        write_file(
            &consumer.join("backend/crates/loans/application/src/services.rs"),
            "use shared_kernel_domain::{Clock, Timestamp};\n\npub fn stamp_loan(clock: &dyn Clock) -> Timestamp {\n    clock.now()\n}\n",
        );

        // Install `rust-clock` on `rust-backend` -> MUST select slot `time` & reuse `shared-kernel-domain`!
        let (ok, out, err) = run_hachi(
            &consumer,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-backend",
                "--mode",
                mode,
                "--approve",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok, "backend {mode} install failed:\n{out}\n{err}");
        let receipt: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(receipt["status"], "applied");

        // ZERO duplicate `backend/crates/shared/time/domain` crate generated!
        assert!(
            !consumer.join("backend/crates/shared/time/domain").exists(),
            "must NOT generate duplicate domain crate when shared-kernel-domain exists"
        );
        assert!(
            consumer
                .join("backend/crates/shared/time/infrastructure/Cargo.toml")
                .is_file(),
            "rust-backend slot must be `time`"
        );

        // Prove Rust type identity across the seam by passing `shared_time_infrastructure::FixedClock`
        // AND `SystemClock` directly into `loans_application::stamp_loan(&dyn shared_kernel_domain::Clock)`
        // using private-field `Timestamp::from_unix_millis` / `as_unix_millis` including negative pre-epoch!
        let loans_cargo = consumer.join("backend/crates/loans/application/Cargo.toml");
        let orig_loans_cargo = fs::read_to_string(&loans_cargo).unwrap();
        write_file(
            &loans_cargo,
            &format!(
                "{orig_loans_cargo}\n[dev-dependencies]\nshared-time-infrastructure.workspace = true\n"
            ),
        );
        write_file(
            &consumer.join("backend/crates/loans/application/tests/type_identity.rs"),
            r#"use loans_application::stamp_loan;
use shared_kernel_domain::Timestamp;
use shared_time_infrastructure::{FixedClock, SystemClock};

#[test]
fn backend_time_adapter_shares_exact_kernel_clock_and_timestamp_identity() {
    let fixed = FixedClock::new(Timestamp::from_unix_millis(-1_000));
    assert_eq!(stamp_loan(&fixed), Timestamp::from_unix_millis(-1_000));
    assert_eq!(fixed.advance_millis(1_500), Timestamp::from_unix_millis(500));
    assert_eq!(stamp_loan(&fixed), Timestamp::from_unix_millis(500));

    let live = SystemClock::new();
    assert!(stamp_loan(&live).as_unix_millis() > 1_577_836_800_000);
}
"#,
        );

        let cargo_out = Command::new("cargo")
            .current_dir(consumer.join("backend"))
            .args(["test", "--workspace"])
            .output()
            .expect("cargo test backend");
        assert!(
            cargo_out.status.success(),
            "backend {mode} cargo test failed:\nstdout: {}\nstderr: {}",
            String::from_utf8_lossy(&cargo_out.stdout),
            String::from_utf8_lossy(&cargo_out.stderr)
        );
        // Restore loans dev-dep before boundary checks (dev-deps stay clean for strict boundaries).
        write_file(&loans_cargo, &orig_loans_cargo);
        let _ = fs::remove_dir_all(consumer.join("backend/crates/loans/application/tests"));

        git_track_all(&consumer);
        let (ok_b, out_b, err_b) = run_hachi(&consumer, &["boundaries"]);
        assert!(ok_b, "backend {mode} boundaries failed:\n{out_b}\n{err_b}");
        let (ok_m, out_m, err_m) = run_hachi(&consumer, &["module-files"]);
        assert!(
            ok_m,
            "backend {mode} module-files failed:\n{out_m}\n{err_m}"
        );
        let (ok_v, out_v, err_v) = run_hachi(
            &consumer,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok_v, "backend {mode} verify failed:\n{out_v}\n{err_v}");
        let v_rep: Value = serde_json::from_str(&out_v).unwrap();
        assert_eq!(v_rep["ok"], true);
        assert_eq!(v_rep["blocks"][0]["used_kernel_port"], true);
        assert_eq!(v_rep["blocks"][0]["slot"], "time");
    }
}

#[test]
fn transactional_safety_stale_plan_rejection_rollback_and_upgrade_downgrade() {
    let tmp = TempDir::new("txn-safety");
    let (dist_v1, rev_v1, dig_v1, tree_v1) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let cat_v1 =
        write_external_clock_catalog(tmp.path(), "0.1.0", &dist_v1, &rev_v1, &dig_v1, &tree_v1);
    let (dist_v2, rev_v2, dig_v2, tree_v2) =
        create_self_contained_clock_distribution(tmp.path(), "0.2.0");
    let cat_v2 =
        write_external_clock_catalog(tmp.path(), "0.2.0", &dist_v2, &rev_v2, &dig_v2, &tree_v2);

    let consumer = tmp.path().join("consumer");
    init_consumer_repo(&consumer, &["rust-runtime"]);
    let orig_cargo = "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n";
    write_file(&consumer.join("runtime/Cargo.toml"), orig_cargo);

    let mut mcp = McpClient::spawn();

    // 1. Stale approval rejection: mutate Cargo.toml after preview -> hachi_apply_plan rejects with ZERO partial writes!
    let (_, prev_text) = mcp.call(
        "hachi_blocks_install",
        json!({
            "repo_dir": consumer,
            "id": "rust-clock",
            "target": "rust-runtime",
            "mode": "copy",
            "extra_catalogs": [cat_v1.display().to_string()],
            "cache_dirs": [dist_v1.display().to_string()],
        }),
    );
    let stale_plan: Value = serde_json::from_str(&prev_text).unwrap();
    write_file(
        &consumer.join("runtime/Cargo.toml"),
        &format!("{orig_cargo}# concurrent edit\n"),
    );
    let (stale_resp, stale_text) = mcp.call(
        "hachi_apply_plan",
        json!({ "repo_dir": consumer, "plan": stale_plan, "approve": true }),
    );
    assert_eq!(stale_resp["result"]["isError"], true, "{stale_text}");
    let stale_err: Value = serde_json::from_str(&stale_text).unwrap();
    assert_eq!(stale_err["code"], "PRECONDITION_FAILED");
    assert!(
        !consumer.join(".hachi/blocks.lock.toml").exists(),
        "failed apply must not leave partial lockfile"
    );
    assert!(
        !consumer.join("runtime/crates/shared/clock").exists(),
        "failed apply must not leave partial crate files"
    );

    // 2. Atomic mid-plan rollback on publication failure + clean recovery in a fresh process!
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let locked_dir = consumer.join("locked-target");
        fs::create_dir(&locked_dir).unwrap();
        fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o555)).unwrap();
        if fs::write(locked_dir.join("probe"), "").is_err() {
            let (_, fresh_text) = mcp.call(
                "hachi_blocks_install",
                json!({
                    "repo_dir": consumer,
                    "id": "rust-clock",
                    "target": "rust-runtime",
                    "mode": "copy",
                    "extra_catalogs": [cat_v1.display().to_string()],
                    "cache_dirs": [dist_v1.display().to_string()],
                }),
            );
            let mut failing_plan: Value = serde_json::from_str(&fresh_text).unwrap();
            failing_plan["operations"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "path": "locked-target/blocked.txt",
                    "action": "create",
                    "content": "should trigger rollback",
                }));
            let (rb_resp, rb_text) = mcp.call(
                "hachi_apply_plan",
                json!({ "repo_dir": consumer, "plan": failing_plan, "approve": true }),
            );
            assert_eq!(rb_resp["result"]["isError"], true, "{rb_text}");
            let rb: Value = serde_json::from_str(&rb_text).unwrap();
            assert_eq!(rb["code"], "APPLY_FAILED");
            assert_eq!(rb["rollback"], "succeeded");
            assert!(
                !consumer.join(".hachi/blocks.lock.toml").exists(),
                "rollback must revert newly created lockfile"
            );
            assert!(
                !consumer.join("runtime/crates/shared/clock").exists(),
                "rollback must revert newly created directories"
            );
        }
        let _ = fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o755));
        let _ = fs::remove_dir_all(&locked_dir);
    }

    mcp.finish();

    // 3. Fresh process installs v0.1.0, upgrades cleanly to v0.2.0, and cleanly rolls back to v0.1.0!
    let (ok_v1, out_v1, err_v1) = run_hachi(
        &consumer,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-runtime",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &cat_v1.display().to_string(),
            "--cache-dir",
            &dist_v1.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_v1, "v1 install failed:\n{out_v1}\n{err_v1}");
    let lock_v1 = fs::read_to_string(consumer.join(".hachi/blocks.lock.toml")).unwrap();
    assert!(lock_v1.contains("version = \"0.1.0\""));

    let (ok_v2, out_v2, err_v2) = run_hachi(
        &consumer,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-runtime",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &cat_v2.display().to_string(),
            "--cache-dir",
            &dist_v2.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_v2, "v2 upgrade failed:\n{out_v2}\n{err_v2}");
    let lock_v2 = fs::read_to_string(consumer.join(".hachi/blocks.lock.toml")).unwrap();
    assert!(lock_v2.contains("version = \"0.2.0\""));

    let (ok_rb, out_rb, err_rb) = run_hachi(
        &consumer,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-runtime",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &cat_v1.display().to_string(),
            "--cache-dir",
            &dist_v1.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_rb, "v1 downgrade/rollback failed:\n{out_rb}\n{err_rb}");
    let lock_rb = fs::read_to_string(consumer.join(".hachi/blocks.lock.toml")).unwrap();
    assert!(lock_rb.contains("version = \"0.1.0\""));
}

#[test]
fn feature_gating_matrix_and_incompatible_external_owner_conflict() {
    let tmp = TempDir::new("b2-features");
    let ext_cat = tmp.path().join("net-catalog");
    let dist_dir = tmp.path().join("hachi-network-dist");

    // Prepare a synthetic installable `rust-network` fixture with additive features (`http`, `uds` gated on `cfg(unix)`)
    // and `incompatible_external_owners = ["reqwest"]`.
    let notice = "hachi-network NOTICE\n";
    let port_lib = "pub trait HttpPort { fn ok(&self) -> bool; }\n";
    let facade_lib = "pub struct NetFacade;\n";
    write_file(&dist_dir.join("NOTICE"), notice);
    write_file(
        &dist_dir.join("runtime/crates/network/domain/src/lib.rs"),
        port_lib,
    );
    write_file(&ext_cat.join("templates/rust-network/lib.rs"), facade_lib);

    let tpl_digests = vec![("lib.rs".to_string(), sha256_hex(facade_lib.as_bytes()))];
    let tpl_tree = canonical_manifest_sha(&tpl_digests);
    let dist_digests = vec![
        ("NOTICE".to_string(), sha256_hex(notice.as_bytes())),
        (
            "runtime/crates/network/domain/src/lib.rs".to_string(),
            sha256_hex(port_lib.as_bytes()),
        ),
    ];
    let dist_tree = canonical_manifest_sha(&dist_digests);

    let net_manifest = format!(
        r#"schema_version = 1
id = "rust-network"
version = "0.1.0"
title = "Hexagonal Network Transport"
summary = "Feature-gated HTTP + Unix domain socket transport."
category = "network"
capability = "network"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "hachi-network"
targets = ["rust-backend", "rust-runtime"]
msrv = "1.89"
license = "Apache-2.0"
availability = "installable"
features = ["http", "uds"]
tags = ["network", "http", "uds"]
requires_blocks = []
wraps_external = ["reqwest"]
incompatible_external_owners = ["reqwest"]
supported_modes = ["reference"]
default_mode = "reference"
reuse_kernel_port = false

[target_slots]
rust-backend = "network"
rust-runtime = "network"

[provenance]
repo = "https://github.com/OpenGigantic/hachi-network.git"
subdir = "."
tag = "v0.1.0"
rev = "1111111111111111111111111111111111111111"
distribution_tree_sha256 = "{dist_tree}"
templates_dir = "templates/rust-network"
templates_tree_sha256 = "{tpl_tree}"
notice_path = "NOTICE"
update_policy = "pinned"

[reference]
package_name = "hachi-network"
package_version = "0.1.0"
default_features = false
optional_features = ["http", "uds"]

[reference.target_gated_features]
uds = "cfg(unix)"

[[reference.facade_files]]
source = "lib.rs"
dest = "src/lib.rs"

[[port_copy_files]]
source = "runtime/crates/network/domain/src/lib.rs"
dest = "src/lib.rs"

[[template_files]]
path = "lib.rs"
sha256 = "{tpl_sha}"

[[distribution_files]]
path = "NOTICE"
sha256 = "{notice_sha}"

[[distribution_files]]
path = "runtime/crates/network/domain/src/lib.rs"
sha256 = "{port_sha}"
"#,
        tpl_sha = tpl_digests[0].1,
        notice_sha = dist_digests[0].1,
        port_sha = dist_digests[1].1,
    );
    write_file(&ext_cat.join("blocks/rust-network.toml"), &net_manifest);

    // A. Empty features -> `http` -> `uds` (forward order) vs `uds` -> `http` (reverse order) + repeat + unknown feature!
    let run_seq = |name: &str, seq: &[&[&str]]| -> String {
        let consumer = tmp.path().join(name);
        init_consumer_repo(&consumer, &["rust-backend"]);
        write_file(
            &consumer.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n",
        );
        for feats in seq {
            let mut args = vec![
                "blocks",
                "install",
                "rust-network",
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
            ];
            let cat_str = ext_cat.display().to_string();
            let dist_str = dist_dir.display().to_string();
            args.push(&cat_str);
            args.push("--cache-dir");
            args.push(&dist_str);
            for f in *feats {
                args.push("--feature");
                args.push(f);
            }
            let (ok, out, err) = run_hachi(&consumer, &args);
            assert!(ok, "{name} {feats:?} failed:\n{out}\n{err}");
        }
        // Workspace Cargo.toml MUST keep `default-features = false` with NO workspace-wide features!
        let ws = fs::read_to_string(consumer.join("backend/Cargo.toml")).unwrap();
        assert!(ws.contains("default-features = false"), "{ws}");
        assert!(
            !ws.contains("features = [\"http\"]"),
            "features must stay on owning edge only: {ws}"
        );
        fs::read_to_string(consumer.join("backend/crates/shared/network/infrastructure/Cargo.toml"))
            .unwrap()
    };

    let empty_crate = run_seq("seq-empty", &[&[]]);
    assert!(!empty_crate.contains("features ="), "{empty_crate}");

    let fwd_crate = run_seq("seq-fwd", &[&["http"], &["uds"], &["http"]]);
    let rev_crate = run_seq("seq-rev", &[&["uds"], &["http"]]);
    assert!(fwd_crate.contains("features = [\"http\"]"), "{fwd_crate}");
    assert!(
        fwd_crate.contains("[target.\"cfg(unix)\".dependencies]")
            || fwd_crate.contains("[target.'cfg(unix)'.dependencies]"),
        "{fwd_crate}"
    );
    assert!(fwd_crate.contains("features = [\"uds\"]"), "{fwd_crate}");
    // Both orders converge to identical normalized feature sets!
    assert_eq!(
        fwd_crate
            .parse::<shared_serialization_infrastructure::toml::Table>()
            .unwrap(),
        rev_crate
            .parse::<shared_serialization_infrastructure::toml::Table>()
            .unwrap(),
    );

    // Unknown feature MUST be rejected!
    let bad_consumer = tmp.path().join("seq-unknown");
    init_consumer_repo(&bad_consumer, &["rust-backend"]);
    write_file(
        &bad_consumer.join("backend/Cargo.toml"),
        "[workspace]\nmembers = []\n",
    );
    let (ok_bad, _, err_bad) = run_hachi(
        &bad_consumer,
        &[
            "blocks",
            "install",
            "rust-network",
            "--target",
            "rust-backend",
            "--feature",
            "bogus",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_dir.display().to_string(),
        ],
    );
    assert!(!ok_bad, "unknown feature must be rejected");
    assert!(
        err_bad.contains("does not declare optional feature 'bogus'"),
        "{err_bad}"
    );

    // B. Existing `reqwest` owner at `backend/crates/shared/http/infrastructure` -> FAILS CLOSED with `incompatible_owner`!
    let conflict_consumer = tmp.path().join("conflict-reqwest");
    init_consumer_repo(&conflict_consumer, &["rust-backend"]);
    write_file(
        &conflict_consumer.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/shared/http/infrastructure\"]\n\n[workspace.dependencies]\nreqwest = \"0.12\"\n",
    );
    write_file(
        &conflict_consumer.join("backend/crates/shared/http/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-http-infrastructure\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nreqwest.workspace = true\n",
    );
    let (ok_conf, out_conf, _) = run_hachi(
        &conflict_consumer,
        &[
            "blocks",
            "install",
            "rust-network",
            "--target",
            "rust-backend",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_dir.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(!ok_conf, "existing reqwest owner must fail closed");
    let conf_json: Value = serde_json::from_str(&out_conf).unwrap();
    assert_eq!(conf_json["conflicts"][0]["code"], "incompatible_owner");
    assert!(
        !conflict_consumer
            .join("backend/crates/shared/network")
            .exists()
    );
}

#[test]
fn stack_catalog_index_and_rust_clock_manifest_integrity_is_verified() {
    // Always-run CI check verifying the real bundled stack catalog (`catalog/index.toml` +
    // `catalog/blocks/rust-clock.toml` + all 8 templates) with zero hardcoded `/tmp` skips.
    let tmp = TempDir::new("stack-catalog-integrity");
    let consumer = tmp.path().join("consumer");
    init_consumer_repo(&consumer, &["rust-runtime", "rust-backend"]);
    write_file(
        &consumer.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );

    let (ok_s, out_s, err_s) = run_hachi(
        &consumer,
        &[
            "blocks",
            "search",
            "clock",
            "--installable-only",
            "--format",
            "json",
        ],
    );
    assert!(ok_s, "stack catalog search failed:\n{out_s}\n{err_s}");
    let search: Value = serde_json::from_str(&out_s).unwrap();
    assert_eq!(search["matched"], 1);
    assert_eq!(search["hits"][0]["id"], "rust-clock");
    assert_eq!(search["hits"][0]["availability"], "installable");

    let (ok_sh, out_sh, err_sh) = run_hachi(
        &consumer,
        &["blocks", "show", "rust-clock", "--format", "json"],
    );
    assert!(ok_sh, "stack catalog show failed:\n{out_sh}\n{err_sh}");
    let show: Value = serde_json::from_str(&out_sh).unwrap();
    assert_eq!(show["id"], "rust-clock");
    assert_eq!(show["template_file_count"], 8);
    assert!(show["distribution_file_count"].as_u64().unwrap() >= 25);
    assert_eq!(show["reference"]["package_name"], "hachi-clock");

    // Verify `rust-identity` (Wave-1 #1) is also installable with verified template/distribution digests.
    let (ok_ids, out_ids, err_ids) = run_hachi(
        &consumer,
        &[
            "blocks",
            "search",
            "uuid",
            "--installable-only",
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ids,
        "stack catalog rust-identity search failed:\n{out_ids}\n{err_ids}"
    );
    let id_search: Value = serde_json::from_str(&out_ids).unwrap();
    assert!(id_search["matched"].as_u64().unwrap() >= 1);
    assert_eq!(id_search["hits"][0]["id"], "rust-identity");
    assert_eq!(id_search["hits"][0]["availability"], "installable");

    let (ok_idsh, out_idsh, err_idsh) = run_hachi(
        &consumer,
        &["blocks", "show", "rust-identity", "--format", "json"],
    );
    assert!(
        ok_idsh,
        "stack catalog rust-identity show failed:\n{out_idsh}\n{err_idsh}"
    );
    let id_show: Value = serde_json::from_str(&out_idsh).unwrap();
    assert_eq!(id_show["id"], "rust-identity");
    assert_eq!(id_show["template_file_count"], 3);
    assert!(id_show["distribution_file_count"].as_u64().unwrap() >= 30);
    assert_eq!(id_show["reference"]["package_name"], "hachi-identity");
    assert_eq!(id_show["reuse_kernel_port"], true);

    // Verify `rust-observability` (Wave-1 #2) is installable with verified template/distribution digests.
    let (ok_obs, out_obs, err_obs) = run_hachi(
        &consumer,
        &[
            "blocks",
            "search",
            "tracing",
            "--installable-only",
            "--format",
            "json",
        ],
    );
    assert!(
        ok_obs,
        "stack catalog rust-observability search failed:\n{out_obs}\n{err_obs}"
    );
    let obs_search: Value = serde_json::from_str(&out_obs).unwrap();
    assert!(obs_search["matched"].as_u64().unwrap() >= 1);
    assert_eq!(obs_search["hits"][0]["id"], "rust-observability");
    assert_eq!(obs_search["hits"][0]["availability"], "installable");

    let (ok_obsh, out_obsh, err_obsh) = run_hachi(
        &consumer,
        &["blocks", "show", "rust-observability", "--format", "json"],
    );
    assert!(
        ok_obsh,
        "stack catalog rust-observability show failed:\n{out_obsh}\n{err_obsh}"
    );
    let obs_show: Value = serde_json::from_str(&out_obsh).unwrap();
    assert_eq!(obs_show["id"], "rust-observability");
    assert_eq!(obs_show["template_file_count"], 3);
    assert!(obs_show["distribution_file_count"].as_u64().unwrap() >= 45);
    assert_eq!(obs_show["reference"]["package_name"], "hachi-observability");
    assert_eq!(obs_show["reference"]["optional_features"], json!(["json"]));
    assert_eq!(obs_show["reuse_kernel_port"], false);
}

#[test]
fn release_mode_clock_facade_zero_overhead_measurement() {
    let tmp = TempDir::new("release-bench");
    let (dist_repo, rev, dist_digests, dist_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &dist_repo,
        &rev,
        &dist_digests,
        &dist_tree,
    );

    let consumer = tmp.path().join("bench-consumer");
    init_consumer_repo(&consumer, &["rust-runtime"]);
    write_file(
        &consumer.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n",
    );
    let (ok, out, err) = run_hachi(
        &consumer,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok, "bench install failed:\n{out}\n{err}");

    write_file(
        &consumer.join("runtime/crates/shared/clock/infrastructure/tests/release_overhead.rs"),
        r#"use hachi_clock::FixedWallClock;
use shared_clock_domain::{ClockPort, Timestamp};
use shared_clock_infrastructure::FixedClock;
use std::hint::black_box;
use std::time::Instant;

#[test]
fn measure_direct_vs_facade_in_release() {
    const ITERS: u64 = 5_000_000;
    let raw = FixedWallClock::new(1_700_000_000_000);
    let facade = FixedClock::new(Timestamp::from_unix_millis(1_700_000_000_000));

    let t0 = Instant::now();
    let mut sum_raw = 0u64;
    for _ in 0..ITERS {
        sum_raw = sum_raw.wrapping_add(black_box(raw.now_unix_millis()));
    }
    let raw_ns = t0.elapsed().as_nanos();

    let t1 = Instant::now();
    let mut sum_facade = 0u64;
    for _ in 0..ITERS {
        sum_facade = sum_facade.wrapping_add(black_box(facade.now().unwrap().as_unix_millis()));
    }
    let facade_ns = t1.elapsed().as_nanos();

    assert_eq!(sum_raw, sum_facade);
    eprintln!(
        "[blocks-bench --release] iters={ITERS} direct_ns={raw_ns} ({:.3} ns/op) facade_ns={facade_ns} ({:.3} ns/op)",
        raw_ns as f64 / ITERS as f64,
        facade_ns as f64 / ITERS as f64
    );
}
"#,
    );

    let out = Command::new("cargo")
        .current_dir(consumer.join("runtime"))
        .args([
            "test",
            "--release",
            "-p",
            "shared-clock-infrastructure",
            "--test",
            "release_overhead",
            "--",
            "--nocapture",
        ])
        .output()
        .expect("run release overhead bench");
    assert!(
        out.status.success(),
        "release bench failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    eprintln!("{}", String::from_utf8_lossy(&out.stderr));
}

#[test]
fn laika_workspace_shapes_and_strict_rust_runtime_audit_pass_for_copy_and_reference() {
    let tmp = TempDir::new("laika-audit");
    let (dist_repo, rev, dist_digests, dist_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &dist_repo,
        &rev,
        &dist_digests,
        &dist_tree,
    );

    let shapes: [(&str, &str); 2] = [
        (
            "no-license-or-msrv",
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        (
            "no-workspace-package",
            "[workspace]\nresolver = \"3\"\nmembers = []\n",
        ),
    ];

    for (shape_name, ws_cargo) in shapes {
        for mode in ["copy", "reference"] {
            let consumer = tmp.path().join(format!("{shape_name}-{mode}"));
            init_consumer_repo(&consumer, &["rust-runtime"]);
            write_file(&consumer.join("runtime/Cargo.toml"), ws_cargo);

            let (ok, out, err) = run_hachi(
                &consumer,
                &[
                    "blocks",
                    "install",
                    "rust-clock",
                    "--target",
                    "rust-runtime",
                    "--mode",
                    mode,
                    "--approve",
                    "--extra-catalog",
                    &ext_cat.display().to_string(),
                    "--cache-dir",
                    &dist_repo.display().to_string(),
                    "--format",
                    "json",
                ],
            );
            assert!(ok, "{shape_name}/{mode} install failed:\n{out}\n{err}");

            let cargo_out = Command::new("cargo")
                .current_dir(consumer.join("runtime"))
                .args(["test", "--workspace"])
                .output()
                .expect("cargo test workspace shape");
            assert!(
                cargo_out.status.success(),
                "{shape_name}/{mode} cargo test failed:\n{}\n{}",
                String::from_utf8_lossy(&cargo_out.stdout),
                String::from_utf8_lossy(&cargo_out.stderr)
            );

            git_track_all(&consumer);
            let (ok_b, out_b, err_b) = run_hachi(&consumer, &["boundaries"]);
            assert!(ok_b, "{shape_name}/{mode} boundaries:\n{out_b}\n{err_b}");
            let (ok_m, out_m, err_m) = run_hachi(&consumer, &["module-files"]);
            assert!(ok_m, "{shape_name}/{mode} module-files:\n{out_m}\n{err_m}");

            // Strict Hachi documentation & structural audit on `rust-runtime` MUST pass with 0 warnings!
            let (ok_a, out_a, err_a) = run_hachi(
                &consumer,
                &[
                    "audit",
                    "--scope",
                    "target",
                    "--target",
                    "rust-runtime",
                    "--format",
                    "json",
                    "--fail-on",
                    "warning",
                ],
            );
            assert!(
                ok_a,
                "{shape_name}/{mode} strict rust-runtime audit failed:\n{out_a}\n{err_a}"
            );
            let audit: Value = serde_json::from_str(&out_a).unwrap();
            assert_eq!(
                audit["summary"]["total"], 0,
                "{shape_name}/{mode} audit had findings: {audit}"
            );
        }
    }
}

#[test]
fn verify_catches_all_wiring_and_owner_drift_and_blocks_unsafe_mode_switches() {
    let tmp = TempDir::new("verify-strict");
    let (dist_repo, rev, dist_digests, dist_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &dist_repo,
        &rev,
        &dist_digests,
        &dist_tree,
    );

    // A. Reference-mode drift detection (registry replacement, owner crate_path/package hijack, ref->copy rejection).
    let ref_consumer = tmp.path().join("ref-consumer");
    init_consumer_repo(&ref_consumer, &["rust-runtime"]);
    write_file(
        &ref_consumer.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let (ok, out, err) = run_hachi(
        &ref_consumer,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok, "ref install failed:\n{out}\n{err}");

    let ws_cargo_path = ref_consumer.join("runtime/Cargo.toml");
    let clean_ws_cargo = fs::read_to_string(&ws_cargo_path).unwrap();
    let owners_path = ref_consumer.join("runtime/dependency-owners.toml");
    let clean_owners = fs::read_to_string(&owners_path).unwrap();

    // 1. Replace git+rev+default-features=false with plain version pin `hachi-clock = "0.7.0"` -> MUST FAIL verify!
    let tampered_ws = clean_ws_cargo
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("hachi-clock =") {
                "hachi-clock = \"0.7.0\""
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    write_file(&ws_cargo_path, &tampered_ws);
    let (ok_v1, out_v1, _) = run_hachi(
        &ref_consumer,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_v1,
        "verify MUST fail when git+rev is replaced by plain version:\n{out_v1}"
    );
    let v1: Value = serde_json::from_str(&out_v1).unwrap();
    assert_eq!(v1["ok"], false);
    assert!(v1["wiring_drift_count"].as_u64().unwrap() >= 1, "{v1}");
    write_file(&ws_cargo_path, &clean_ws_cargo);

    // 2. Hijack `dependency-owners.toml` crate_path / package -> MUST FAIL verify!
    let hijacked_path = clean_owners.replace(
        "crates/shared/clock/infrastructure",
        "crates/other/infrastructure",
    );
    assert_ne!(hijacked_path, clean_owners);
    write_file(&owners_path, &hijacked_path);
    let (ok_v2, out_v2, _) = run_hachi(
        &ref_consumer,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_v2,
        "verify MUST fail when owner crate_path is hijacked:\n{out_v2}"
    );
    let v2: Value = serde_json::from_str(&out_v2).unwrap();
    assert!(v2["wiring_drift_count"].as_u64().unwrap() >= 1, "{v2}");

    let hijacked_pkg =
        clean_owners.replace("shared-clock-infrastructure", "shared-other-infrastructure");
    assert_ne!(hijacked_pkg, clean_owners);
    write_file(&owners_path, &hijacked_pkg);
    let (ok_v2b, out_v2b, _) = run_hachi(
        &ref_consumer,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_v2b,
        "verify MUST fail when owner package is hijacked:\n{out_v2b}"
    );
    write_file(&owners_path, &clean_owners);

    // 3. In-place `reference -> copy` switch MUST fail closed with `mode_mismatch`!
    let (ok_sw, out_sw, _) = run_hachi(
        &ref_consumer,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-runtime",
            "--mode",
            "copy",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_sw,
        "in-place reference->copy switch must fail closed:\n{out_sw}"
    );
    let sw: Value = serde_json::from_str(&out_sw).unwrap();
    assert_eq!(sw["conflicts"][0]["code"], "mode_mismatch", "{sw}");

    // B. Copy mode rejects `--feature`, and verify catches stale external dep/owner entries!
    let copy_consumer = tmp.path().join("copy-consumer");
    init_consumer_repo(&copy_consumer, &["rust-runtime"]);
    write_file(
        &copy_consumer.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n",
    );
    let (ok_cf, _, err_cf) = run_hachi(
        &copy_consumer,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-runtime",
            "--mode",
            "copy",
            "--feature",
            "wall-clock",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
        ],
    );
    assert!(!ok_cf, "copy mode must reject Cargo --feature");
    assert!(err_cf.contains("reference mode"), "{err_cf}");

    let (ok_ci, out_ci, err_ci) = run_hachi(
        &copy_consumer,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-runtime",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_ci, "copy install failed:\n{out_ci}\n{err_ci}");

    // Inject stale external dependency in copy-mode workspace -> verify MUST fail!
    let copy_ws_path = copy_consumer.join("runtime/Cargo.toml");
    let clean_copy_ws = fs::read_to_string(&copy_ws_path).unwrap();
    write_file(
        &copy_ws_path,
        &format!("{clean_copy_ws}hachi-clock = \"0.1.0\"\n"),
    );
    let (ok_cv, out_cv, _) = run_hachi(
        &copy_consumer,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_cv,
        "verify MUST reject stale external dep in copy mode:\n{out_cv}"
    );
    let cv: Value = serde_json::from_str(&out_cv).unwrap();
    assert!(cv["wiring_drift_count"].as_u64().unwrap() >= 1, "{cv}");
    write_file(&copy_ws_path, &clean_copy_ws);

    // C. Target-gated feature drift & upgrade dropping retained optional feature MUST both fail!
    let net_cat_v1 = tmp.path().join("net-cat-v1");
    let net_cat_v2 = tmp.path().join("net-cat-v2");
    let net_dist = tmp.path().join("net-dist");
    let notice = "hachi-network NOTICE\n";
    let port_lib = "pub trait NetPort { fn ok(&self) -> bool; }\n";
    let facade_lib = "pub struct NetFacade;\n";
    write_file(&net_dist.join("NOTICE"), notice);
    write_file(
        &net_dist.join("runtime/crates/network/domain/src/lib.rs"),
        port_lib,
    );
    let dist_digs = vec![
        ("NOTICE".to_string(), sha256_hex(notice.as_bytes())),
        (
            "runtime/crates/network/domain/src/lib.rs".to_string(),
            sha256_hex(port_lib.as_bytes()),
        ),
    ];
    let dist_sha = canonical_manifest_sha(&dist_digs);
    let tpl_sha = sha256_hex(facade_lib.as_bytes());
    let tpl_tree = canonical_manifest_sha(&[("lib.rs".to_string(), tpl_sha.clone())]);

    let make_net_cat = |dir: &Path, ver: &str, opt_feats: &str, gated: &str| {
        write_file(&dir.join("templates/rust-network/lib.rs"), facade_lib);
        let m = format!(
            r#"schema_version = 1
id = "rust-network"
version = "{ver}"
title = "Hexagonal Network"
summary = "Feature-gated transport."
category = "network"
capability = "network"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "hachi-network"
targets = ["rust-backend"]
msrv = "1.89"
license = "Apache-2.0"
availability = "installable"
features = ["http", "uds"]
tags = ["network", "http", "uds"]
requires_blocks = []
wraps_external = []
incompatible_external_owners = []
supported_modes = ["reference"]
default_mode = "reference"
reuse_kernel_port = false

[target_slots]
rust-backend = "network"

[provenance]
repo = "https://github.com/OpenGigantic/hachi-network.git"
subdir = "."
tag = "v{ver}"
rev = "2222222222222222222222222222222222222222"
distribution_tree_sha256 = "{dist_sha}"
templates_dir = "templates/rust-network"
templates_tree_sha256 = "{tpl_tree}"
notice_path = "NOTICE"
update_policy = "pinned"

[reference]
package_name = "hachi-network"
package_version = "{ver}"
default_features = false
optional_features = [{opt_feats}]

[reference.target_gated_features]
{gated}

[[reference.facade_files]]
source = "lib.rs"
dest = "src/lib.rs"

[[port_copy_files]]
source = "runtime/crates/network/domain/src/lib.rs"
dest = "src/lib.rs"

[[template_files]]
path = "lib.rs"
sha256 = "{tpl_sha}"

[[distribution_files]]
path = "NOTICE"
sha256 = "{n_sha}"

[[distribution_files]]
path = "runtime/crates/network/domain/src/lib.rs"
sha256 = "{p_sha}"
"#,
            n_sha = dist_digs[0].1,
            p_sha = dist_digs[1].1,
        );
        write_file(&dir.join("blocks/rust-network.toml"), &m);
    };
    make_net_cat(
        &net_cat_v1,
        "0.1.0",
        "\"http\", \"uds\"",
        "uds = \"cfg(unix)\"",
    );
    make_net_cat(&net_cat_v2, "0.2.0", "\"http\"", "");

    let net_consumer = tmp.path().join("net-consumer");
    init_consumer_repo(&net_consumer, &["rust-backend"]);
    write_file(
        &net_consumer.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n",
    );
    let (ok_n1, out_n1, err_n1) = run_hachi(
        &net_consumer,
        &[
            "blocks",
            "install",
            "rust-network",
            "--target",
            "rust-backend",
            "--feature",
            "http",
            "--feature",
            "uds",
            "--approve",
            "--extra-catalog",
            &net_cat_v1.display().to_string(),
            "--cache-dir",
            &net_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_n1, "net v1 install failed:\n{out_n1}\n{err_n1}");

    // Drop `[target.'cfg(unix)'.dependencies]` from owning crate -> verify MUST fail!
    let net_crate_cargo =
        net_consumer.join("backend/crates/shared/network/infrastructure/Cargo.toml");
    let clean_net_crate = fs::read_to_string(&net_crate_cargo).unwrap();
    let stripped = clean_net_crate
        .split("[target.")
        .next()
        .unwrap()
        .to_string();
    write_file(&net_crate_cargo, &stripped);
    let (ok_nv, out_nv, _) = run_hachi(
        &net_consumer,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &net_cat_v1.display().to_string(),
            "--cache-dir",
            &net_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_nv,
        "verify MUST fail when target-gated feature edge is dropped:\n{out_nv}"
    );
    write_file(&net_crate_cargo, &clean_net_crate);

    // Upgrade to v0.2.0 that removed `uds` -> MUST FAIL revalidating retained prior feature!
    let (ok_n2, _, err_n2) = run_hachi(
        &net_consumer,
        &[
            "blocks",
            "install",
            "rust-network",
            "--target",
            "rust-backend",
            "--extra-catalog",
            &net_cat_v2.display().to_string(),
            "--cache-dir",
            &net_dist.display().to_string(),
        ],
    );
    assert!(
        !ok_n2,
        "upgrade dropping previously locked feature 'uds' must fail"
    );
    assert!(err_n2.contains("uds"), "{err_n2}");
}

#[test]
fn discovery_progress_cursor_scope_local_owner_filters_and_precedence() {
    let tmp = TempDir::new("disc-hardening");
    let repo = tmp.path().join("consumer");
    init_consumer_repo(&repo, &["rust-runtime", "rust-backend"]);
    write_file(
        &repo.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/shared/clock/infrastructure\"]\n",
    );
    write_file(
        &repo.join("runtime/crates/shared/clock/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-clock-infrastructure\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &repo.join("runtime/crates/shared/clock/infrastructure/src/lib.rs"),
        "pub struct LocalClock;\n",
    );

    // 1. Forward progress under `--max-bytes 1024` with long ASCII & multibyte UTF-8 queries (zero panic, exact used_bytes)!
    let long_match = format!("clock {}", "x".repeat(350));
    let (ok_lm, out_lm, err_lm) = run_hachi(
        &repo,
        &[
            "blocks",
            "search",
            &long_match,
            "--max-bytes",
            "1024",
            "--format",
            "json",
        ],
    );
    assert!(ok_lm, "long matching query failed:\n{out_lm}\n{err_lm}");
    let out_lm_trimmed = out_lm.trim_end();
    assert!(
        out_lm_trimmed.len() <= 1024,
        "exceeded 1024: {}",
        out_lm_trimmed.len()
    );
    let lm: Value = serde_json::from_str(out_lm_trimmed).unwrap();
    assert_eq!(
        lm["budget"]["used_bytes"].as_u64().unwrap() as usize,
        out_lm_trimmed.len()
    );
    assert!(
        lm["returned"].as_u64().unwrap() >= 1,
        "must make forward progress: {lm}"
    );

    for q in ["x".repeat(600), "日本語クロック".repeat(50)] {
        let (ok_q, out_q, err_q) = run_hachi(
            &repo,
            &[
                "blocks",
                "search",
                &q,
                "--max-bytes",
                "1024",
                "--format",
                "json",
            ],
        );
        assert!(ok_q, "tight budget query failed:\n{out_q}\n{err_q}");
        let out_q_trimmed = out_q.trim_end();
        assert!(
            out_q_trimmed.len() <= 1024,
            "exceeded 1024: {}",
            out_q_trimmed.len()
        );
        let v: Value = serde_json::from_str(out_q_trimmed).unwrap();
        assert_eq!(
            v["budget"]["used_bytes"].as_u64().unwrap() as usize,
            out_q_trimmed.len()
        );
        assert!(
            v.get("hits").is_some() && v.get("next_cursor").is_some(),
            "{v}"
        );
    }

    // 2. Cursor scope binding: cursor from browse `--limit 1` MUST be rejected on filtered `clock --installable-only`!
    let (ok_p1, out_p1, err_p1) = run_hachi(
        &repo,
        &["blocks", "search", "--limit", "1", "--format", "json"],
    );
    assert!(ok_p1, "browse page 1 failed:\n{out_p1}\n{err_p1}");
    let p1: Value = serde_json::from_str(&out_p1).unwrap();
    let cursor = p1["next_cursor"].as_str().expect("next_cursor present");
    let (ok_reuse, _, err_reuse) = run_hachi(
        &repo,
        &[
            "blocks",
            "search",
            "clock",
            "--installable-only",
            "--cursor",
            cursor,
            "--format",
            "json",
        ],
    );
    assert!(!ok_reuse, "cross-filter cursor reuse must be rejected");
    assert!(err_reuse.contains("cursor"), "{err_reuse}");

    // 3. Local-owner filter accuracy: `--provider reqwest` MUST NOT recommend local `clock` owner!
    let (ok_prov, out_prov, err_prov) = run_hachi(
        &repo,
        &[
            "blocks",
            "search",
            "--provider",
            "reqwest",
            "--target",
            "rust-runtime",
            "--format",
            "json",
        ],
    );
    assert!(ok_prov, "provider search failed:\n{out_prov}\n{err_prov}");
    let prov: Value = serde_json::from_str(&out_prov).unwrap();
    assert_ne!(prov["recommended_action"], "reuse_local_owner", "{prov}");
    assert_eq!(prov["local_owners"].as_array().unwrap().len(), 0, "{prov}");

    // 4. Single-winner effective precedence + true SemVer ordering (`0.10.0 > 0.2.0`) + integrity & `create` validation!
    let write_meta_catalog = |dir: &Path, ver: &str, mode_override: &str, bad_sha: bool| {
        let m = format!(
            r#"schema_version = 1
id = "rust-clock"
version = "{ver}"
title = "External Override Clock {ver}"
summary = "External metadata override testing precedence."
category = "clock"
capability = "clock"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "std"
targets = ["rust-runtime"]
msrv = "1.89"
license = "Apache-2.0"
availability = "metadata_only"
features = ["wall-clock"]
tags = ["clock"]
requires_blocks = []
wraps_external = []
incompatible_external_owners = []
supported_modes = ["reference"]
default_mode = "{mode_override}"
reuse_kernel_port = true

[target_slots]
rust-runtime = "clock"

[provenance]
repo = "https://github.com/OpenGigantic/hachi-clock.git"
subdir = "."
tag = "v{ver}"
rev = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
distribution_tree_sha256 = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
templates_dir = ""
templates_tree_sha256 = ""
notice_path = "NOTICE"
update_policy = "pinned"
"#
        );
        let m_path = dir.join("blocks/rust-clock.toml");
        write_file(&m_path, &m);
        let m_sha = if bad_sha {
            "0000000000000000000000000000000000000000000000000000000000000000".to_string()
        } else {
            sha256_hex(m.as_bytes())
        };
        let idx_sha = canonical_manifest_sha(&[("blocks/rust-clock.toml".into(), m_sha.clone())]);
        let idx = format!(
            r#"schema_version = 1
catalog_id = "ext-{ver}"
catalog_version = "{ver}"
index_sha256 = "{idx_sha}"

[[entries]]
id = "rust-clock"
version = "{ver}"
manifest_path = "blocks/rust-clock.toml"
manifest_sha256 = "{m_sha}"
title = "External Override Clock {ver}"
summary = "External metadata override testing precedence."
category = "clock"
capability = "clock"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "std"
targets = ["rust-runtime"]
msrv = "1.89"
license = "Apache-2.0"
availability = "metadata_only"
features = ["wall-clock"]
tags = ["clock"]
requires_blocks = []
wraps_external = []
supported_modes = ["reference"]
default_mode = "{mode_override}"
reuse_kernel_port = true
"#
        );
        write_file(&dir.join("index.toml"), &idx);
    };

    let cat_02 = tmp.path().join("cat-0-2-0");
    let cat_010 = tmp.path().join("cat-0-10-0");
    let cat_bad_sha = tmp.path().join("cat-bad-sha");
    let cat_create = tmp.path().join("cat-create");
    write_meta_catalog(&cat_02, "0.2.0", "reference", false);
    write_meta_catalog(&cat_010, "0.10.0", "reference", false);
    write_meta_catalog(&cat_bad_sha, "0.3.0", "reference", true);
    write_meta_catalog(&cat_create, "0.4.0", "create", false);

    // SemVer 0.10.0 beats 0.2.0 AND external beats stack `0.1.0`; `search` and `show` agree on single winner!
    let (ok_prec, out_prec, err_prec) = run_hachi(
        &repo,
        &[
            "blocks",
            "search",
            "clock",
            "--extra-catalog",
            &cat_02.display().to_string(),
            "--extra-catalog",
            &cat_010.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_prec, "precedence search failed:\n{out_prec}\n{err_prec}");
    let prec: Value = serde_json::from_str(&out_prec).unwrap();
    assert_eq!(prec["hits"][0]["id"], "rust-clock");
    assert_eq!(
        prec["hits"][0]["version"], "0.10.0",
        "SemVer 0.10.0 must beat 0.2.0: {prec}"
    );
    assert_eq!(prec["hits"][0]["availability"], "metadata_only", "{prec}");
    assert!(
        !prec["warnings"].as_array().unwrap().is_empty(),
        "must warn on duplicate override"
    );

    let (ok_show, out_show, err_show) = run_hachi(
        &repo,
        &[
            "blocks",
            "show",
            "rust-clock",
            "--extra-catalog",
            &cat_02.display().to_string(),
            "--extra-catalog",
            &cat_010.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_show, "precedence show failed:\n{out_show}\n{err_show}");
    let show: Value = serde_json::from_str(&out_show).unwrap();
    assert_eq!(show["version"], "0.10.0");
    assert_eq!(show["availability"], "metadata_only");

    // Bad external manifest_sha256 -> FAILS CLOSED!
    let (ok_bad, _, err_bad) = run_hachi(
        &repo,
        &[
            "blocks",
            "show",
            "rust-clock",
            "--extra-catalog",
            &cat_bad_sha.display().to_string(),
        ],
    );
    assert!(!ok_bad, "bad external manifest_sha256 must fail closed");
    assert!(err_bad.contains("manifest SHA-256 mismatch"), "{err_bad}");

    // `default_mode = "create"` -> FAILS CLOSED!
    let (ok_cr, _, err_cr) = run_hachi(
        &repo,
        &[
            "blocks",
            "search",
            "clock",
            "--extra-catalog",
            &cat_create.display().to_string(),
        ],
    );
    assert!(!ok_cr, "default_mode=create must be rejected");
    assert!(err_cr.contains("create"), "{err_cr}");

    // 5. CLI validation bounds (`limit` 1..=100, `max_bytes` 1024..=65536), text cap, and `--approve --format text`!
    for bad_args in [
        vec!["blocks", "search", "--limit", "0"],
        vec!["blocks", "search", "--limit", "101"],
        vec!["blocks", "search", "--max-bytes", "512"],
        vec!["blocks", "search", "--max-bytes", "70000"],
    ] {
        let (ok_b, _, _) = run_hachi(&repo, &bad_args);
        assert!(!ok_b, "invalid CLI args {bad_args:?} must be rejected");
    }
    let (ok_txt, out_txt, err_txt) = run_hachi(
        &repo,
        &[
            "blocks",
            "search",
            "--max-bytes",
            "1024",
            "--format",
            "text",
        ],
    );
    assert!(ok_txt, "text search failed:\n{out_txt}\n{err_txt}");
    assert!(
        out_txt.len() <= 1024,
        "text search exceeded max_bytes: {}",
        out_txt.len()
    );

    // `--approve --format text` renders a human-readable text receipt (not raw JSON).
    let (dist_repo, rev, dist_digests, dist_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &dist_repo,
        &rev,
        &dist_digests,
        &dist_tree,
    );
    let txt_consumer = tmp.path().join("txt-receipt-consumer");
    init_consumer_repo(&txt_consumer, &["rust-runtime"]);
    write_file(
        &txt_consumer.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n",
    );
    let (ok_tr, out_tr, err_tr) = run_hachi(
        &txt_consumer,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-runtime",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "text",
        ],
    );
    assert!(ok_tr, "text approve failed:\n{out_tr}\n{err_tr}");
    assert!(
        out_tr.starts_with("[APPLIED]"),
        "expected text receipt, got:\n{out_tr}"
    );
}

#[test]
fn guided_mcp_output_schema_parity_and_mechanical_blocks_workflow() {
    let tmp = TempDir::new("guided-mcp");
    let (dist_repo, rev, dist_digests, dist_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &dist_repo,
        &rev,
        &dist_digests,
        &dist_tree,
    );

    let repo = tmp.path().join("consumer");
    init_consumer_repo(&repo, &["rust-runtime"]);
    write_file(
        &repo.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    // Stage the self-contained clock catalog as the repo's project-local catalog (`.hachi/catalog`)
    // so both `hachi_blocks_*` and `Workflow::Blocks` discover and verify the exact same catalog layer.
    let copy_dir_all = |src: &Path, dst: &Path| {
        let mut stack = vec![(src.to_path_buf(), dst.to_path_buf())];
        while let Some((s, d)) = stack.pop() {
            fs::create_dir_all(&d).unwrap();
            for entry in fs::read_dir(&s).unwrap() {
                let p = entry.unwrap().path();
                let target = d.join(p.file_name().unwrap());
                if p.is_dir() {
                    stack.push((p, target));
                } else {
                    fs::copy(&p, &target).unwrap();
                }
            }
        }
    };
    copy_dir_all(&ext_cat, &repo.join(".hachi/product/catalog"));

    // Spawn MCP server WITHOUT `--offline` to verify closed-world read-only annotations & behavior.
    let mut mcp = McpClient::spawn_online();
    let list_resp = mcp.list_tools();
    let tools = list_resp["result"]["tools"].as_array().unwrap();
    let mut schemas: BTreeMap<String, Value> = BTreeMap::new();
    for tool in tools {
        let name = tool["name"].as_str().unwrap();
        if name.starts_with("hachi_blocks_") {
            assert_eq!(tool["annotations"]["openWorldHint"], false, "{tool}");
            assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
            schemas.insert(name.to_string(), tool["outputSchema"].clone());
        }
    }
    assert_eq!(schemas.len(), 4);

    let assert_matches_schema = |name: &str, resp: &Value| {
        let schema = &schemas[name];
        let props = schema["properties"].as_object().unwrap();
        let req = schema["required"].as_array().unwrap();
        let structured = resp["result"]["structuredContent"]
            .as_object()
            .unwrap_or_else(|| panic!("{name} missing structuredContent: {resp}"));
        for k in structured.keys() {
            assert!(
                props.contains_key(k),
                "{name} returned undeclared top-level key '{k}' (schema keys: {:?})",
                props.keys().collect::<Vec<_>>()
            );
        }
        for r in req {
            let rk = r.as_str().unwrap();
            assert!(
                structured.contains_key(rk),
                "{name} missing required schema key '{rk}'"
            );
        }
    };

    // 1. Verify ALL 4 tools bare AND with `guide: true` (uses `repo_dir`, suggests `"blocks"`, exact schema parity, bounded search!).
    let (s_resp, s_text) = mcp.call(
        "hachi_blocks_search",
        json!({ "repo_dir": repo, "query": "clock", "max_bytes": 1024, "guide": true }),
    );
    assert_eq!(s_resp["result"]["isError"], false, "{s_text}");
    assert!(
        s_text.len() <= 1024,
        "guided search exceeded max_bytes=1024: {}",
        s_text.len()
    );
    assert_matches_schema("hachi_blocks_search", &s_resp);
    let sv: Value = serde_json::from_str(&s_text).unwrap();
    assert_eq!(
        sv["budget"]["used_bytes"].as_u64().unwrap() as usize,
        s_text.len()
    );
    assert_eq!(
        sv["guidance"]["next_step"]["arguments"]["workflow"], "blocks",
        "{sv}"
    );

    let (sh_resp, sh_text) = mcp.call(
        "hachi_blocks_show",
        json!({ "repo_dir": repo, "id": "rust-clock", "guide": true }),
    );
    assert_eq!(sh_resp["result"]["isError"], false, "{sh_text}");
    assert_matches_schema("hachi_blocks_show", &sh_resp);
    let shv: Value = serde_json::from_str(&sh_text).unwrap();
    assert_eq!(
        shv["guidance"]["next_step"]["arguments"]["workflow"], "blocks",
        "{shv}"
    );

    let (in_resp, in_text) = mcp.call(
        "hachi_blocks_install",
        json!({
            "repo_dir": repo,
            "id": "rust-clock",
            "target": "rust-runtime",
            "mode": "reference",
            "extra_catalogs": [ext_cat.display().to_string()],
            "cache_dirs": [dist_repo.display().to_string()],
            "guide": true
        }),
    );
    assert_eq!(in_resp["result"]["isError"], false, "{in_text}");
    assert_matches_schema("hachi_blocks_install", &in_resp);
    let inv: Value = serde_json::from_str(&in_text).unwrap();
    assert_eq!(
        inv["guidance"]["next_step"]["arguments"]["workflow"], "blocks",
        "{inv}"
    );

    let (vr_resp, vr_text) = mcp.call(
        "hachi_blocks_verify",
        json!({ "repo_dir": repo, "guide": true }),
    );
    assert_eq!(vr_resp["result"]["isError"], false, "{vr_text}");
    assert_matches_schema("hachi_blocks_verify", &vr_resp);
    let vrv: Value = serde_json::from_str(&vr_text).unwrap();
    assert_eq!(
        vrv["guidance"]["next_step"]["arguments"]["workflow"], "blocks",
        "{vrv}"
    );

    // 2. Mechanical `Workflow::Blocks`:
    //    (a) Fresh repo with no lock and no local owners -> `verify` WITHOUT `hachi_blocks_search` MUST FAIL!
    let (_, wf_text) = mcp.call(
        "hachi_workflow_start",
        json!({ "repo_dir": repo, "workflow": "blocks", "scope": "repository" }),
    );
    let wf: Value = serde_json::from_str(&wf_text).unwrap();
    let token = wf["token"].as_str().unwrap().to_string();
    let _ = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "submit", "inputs": { "capability": "clock" } }),
    );
    let (_, fail_ver_text) = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "verify" }),
    );
    let fail_ver: Value = serde_json::from_str(&fail_ver_text).unwrap();
    assert_eq!(
        fail_ver["status"], "failed",
        "blocks workflow must fail verify before discovery/install: {fail_ver}"
    );
    assert_eq!(fail_ver["error_code"], "VERIFICATION_FAILED");

    //    (b) Calling `hachi_blocks_search` with `token` satisfies reuse-first discovery -> `verify` completes!
    let (ts_resp, ts_text) = mcp.call(
        "hachi_blocks_search",
        json!({ "repo_dir": repo, "query": "clock", "token": token, "max_bytes": 1024 }),
    );
    assert_eq!(ts_resp["result"]["isError"], false, "{ts_text}");
    assert!(ts_text.len() <= 1024);
    let (_, ok_ver_text) = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "verify" }),
    );
    let ok_ver: Value = serde_json::from_str(&ok_ver_text).unwrap();
    assert_eq!(ok_ver["status"], "complete", "{ok_ver}");

    //    (c) Install `rust-clock`, tamper Cargo.toml -> `Workflow::Blocks` detects staleness AND fails verify until fixed!
    let (_, plan_text) = mcp.call(
        "hachi_blocks_install",
        json!({
            "repo_dir": repo,
            "id": "rust-clock",
            "target": "rust-runtime",
            "mode": "reference",
            "extra_catalogs": [ext_cat.display().to_string()],
            "cache_dirs": [dist_repo.display().to_string()],
        }),
    );
    let plan: Value = serde_json::from_str(&plan_text).unwrap();
    let (ap_resp, ap_text) = mcp.call(
        "hachi_apply_plan",
        json!({ "repo_dir": repo, "plan": plan, "approve": true }),
    );
    assert_eq!(ap_resp["result"]["isError"], false, "{ap_text}");

    let (_, st_text) = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "status" }),
    );
    let st: Value = serde_json::from_str(&st_text).unwrap();
    assert_eq!(
        st["status"], "blocked",
        "lockfile install must stale open blocks workflow: {st}"
    );

    let _ = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "refresh" }),
    );
    let (_, clean_ver_text) = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "verify" }),
    );
    let clean_ver: Value = serde_json::from_str(&clean_ver_text).unwrap();
    assert_eq!(clean_ver["status"], "complete", "{clean_ver}");

    // Tamper `runtime/Cargo.toml` (`hachi-clock = "0.7.0"`), refresh & verify -> MUST FAIL!
    let ws_path = repo.join("runtime/Cargo.toml");
    let clean_ws = fs::read_to_string(&ws_path).unwrap();
    let bad_ws = clean_ws
        .lines()
        .map(|l| {
            if l.trim_start().starts_with("hachi-clock =") {
                "hachi-clock = \"0.7.0\""
            } else {
                l
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    write_file(&ws_path, &bad_ws);
    let _ = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "refresh" }),
    );
    let (_, drift_ver_text) = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "verify" }),
    );
    let drift_ver: Value = serde_json::from_str(&drift_ver_text).unwrap();
    assert_eq!(
        drift_ver["status"], "failed",
        "Workflow::Blocks MUST fail verify on live Cargo wiring drift: {drift_ver}"
    );
    assert_eq!(drift_ver["error_code"], "VERIFICATION_FAILED");

    write_file(&ws_path, &clean_ws);
    let _ = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "refresh" }),
    );
    let (_, fixed_ver_text) = mcp.call(
        "hachi_workflow_step",
        json!({ "token": token, "event": "verify" }),
    );
    let fixed_ver: Value = serde_json::from_str(&fixed_ver_text).unwrap();
    assert_eq!(fixed_ver["status"], "complete", "{fixed_ver}");

    mcp.finish();
}

#[test]
fn portable_hachi_export_clean_distribution_roundtrip() {
    let tmp = TempDir::new("portable-export");
    // 1. Create a Hachi-managed source repo (with `.hachi/` config + identity marker) inside TempDir.
    let (src_repo, _, _, _) = create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    write_file(
        &src_repo.join(".hachi/hachi.toml"),
        "[hachi]\nrepo = \"https://github.com/mikhilraj/hachi.git\"\nversion = \"v1.4.6\"\n",
    );
    write_file(
        &src_repo.join(".hachi/config/project.toml"),
        "[project]\nname = \"clock\"\ndisplay_name = \"Clock\"\nenv_prefix = \"CLOCK\"\nc_prefix = \"clock\"\nkotlin_base_package = \"org.example.clock\"\n",
    );
    write_file(
        &src_repo.join(".hachi/product/product.toml"),
        "[targets]\nactive = [\"rust-runtime\"]\n",
    );
    git_track_all(&src_repo);
    run_git(
        &src_repo,
        &["commit", "-q", "-m", "chore: add hachi config"],
    );

    // 2. Run REAL `hachi export --git-init --tag v0.1.0` to produce a zero-trace clean distribution!
    let exported = tmp.path().join("exported-clock");
    let (ok_exp, out_exp, err_exp) = run_hachi(
        &src_repo,
        &[
            "export",
            "--output",
            &exported.display().to_string(),
            "--git-init",
            "--tag",
            "v0.1.0",
            "--author-name",
            "Rusty",
            "--author-email",
            "5301274+mikhilraj@users.noreply.github.com",
        ],
    );
    assert!(ok_exp, "hachi export failed:\n{out_exp}\n{err_exp}");
    assert!(
        !exported.join(".hachi").exists(),
        "clean export must strip .hachi/"
    );

    // Compute exact exported tree digests & HEAD rev!
    let export_rev = run_git(&exported, &["rev-parse", "HEAD"]);
    let mut dist_digests = Vec::new();
    let mut stack = vec![exported.clone()];
    while let Some(cur) = stack.pop() {
        for entry in fs::read_dir(&cur).unwrap() {
            let p = entry.unwrap().path();
            if p.file_name().is_some_and(|n| n == ".git") {
                continue;
            }
            if p.is_dir() {
                stack.push(p);
            } else {
                let rel = p
                    .strip_prefix(&exported)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                dist_digests.push((rel, sha256_hex(fs::read(&p).unwrap())));
            }
        }
    }
    dist_digests.sort();
    let dist_tree = canonical_manifest_sha(&dist_digests);
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &exported,
        &export_rev,
        &dist_digests,
        &dist_tree,
    );

    // 3. Install exported distribution into a consumer in BOTH `copy` AND `reference` modes, always running on CI!
    for mode in ["copy", "reference"] {
        let consumer = tmp.path().join(format!("export-consumer-{mode}"));
        init_consumer_repo(&consumer, &["rust-runtime"]);
        write_file(
            &consumer.join("runtime/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let (ok, out, err) = run_hachi(
            &consumer,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-runtime",
                "--mode",
                mode,
                "--approve",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &exported.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok, "portable export {mode} install failed:\n{out}\n{err}");

        let cargo_out = Command::new("cargo")
            .current_dir(consumer.join("runtime"))
            .args(["test", "--workspace"])
            .output()
            .expect("cargo test portable export");
        assert!(
            cargo_out.status.success(),
            "portable export {mode} cargo test failed:\n{}\n{}",
            String::from_utf8_lossy(&cargo_out.stdout),
            String::from_utf8_lossy(&cargo_out.stderr)
        );
        git_track_all(&consumer);
        let (ok_b, out_b, err_b) = run_hachi(&consumer, &["boundaries"]);
        assert!(ok_b, "portable export {mode} boundaries:\n{out_b}\n{err_b}");
        let (ok_m, out_m, err_m) = run_hachi(&consumer, &["module-files"]);
        assert!(
            ok_m,
            "portable export {mode} module-files:\n{out_m}\n{err_m}"
        );
        let (ok_v, out_v, err_v) = run_hachi(
            &consumer,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &exported.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok_v, "portable export {mode} verify:\n{out_v}\n{err_v}");
        let v: Value = serde_json::from_str(&out_v).unwrap();
        assert_eq!(v["ok"], true);

        // Strict target audit on the exported clean consumer MUST pass with 0 warnings!
        let (ok_a, out_a, err_a) = run_hachi(
            &consumer,
            &[
                "audit",
                "--scope",
                "target",
                "--target",
                "rust-runtime",
                "--format",
                "json",
                "--fail-on",
                "warning",
            ],
        );
        assert!(
            ok_a,
            "portable export {mode} strict audit failed:\n{out_a}\n{err_a}"
        );

        // Live drift detection on the exported clean consumer!
        let facade =
            consumer.join("runtime/crates/shared/clock/infrastructure/src/adapters/facade.rs");
        let orig_facade = fs::read_to_string(&facade).unwrap();
        fs::remove_file(&facade).unwrap();
        let (ok_d, out_d, _) = run_hachi(
            &consumer,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &exported.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_d,
            "portable export {mode} verify must fail on missing file:\n{out_d}"
        );
        write_file(&facade, &orig_facade);
    }
}

#[test]
fn all_advertised_rust_targets_pass_strict_audit_and_tests_in_copy_and_reference() {
    // Verifies zero audit findings (`--fail-on warning`) with ZERO exemptions across ALL THREE
    // advertised Rust targets (`rust-runtime`, `rust-sdk`, `rust-backend` with and without
    // shared-kernel-domain) in BOTH `copy` AND `reference` modes!
    let tmp = TempDir::new("all-targets-audit");
    let (dist_repo, rev, dist_digests, dist_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &dist_repo,
        &rev,
        &dist_digests,
        &dist_tree,
    );

    let matrix: [(&str, &str, &str, bool); 8] = [
        ("rust-runtime", "runtime", "copy", false),
        ("rust-runtime", "runtime", "reference", false),
        ("rust-sdk", "sdk", "copy", false),
        ("rust-sdk", "sdk", "reference", false),
        ("rust-backend", "backend", "copy", false),
        ("rust-backend", "backend", "reference", false),
        ("rust-backend", "backend", "copy", true),
        ("rust-backend", "backend", "reference", true),
    ];

    for (target, ws, mode, with_kernel) in matrix {
        let consumer = tmp.path().join(format!(
            "{target}-{mode}-{}",
            if with_kernel { "kernel" } else { "standalone" }
        ));
        init_consumer_repo(&consumer, &["_cross_target", target]);

        let mut ws_toml = "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n".to_string();
        if with_kernel {
            write_file(
                &consumer.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
                "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            );
            write_file(
                &consumer.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
                "pub mod clock;\npub use clock::{Clock, Timestamp};\n",
            );
            write_file(
                &consumer.join("contracts/crates/shared/kernel/domain/src/clock.rs"),
                "#[derive(Clone, Copy, Debug, Eq, PartialEq)]\npub struct Timestamp(i64);\nimpl Timestamp {\n    pub fn from_unix_millis(m: i64) -> Self { Self(m) }\n    pub fn as_unix_millis(&self) -> i64 { self.0 }\n}\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }\n",
            );
            ws_toml.push_str("\n[workspace.dependencies]\nshared-kernel-domain = { path = \"../contracts/crates/shared/kernel/domain\" }\n");
        }
        write_file(&consumer.join(format!("{ws}/Cargo.toml")), &ws_toml);

        let (ok, out, err) = run_hachi(
            &consumer,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                target,
                "--mode",
                mode,
                "--approve",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            ok,
            "{target}/{mode}/kernel={with_kernel} install failed:\n{out}\n{err}"
        );

        let cargo_out = Command::new("cargo")
            .current_dir(consumer.join(ws))
            .args(["test", "--workspace"])
            .output()
            .expect("cargo test matrix");
        assert!(
            cargo_out.status.success(),
            "{target}/{mode}/kernel={with_kernel} cargo test failed:\n{}\n{}",
            String::from_utf8_lossy(&cargo_out.stdout),
            String::from_utf8_lossy(&cargo_out.stderr)
        );

        git_track_all(&consumer);
        let (ok_b, out_b, err_b) = run_hachi(&consumer, &["boundaries"]);
        assert!(
            ok_b,
            "{target}/{mode}/kernel={with_kernel} boundaries failed:\n{out_b}\n{err_b}"
        );
        let (ok_m, out_m, err_m) = run_hachi(&consumer, &["module-files"]);
        assert!(
            ok_m,
            "{target}/{mode}/kernel={with_kernel} module-files failed:\n{out_m}\n{err_m}"
        );

        let (ok_v, out_v, err_v) = run_hachi(
            &consumer,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            ok_v,
            "{target}/{mode}/kernel={with_kernel} verify failed:\n{out_v}\n{err_v}"
        );
        let vr: Value = serde_json::from_str(&out_v).unwrap();
        assert_eq!(vr["ok"], true);
        assert_eq!(vr["wiring_drift_count"], 0);

        let (ok_a, out_a, err_a) = run_hachi(
            &consumer,
            &[
                "audit",
                "--scope",
                "target",
                "--target",
                target,
                "--format",
                "json",
                "--fail-on",
                "warning",
            ],
        );
        assert!(
            ok_a,
            "{target}/{mode}/kernel={with_kernel} strict audit failed:\n{out_a}\n{err_a}"
        );
        let audit: Value = serde_json::from_str(&out_a).unwrap();
        assert_eq!(
            audit["summary"]["total"], 0,
            "{target}/{mode}/kernel={with_kernel} audit had findings: {audit}"
        );
    }
}

#[test]
fn verify_rejects_wrong_local_workspace_paths_extra_owns_external_and_tampered_partial_locks() {
    let tmp = TempDir::new("verify-zero-trust");
    let (dist_repo, rev, dist_digests, dist_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &dist_repo,
        &rev,
        &dist_digests,
        &dist_tree,
    );

    let run_verify = |consumer: &Path| -> (bool, Value) {
        let (ok, out, _) = run_hachi(
            consumer,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        let val: Value =
            serde_json::from_str(&out).unwrap_or_else(|e| panic!("bad json ({e}): {out}"));
        (ok, val)
    };

    for mode in ["copy", "reference"] {
        let consumer = tmp.path().join(format!("runtime-{mode}"));
        init_consumer_repo(&consumer, &["rust-runtime"]);
        write_file(
            &consumer.join("runtime/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let (ok, out, err) = run_hachi(
            &consumer,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-runtime",
                "--mode",
                mode,
                "--approve",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok, "{mode} install failed:\n{out}\n{err}");

        let ws_path = consumer.join("runtime/Cargo.toml");
        let clean_ws = fs::read_to_string(&ws_path).unwrap();
        let owners_path = consumer.join("runtime/dependency-owners.toml");
        let clean_owners = fs::read_to_string(&owners_path).unwrap();
        let lock_path = consumer.join(".hachi/blocks.lock.toml");
        let clean_lock = fs::read_to_string(&lock_path).unwrap();

        // 1. Mutate `[workspace.dependencies].shared-clock-domain.path` to `crates/shared/clock/wrong` -> MUST FAIL!
        let bad_dom_path = clean_ws.replace(
            "shared-clock-domain = { path = \"crates/shared/clock/domain\" }",
            "shared-clock-domain = { path = \"crates/shared/clock/wrong\" }",
        );
        assert_ne!(bad_dom_path, clean_ws);
        write_file(&ws_path, &bad_dom_path);
        let (ok_d, vd) = run_verify(&consumer);
        assert!(
            !ok_d,
            "{mode}: wrong shared-clock-domain path MUST fail verify: {vd}"
        );
        assert!(vd["wiring_drift_count"].as_u64().unwrap() >= 1, "{vd}");

        // 2. Mutate `shared-clock-infrastructure` path / alias -> MUST FAIL!
        let bad_inf_path = clean_ws.replace(
            "shared-clock-infrastructure = { path = \"crates/shared/clock/infrastructure\" }",
            "shared-clock-infrastructure = { path = \"crates/shared/clock/infrastructure\", package = \"spoof\" }",
        );
        assert_ne!(bad_inf_path, clean_ws);
        write_file(&ws_path, &bad_inf_path);
        let (ok_i, vi) = run_verify(&consumer);
        assert!(
            !ok_i,
            "{mode}: aliased shared-clock-infrastructure MUST fail verify: {vi}"
        );
        write_file(&ws_path, &clean_ws);

        // 3. Adding an UNRELATED `[owners.custom-http]` MUST still pass, while appending
        //    `"unrelated-dep"` to the managed slot's `owns_external` MUST FAIL in BOTH modes!
        let with_unrelated_owner = format!(
            "{clean_owners}\n[owners.custom-http]\ncrate_path = \"crates/shared/http/infrastructure\"\npackage = \"shared-http-infrastructure\"\nowns_external = [\"reqwest\"]\n"
        );
        write_file(&owners_path, &with_unrelated_owner);
        let (ok_u, vu) = run_verify(&consumer);
        assert!(
            ok_u,
            "{mode}: unrelated [owners.custom-http] must be preserved: {vu}"
        );

        let extra_managed_ext = if mode == "copy" {
            clean_owners.replace("owns_external = []", "owns_external = [\"unrelated-dep\"]")
        } else {
            clean_owners.replace(
                "owns_external = [\"hachi-clock\"]",
                "owns_external = [\"hachi-clock\", \"unrelated-dep\"]",
            )
        };
        assert_ne!(extra_managed_ext, clean_owners);
        write_file(&owners_path, &extra_managed_ext);
        let (ok_e, ve) = run_verify(&consumer);
        assert!(
            !ok_e,
            "{mode}: appending unrelated-dep to managed owns_external MUST fail verify: {ve}"
        );
        assert!(ve["wiring_drift_count"].as_u64().unwrap() >= 1, "{ve}");
        write_file(&owners_path, &clean_owners);

        // 4a. Mixed lock version (`0.2.0` vs catalog `0.1.0`) -> MUST FAIL!
        let bad_ver_lock = clean_lock.replacen("version = \"0.1.0\"", "version = \"0.2.0\"", 1);
        assert_ne!(bad_ver_lock, clean_lock);
        write_file(&lock_path, &bad_ver_lock);
        let (ok_mv, vmv) = run_verify(&consumer);
        assert!(
            !ok_mv,
            "{mode}: mixed lock version 0.2.0 vs catalog 0.1.0 MUST fail verify: {vmv}"
        );
        assert_eq!(vmv["blocks"][0]["catalog_integrity_ok"], false);

        // 4b. Zeroed `notice_sha256` -> MUST FAIL!
        let bad_notice_lock = clean_lock
            .lines()
            .map(|l| {
                if l.starts_with("notice_sha256 = ") {
                    format!("notice_sha256 = \"{}\"", "0".repeat(64))
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
            + "\n";
        assert_ne!(bad_notice_lock, clean_lock);
        write_file(&lock_path, &bad_notice_lock);
        let (ok_bn, vbn) = run_verify(&consumer);
        assert!(
            !ok_bn,
            "{mode}: zeroed notice_sha256 MUST fail verify: {vbn}"
        );
        assert_eq!(vbn["blocks"][0]["catalog_integrity_ok"], false);

        // 4c. Partial lock: removing the last `[[blocks.*.files]]` record -> MUST FAIL!
        let marker = "[[blocks.\"rust-runtime::rust-clock\".files]]";
        let last_idx = clean_lock.rfind(marker).expect("at least one files entry");
        let partial_lock = clean_lock[..last_idx].to_string();
        write_file(&lock_path, &partial_lock);
        let (ok_pl, vpl) = run_verify(&consumer);
        assert!(
            !ok_pl,
            "{mode}: partial lock missing last [[blocks.*.files]] entry MUST fail verify: {vpl}"
        );
        assert!(vpl["wiring_drift_count"].as_u64().unwrap() >= 1, "{vpl}");

        // 4d. Unexpected / bogus file path in lock -> MUST FAIL!
        let extra_file_lock = format!(
            "{clean_lock}\n{marker}\npath = \"runtime/bogus.rs\"\nbase_sha256 = \"{}\"\n",
            "a".repeat(64)
        );
        write_file(&lock_path, &extra_file_lock);
        let (ok_ef, vef) = run_verify(&consumer);
        assert!(
            !ok_ef,
            "{mode}: unexpected managed file path in lock MUST fail verify: {vef}"
        );

        // 4e. Duplicate file entry in lock -> MUST FAIL!
        let dup_entry = &clean_lock[last_idx..];
        let dup_lock = format!("{clean_lock}\n{dup_entry}");
        write_file(&lock_path, &dup_lock);
        let (ok_df, vdf) = run_verify(&consumer);
        assert!(
            !ok_df,
            "{mode}: duplicate managed file entry in lock MUST fail verify: {vdf}"
        );

        write_file(&lock_path, &clean_lock);
        let (ok_clean, vclean) = run_verify(&consumer);
        assert!(
            ok_clean,
            "{mode}: restored clean workspace must pass verify: {vclean}"
        );
    }

    // 5. Reused `shared-kernel-domain` path tamper on `rust-backend` -> MUST FAIL!
    let backend = tmp.path().join("backend-kernel-tamper");
    init_consumer_repo(&backend, &["_cross_target", "rust-backend"]);
    write_file(
        &backend.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &backend.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        "pub mod clock;\npub use clock::{Clock, Timestamp};\n",
    );
    write_file(
        &backend.join("contracts/crates/shared/kernel/domain/src/clock.rs"),
        "#[derive(Clone, Copy, Debug, Eq, PartialEq)]\npub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }\n",
    );
    write_file(
        &backend.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace.dependencies]\nshared-kernel-domain = { path = \"../contracts/crates/shared/kernel/domain\" }\n",
    );
    let (ok_bi, out_bi, err_bi) = run_hachi(
        &backend,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_bi, "backend kernel install failed:\n{out_bi}\n{err_bi}");

    let b_ws_path = backend.join("backend/Cargo.toml");
    let clean_b_ws = fs::read_to_string(&b_ws_path).unwrap();
    let bad_k_ws = clean_b_ws.replace(
        "../contracts/crates/shared/kernel/domain",
        "../contracts/crates/shared/wrong/domain",
    );
    assert_ne!(bad_k_ws, clean_b_ws);
    write_file(&b_ws_path, &bad_k_ws);
    let (ok_bk, vbk) = run_verify(&backend);
    assert!(
        !ok_bk,
        "tampered shared-kernel-domain path MUST fail verify: {vbk}"
    );
    assert!(vbk["wiring_drift_count"].as_u64().unwrap() >= 1, "{vbk}");
}

#[test]
fn verify_rejects_build_dep_cycles_and_forged_cargo_toml_hashes_while_preserving_local_edits_and_inheritance()
 {
    let tmp = TempDir::new("build-deps-cargo-hashes");
    let (dist_repo, rev, dist_digests, dist_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &dist_repo,
        &rev,
        &dist_digests,
        &dist_tree,
    );
    let git_url = format!("file://{}", dist_repo.display());

    let run_verify = |repo: &Path| -> (bool, Value) {
        let (ok, out, err) = run_hachi(
            repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        let parsed: Value = serde_json::from_str(&out)
            .unwrap_or_else(|e| panic!("verify JSON ({e}): {out}\n{err}"));
        (ok && parsed["ok"] == true, parsed)
    };

    let replace_locked_file_sha = |lock_text: &str, file_path: &str, new_sha: &str| -> String {
        let mut lines: Vec<String> = lock_text.lines().map(str::to_string).collect();
        let needle = format!("path = \"{file_path}\"");
        let mut replaced = false;
        for i in 0..lines.len() {
            if lines[i].trim() == needle {
                assert!(
                    i + 1 < lines.len() && lines[i + 1].trim().starts_with("base_sha256 = "),
                    "expected base_sha256 right after {needle}"
                );
                lines[i + 1] = format!("base_sha256 = \"{new_sha}\"");
                replaced = true;
                break;
            }
        }
        assert!(replaced, "path {file_path} not found in lock:\n{lock_text}");
        lines.join("\n") + "\n"
    };

    // 1. SDK target (`rust-sdk`) in BOTH `copy` and `reference` modes:
    //    build-dep cycles, target-gated build-dep cycles, forged Cargo.toml base_sha256,
    //    and legitimate local-edit reporting preservation.
    for mode in ["copy", "reference"] {
        let consumer = tmp.path().join(format!("sdk-{mode}"));
        init_consumer_repo(&consumer, &["_cross_target", "rust-sdk"]);
        write_file(
            &consumer.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n",
        );

        let mut args = vec![
            "blocks".to_string(),
            "install".to_string(),
            "rust-clock".to_string(),
            "--target".to_string(),
            "rust-sdk".to_string(),
            "--mode".to_string(),
            mode.to_string(),
            "--approve".to_string(),
            "--extra-catalog".to_string(),
            ext_cat.display().to_string(),
            "--cache-dir".to_string(),
            dist_repo.display().to_string(),
            "--format".to_string(),
            "json".to_string(),
        ];
        if mode == "reference" {
            args.push("--reference-git-url".to_string());
            args.push(git_url.clone());
        }
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (ok_i, out_i, err_i) = run_hachi(&consumer, &arg_refs);
        assert!(ok_i, "sdk {mode} install failed:\n{out_i}\n{err_i}");

        let (ok0, v0) = run_verify(&consumer);
        assert!(ok0, "sdk {mode} clean verify must pass: {v0}");
        assert_eq!(v0["modified_files"], 0);

        let dom_cargo_path = consumer.join("sdk/crates/shared/clock/domain/Cargo.toml");
        let infra_cargo_path = consumer.join("sdk/crates/shared/clock/infrastructure/Cargo.toml");
        let lock_path = consumer.join(".hachi/blocks.lock.toml");
        let clean_dom_cargo = fs::read_to_string(&dom_cargo_path).unwrap();
        let clean_infra_cargo = fs::read_to_string(&infra_cargo_path).unwrap();
        let clean_lock = fs::read_to_string(&lock_path).unwrap();

        // 1a. Domain `[build-dependencies]` cycle -> MUST FAIL!
        let dom_build_cycle = format!(
            "{clean_dom_cargo}\n[build-dependencies]\nshared-clock-infrastructure = {{ workspace = true }}\n"
        );
        write_file(&dom_cargo_path, &dom_build_cycle);
        let (ok_bc, vbc) = run_verify(&consumer);
        assert!(
            !ok_bc,
            "sdk {mode}: domain [build-dependencies] cycle MUST fail verify: {vbc}"
        );
        assert!(vbc["wiring_drift_count"].as_u64().unwrap() >= 1, "{vbc}");

        // 1b. Domain `[build-dependencies]` cycle + forged lock `base_sha256` -> MUST STILL FAIL!
        let forged_dom_lock = replace_locked_file_sha(
            &clean_lock,
            "sdk/crates/shared/clock/domain/Cargo.toml",
            &sha256_hex(dom_build_cycle.as_bytes()),
        );
        write_file(&lock_path, &forged_dom_lock);
        let (ok_bcf, vbcf) = run_verify(&consumer);
        assert!(
            !ok_bcf,
            "sdk {mode}: domain build-dep cycle with forged Cargo.toml lock SHA MUST fail: {vbcf}"
        );
        write_file(&lock_path, &clean_lock);

        // 1c. Domain `[target.'cfg(unix)'.build-dependencies]` cycle -> MUST FAIL!
        let dom_target_build_cycle = format!(
            "{clean_dom_cargo}\n[target.'cfg(unix)'.build-dependencies]\nshared-clock-infrastructure = {{ workspace = true }}\n"
        );
        write_file(&dom_cargo_path, &dom_target_build_cycle);
        let (ok_tbc, vtbc) = run_verify(&consumer);
        assert!(
            !ok_tbc,
            "sdk {mode}: domain [target.'cfg(unix)'.build-dependencies] cycle MUST fail: {vtbc}"
        );

        // 1d. Domain deprecated underscore `[build_dependencies]` cycle -> MUST FAIL!
        let dom_underscore_cycle = format!(
            "{clean_dom_cargo}\n[build_dependencies]\nshared-clock-infrastructure = {{ workspace = true }}\n"
        );
        write_file(&dom_cargo_path, &dom_underscore_cycle);
        let (ok_ubc, vubc) = run_verify(&consumer);
        assert!(
            !ok_ubc,
            "sdk {mode}: domain [build_dependencies] cycle MUST fail: {vubc}"
        );
        write_file(&dom_cargo_path, &clean_dom_cargo);

        // 1e. Owner crate `[build-dependencies]` and `[target.'cfg(unix)'.build-dependencies]` -> MUST FAIL!
        write_file(
            &infra_cargo_path,
            &format!(
                "{clean_infra_cargo}\n[build-dependencies]\nshared-clock-domain = {{ workspace = true }}\n"
            ),
        );
        let (ok_ob, vob) = run_verify(&consumer);
        assert!(
            !ok_ob,
            "sdk {mode}: owner [build-dependencies] MUST fail verify: {vob}"
        );
        write_file(
            &infra_cargo_path,
            &format!(
                "{clean_infra_cargo}\n[target.'cfg(unix)'.build-dependencies]\nshared-clock-domain = {{ workspace = true }}\n"
            ),
        );
        let (ok_otb, votb) = run_verify(&consumer);
        assert!(
            !ok_otb,
            "sdk {mode}: owner [target.'cfg(unix)'.build-dependencies] MUST fail verify: {votb}"
        );
        write_file(&infra_cargo_path, &clean_infra_cargo);

        // 1f. Replacing ONLY domain Cargo.toml `base_sha256` with another valid 64-hex -> MUST FAIL!
        let bogus_dom_lock = replace_locked_file_sha(
            &clean_lock,
            "sdk/crates/shared/clock/domain/Cargo.toml",
            &"f".repeat(64),
        );
        write_file(&lock_path, &bogus_dom_lock);
        let (ok_bdl, vbdl) = run_verify(&consumer);
        assert!(
            !ok_bdl,
            "sdk {mode}: bogus 64-hex base_sha256 for domain Cargo.toml MUST fail: {vbdl}"
        );

        // 1g. Replacing ONLY infra Cargo.toml `base_sha256` with another valid 64-hex -> MUST FAIL!
        let bogus_infra_lock = replace_locked_file_sha(
            &clean_lock,
            "sdk/crates/shared/clock/infrastructure/Cargo.toml",
            &"e".repeat(64),
        );
        write_file(&lock_path, &bogus_infra_lock);
        let (ok_bil, vbil) = run_verify(&consumer);
        assert!(
            !ok_bil,
            "sdk {mode}: bogus 64-hex base_sha256 for infra Cargo.toml MUST fail: {vbil}"
        );

        // 1h. Legitimate local comment edit on Cargo.toml (WITHOUT tampering lock) ->
        //     verify stays ok=true AND reports `locally_modified`!
        write_file(&lock_path, &clean_lock);
        let edited_infra = format!("{clean_infra_cargo}\n# local maintainer note\n");
        write_file(&infra_cargo_path, &edited_infra);
        let (ok_le, vle) = run_verify(&consumer);
        assert!(
            ok_le,
            "sdk {mode}: legitimate comment edit on infra Cargo.toml must remain ok: {vle}"
        );
        assert_eq!(vle["modified_files"], 1, "{vle}");
        assert_eq!(vle["wiring_drift_count"], 0, "{vle}");

        // And forging the lock to disguise that legitimate comment edit as clean -> MUST FAIL!
        let disguised_lock = replace_locked_file_sha(
            &clean_lock,
            "sdk/crates/shared/clock/infrastructure/Cargo.toml",
            &sha256_hex(edited_infra.as_bytes()),
        );
        write_file(&lock_path, &disguised_lock);
        let (ok_dl, vdl) = run_verify(&consumer);
        assert!(
            !ok_dl,
            "sdk {mode}: disguising edited Cargo.toml by forging lock base_sha256 MUST fail: {vdl}"
        );
    }

    // 2. Kernel mode (`rust-backend` reusing `contracts/crates/shared/kernel/domain`) in BOTH
    //    `copy` and `reference` modes: build-dep cycle on kernel domain, owner target build-dep,
    //    forged infra Cargo.toml base_sha256, and preserved local-edit reporting.
    for mode in ["copy", "reference"] {
        let backend = tmp.path().join(format!("backend-kernel-{mode}"));
        init_consumer_repo(&backend, &["_cross_target", "rust-backend"]);
        let kernel_cargo_path = backend.join("contracts/crates/shared/kernel/domain/Cargo.toml");
        let clean_kernel_cargo =
            "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        write_file(&kernel_cargo_path, clean_kernel_cargo);
        write_file(
            &backend.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            "pub mod clock;\npub use clock::{Clock, Timestamp};\n",
        );
        write_file(
            &backend.join("contracts/crates/shared/kernel/domain/src/clock.rs"),
            "#[derive(Clone, Copy, Debug, Eq, PartialEq)]\npub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }\n",
        );
        write_file(
            &backend.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace.dependencies]\nshared-kernel-domain = { path = \"../contracts/crates/shared/kernel/domain\" }\n",
        );

        let mut args = vec![
            "blocks".to_string(),
            "install".to_string(),
            "rust-clock".to_string(),
            "--target".to_string(),
            "rust-backend".to_string(),
            "--mode".to_string(),
            mode.to_string(),
            "--approve".to_string(),
            "--extra-catalog".to_string(),
            ext_cat.display().to_string(),
            "--cache-dir".to_string(),
            dist_repo.display().to_string(),
            "--format".to_string(),
            "json".to_string(),
        ];
        if mode == "reference" {
            args.push("--reference-git-url".to_string());
            args.push(git_url.clone());
        }
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let (ok_bi, out_bi, err_bi) = run_hachi(&backend, &arg_refs);
        assert!(
            ok_bi,
            "backend kernel {mode} install failed:\n{out_bi}\n{err_bi}"
        );

        let (ok0, v0) = run_verify(&backend);
        assert!(ok0, "backend kernel {mode} clean verify must pass: {v0}");
        assert_eq!(v0["blocks"][0]["used_kernel_port"], true);

        let infra_cargo_path = backend.join("backend/crates/shared/time/infrastructure/Cargo.toml");
        let lock_path = backend.join(".hachi/blocks.lock.toml");
        let clean_infra_cargo = fs::read_to_string(&infra_cargo_path).unwrap();
        let clean_lock = fs::read_to_string(&lock_path).unwrap();

        // 2a. Kernel crate `[target.'cfg(unix)'.build-dependencies]` back-edge cycle -> MUST FAIL!
        write_file(
            &kernel_cargo_path,
            &format!(
                "{clean_kernel_cargo}\n[target.'cfg(unix)'.build-dependencies]\nshared-time-infrastructure = {{ path = \"../../../../backend/crates/shared/time/infrastructure\" }}\n"
            ),
        );
        let (ok_kc, vkc) = run_verify(&backend);
        assert!(
            !ok_kc,
            "backend kernel {mode}: kernel target build-dep cycle MUST fail: {vkc}"
        );
        write_file(&kernel_cargo_path, clean_kernel_cargo);

        // 2b. Forged infra Cargo.toml `base_sha256` -> MUST FAIL!
        let bad_k_lock = replace_locked_file_sha(
            &clean_lock,
            "backend/crates/shared/time/infrastructure/Cargo.toml",
            &"d".repeat(64),
        );
        write_file(&lock_path, &bad_k_lock);
        let (ok_kl, vkl) = run_verify(&backend);
        assert!(
            !ok_kl,
            "backend kernel {mode}: forged infra Cargo.toml base_sha256 MUST fail: {vkl}"
        );
        write_file(&lock_path, &clean_lock);

        // 2c. Legitimate comment edit without lock change -> ok=true + modified_files=1!
        write_file(
            &infra_cargo_path,
            &format!("{clean_infra_cargo}\n# kernel infra note\n"),
        );
        let (ok_kle, vkle) = run_verify(&backend);
        assert!(
            ok_kle,
            "backend kernel {mode}: legitimate comment edit must stay ok: {vkle}"
        );
        assert_eq!(vkle["modified_files"], 1, "{vkle}");
    }

    // 3. All unchanged `[workspace.package]` inheritance shapes (full, partial, none) remain
    //    100% green under `blocks verify` AND `cargo metadata --offline --no-deps` in BOTH modes.
    let inheritance_cases = [
        (
            "full",
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n",
        ),
        (
            "partial",
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("none", "[workspace]\nresolver = \"3\"\nmembers = []\n"),
    ];
    for (label, ws_toml) in inheritance_cases {
        for mode in ["copy", "reference"] {
            let repo = tmp.path().join(format!("inherit-{label}-{mode}"));
            init_consumer_repo(&repo, &["_cross_target", "rust-runtime"]);
            write_file(&repo.join("runtime/Cargo.toml"), ws_toml);
            let mut args = vec![
                "blocks".to_string(),
                "install".to_string(),
                "rust-clock".to_string(),
                "--target".to_string(),
                "rust-runtime".to_string(),
                "--mode".to_string(),
                mode.to_string(),
                "--approve".to_string(),
                "--extra-catalog".to_string(),
                ext_cat.display().to_string(),
                "--cache-dir".to_string(),
                dist_repo.display().to_string(),
                "--format".to_string(),
                "json".to_string(),
            ];
            if mode == "reference" {
                args.push("--reference-git-url".to_string());
                args.push(git_url.clone());
            }
            let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let (ok_i, out_i, err_i) = run_hachi(&repo, &arg_refs);
            assert!(
                ok_i,
                "inheritance {label}/{mode} install failed:\n{out_i}\n{err_i}"
            );

            let (ok_v, vv) = run_verify(&repo);
            assert!(ok_v, "inheritance {label}/{mode} verify must pass: {vv}");
            assert_eq!(vv["modified_files"], 0, "{vv}");
            assert_eq!(vv["wiring_drift_count"], 0, "{vv}");

            // Confirm `cargo metadata --no-deps` succeeds on every inheritance variant!
            let meta = Command::new("cargo")
                .args(["metadata", "--format-version", "1", "--no-deps"])
                .current_dir(repo.join("runtime"))
                .output()
                .expect("cargo metadata");
            assert!(
                meta.status.success(),
                "inheritance {label}/{mode} cargo metadata failed:\n{}",
                String::from_utf8_lossy(&meta.stderr)
            );
        }
    }
}

#[test]
fn rust_identity_all_targets_kernel_reuse_and_uuid_owner_conflict() {
    let tmp = TempDir::new("identity-all-targets");
    let dist_repo = tmp.path().join("dist-hachi-identity");
    fs::create_dir_all(&dist_repo).unwrap();
    run_git(&dist_repo, &["init", "-q", "-b", "main"]);
    run_git(&dist_repo, &["config", "user.name", "Rusty"]);
    run_git(
        &dist_repo,
        &[
            "config",
            "user.email",
            "5301274+mikhilraj@users.noreply.github.com",
        ],
    );

    // Self-contained zero-network offline `hachi-identity` fixture matching the real API surface,
    // combined with the REAL bundled `catalog/templates/rust-identity/*` templates!
    let domain_lib = r#"//! Purpose: Exposes the pure domain identity interfaces module with zero external
//! dependencies so domain and application crates mint 128-bit identifiers strictly through
//! abstract IdFactory contracts across backend, SDK, and runtime targets.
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
Module Title: Identity Domain Interfaces Module

Module Description: Declares the domain identity interfaces submodule containing the inward
Hexagonal IdFactory trait implemented by concrete infrastructure UUIDv7, UUIDv4, ULID, and
deterministic sequence factories while keeping business logic uuid-free.

Purpose: Declares the domain identity interfaces submodule containing the inward Hexagonal
IdFactory trait implemented by concrete infrastructure identifier factories and test doubles
while keeping domain and application layers decoupled from external entropy crates across
backend, SDK, and runtime workspaces with zero external dependencies.

Architecture Layer: Domain layer (shared identity capability).

Bounded Context: Shared portable 128-bit identifier minting context.

Domain Responsibility: Defines the abstract inward port boundary through which domain and
application logic mints opaque 128-bit [u8; 16] identifiers without importing uuid.

Business Rules:
- All entity and correlation IDs must be minted through IdFactory rather than direct RNG calls.
- Domain and application crates must never depend directly on uuid or random generator crates.

Cross-Cutting Usage: Consumed by domain factories, application command handlers, and owning
infrastructure adapters implementing IdFactory across workspace crates.

Key Constants: No standalone numeric constants are declared in this module; it exports pure inward domain port traits exclusively.

Usage Guidelines:
- Inject &dyn IdFactory, Arc<dyn IdFactory>, or generic IdFactory bounds into application services.
- Bind UuidIdFactory, UlidIdFactory, or SequenceIdFactory strictly at the composition root.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod interfaces;

pub use interfaces::IdFactory;
"#;

    let domain_interfaces_mod = r#"//! Purpose: Groups inward Hexagonal domain identity port traits inside the interfaces
//! module directory so application and infrastructure crates depend strictly on abstract
//! identifier minting contracts.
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
Module Purpose: Declares and re-exports the id_factory submodule containing Hachi's
canonical inward Hexagonal IdFactory domain trait so backend, SDK, and runtime workspaces
decouple every identifier-minting domain factory and application use case from external
uuid or entropy crates. Live UUIDv7, UUIDv4, ULID, and deterministic sequence adapters
implement this trait strictly inside the owning shared infrastructure crate with zero
third-party dependencies leaking into pure domain crates.

Purpose: Declares the id_factory submodule exporting the inward Hexagonal IdFactory trait
implemented by single-owner infrastructure identifier factories and deterministic test
doubles without coupling callers to uuid or OS random generators across backend, SDK, and
runtime targets.

Contract Philosophy: Cryptographic randomness and wall-clock UUIDv7/ULID generation are
impure infrastructure concerns that break test determinism and violate dependency purity
when invoked inside business logic. Modeling identifier minting strictly as a single
infallible, object-safe inward trait returning [u8; 16] with Send + Sync bounds keeps
domain IDs uuid-free, enables deterministic unit testing via SequenceIdFactory, and
matches shared_kernel_domain::IdFactory byte-for-byte across workspaces.

Design Principles:
- Keep the port minimal with a single fn new_id(&self) -> [u8; 16] contract.
- Enforce Send + Sync so shared identifier factories compose cleanly across async tasks.
- Keep zero external crate dependencies on the trait definition and its return type.

Key Contracts:
- IdFactory: inward Hexagonal trait minting fresh opaque 128-bit [u8; 16] identifiers.

Implementation Location: Implemented strictly inside the owning shared infrastructure id
crate (UuidIdFactory, UuidV4IdFactory, UlidIdFactory, and SequenceIdFactory).

Related Modules:
- Crate root lib.rs: re-exports IdFactory for pure domain and application consumers across backend, SDK, and runtime workspaces.
- Owning infrastructure facade: implements IdFactory using pinned hachi-identity factories without leaking uuid upward.

Usage Patterns:
- Accept &dyn IdFactory, Arc<dyn IdFactory>, or generic IdFactory bounds in domain
  factories and application handlers so production composition roots inject UuidIdFactory
  or UlidIdFactory without modifying domain logic.
- Inject SequenceIdFactory in unit and integration tests to generate reproducible,
  predictable 128-bit entity and correlation identifiers without entropy flakiness.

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
pub mod id_factory;

pub use id_factory::IdFactory;
"#;

    let domain_id_factory = r#"//! Purpose: Declares the inward Hexagonal domain IdFactory trait matching canonical
//! shared_kernel_domain::IdFactory so domain entities and application handlers mint
//! 128-bit identifiers without depending on uuid or OS entropy APIs.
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
Description: IdFactory is the canonical inward Hexagonal domain port trait through which
domain factories, application command handlers, and portable runtime workflows mint fresh
128-bit [u8; 16] identifier payloads without depending on uuid or operating-system entropy
sources. Declaring this port as a Send + Sync object-safe trait inside the zero-dependency
domain crate matches shared_kernel_domain::IdFactory byte-for-byte, keeps every domain
newtype strictly uuid-free, and allows owning infrastructure adapters to supply RFC 9562
UUIDv7, UUIDv4, monotonic ULID, or deterministic atomic test sequences transparently.

Purpose: Inward Hexagonal domain port for minting fresh opaque 128-bit [u8; 16] identifiers
while allowing infrastructure layers to supply cryptographic UUIDv7/UUIDv4/ULID factories
or deterministic test doubles without altering business logic across backend, SDK, and
runtime workspaces.

Contract Guarantees:
- Implementations must be thread-safe (Send + Sync) and return a 16-byte [u8; 16] payload.
- Uniqueness across independent live generator instances is probabilistic (backed by OS CSPRNG entropy).
- Monotonicity, when provided (UUIDv7 or ULID), is local to a single factory instance's synchronization order.
- Because the canonical trait signature returns [u8; 16] directly without Result, OS CSPRNG failure
  in uuid/getrandom or total 128-bit monotonic ULID exhaustion fails closed by panicking rather than
  emitting weak, repeated, or descending identifiers.

Implementation Responsibilities:
- Live adapters must mint globally unique 128-bit payloads (UUIDv7, UUIDv4, or ULID).
- Test doubles must provide reproducible deterministic sequences without external RNG I/O.

Persistence Rules:
IdFactory defines a strictly in-memory transient identifier minting boundary that never
owns database connections, filesystem handles, or durable sequence tables. Implementations
must refrain from writing records, opening storage locks, or mutating persistent files
during ID generation; callers that persist entities tagged with minted identifiers own all
repository transactions and uniqueness constraints across backend, SDK, and runtime layers.

Usage Context: Injected as &dyn IdFactory, Arc<dyn IdFactory>, or generic bounds into
domain entity factories, correlation-ID generators, and application orchestration handlers.

Methods:
- new_id(&self) -> [u8; 16]: mints and returns a fresh 128-bit identifier byte array.

Generics:
None - IdFactory declares no generic type parameters.

Lifetimes:
None - IdFactory introduces no explicit lifetime parameters.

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
pub trait IdFactory: Send + Sync {
    /*
    Description: Mints a fresh 128-bit [u8; 16] identifier payload through this abstract
    Hexagonal domain port so domain entities, correlation envelopes, and idempotency keys
    acquire globally unique or test-deterministic byte identities without coupling business
    logic directly to the uuid crate or operating-system CSPRNG calls.

    Purpose: Mints a fresh 128-bit [u8; 16] identifier payload through this Hexagonal domain
    port so callers construct strongly typed domain IDs consistently across backend, SDK,
    and runtime targets without depending on external identifier libraries.

    Algorithm:
    Concrete infrastructure adapters either generate a time-ordered RFC 9562 UUIDv7, random
    UUIDv4, or monotonic ULID using OS CSPRNG entropy, or increment a lock-free atomic
    sequence counter for deterministic test doubles, returning raw big-endian [u8; 16] bytes.

    Parameters:
    None - this method takes only the shared receiver reference (&self) with no arguments.

    Returns:
    [u8; 16] array containing the freshly minted 128-bit identifier payload in canonical
    big-endian byte order, ready to be wrapped into RawId or any domain-specific entity
    identifier newtype via from_bytes without heap allocation or third-party uuid types.

    Errors:
    None - the trait signature returns [u8; 16] directly without Result; live OS-entropy adapters may panic if host CSPRNG fails or if a monotonic ULID instance exhausts 128-bit space.

    Persistence Errors:
    No storage or database persistence errors can occur during IdFactory::new_id because
    identifier minting operates strictly in memory using host entropy or an atomic counter
    without opening files, sockets, or database transactions.

    Persistence Impact:
    Zero persistent storage impact occurs when invoking IdFactory::new_id; minting a 128-bit
    byte array writes no database rows, appends no WAL frames, touches no local filesystem
    paths, and creates no transactional or schema side effects across any workspace layer.

    Persistence Rules:
    This port enforces a strictly transient identifier-generation contract across backend,
    SDK, and runtime workspaces: implementations must never persist counters to disk, mutate
    database sequences, acquire storage locks, or couple ID minting to repository writes.

    Persistence Standards:
    Pure in-memory identifier minting boundary with no schema, migration, or storage format requirements.

    Validation Steps:
    1. Mint 16 bytes according to the concrete adapter's RFC 9562, ULID, or sequence invariant.
    2. Return the raw [u8; 16] array directly for domain newtype wrapping via from_bytes.

    Pre-conditions:
    - The concrete identifier factory has been initialized cleanly by the composition root or
      deterministic test harness and remains valid for concurrent shared reads through &self.

    Post-conditions:
    - Returns a freshly generated 16-byte identifier payload honoring the concrete factory's
      probabilistic uniqueness, RFC 9562, per-instance monotonic ULID, or deterministic test
      sequence guarantees without mutating domain state or performing persistent storage writes.

    Side Effects:
    Draws host CSPRNG entropy and/or current wall time in live adapters, or advances an
    in-memory atomic counter in deterministic test doubles, with zero persistent storage I/O.

    Performance:
    O(1) time and zero heap allocations; typical latency is sub-microsecond in memory.

    Thread Safety:
    Safe for concurrent calls from multiple threads via the trait's Send + Sync supertraits.

    Generics:
    None - new_id declares no generic type parameters.

    Lifetimes:
    None - uses only the implicit lifetime of the shared &self receiver reference.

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
    fn new_id(&self) -> [u8; 16];
}
"#;

    let dist_files: Vec<(&str, &str)> = vec![
        ("NOTICE", "hachi-identity\nCopyright 2026 Rusty\n"),
        (
            "runtime/Cargo.toml",
            "[package]\nname = \"hachi-identity\"\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n\n[features]\ndefault = []\n\n[dependencies]\n",
        ),
        (
            "runtime/src/lib.rs",
            "use std::sync::atomic::{AtomicU64, Ordering};\n#[derive(Debug, Default)] pub struct UuidIdFactory;\nimpl UuidIdFactory { pub const fn new() -> Self { Self } pub fn mint_v7(&self) -> [u8; 16] { [0,0,0,0,0,0,0x70,0,0x80,0,0,0,0,0,0,1] } }\n#[derive(Clone, Copy, Debug, Default)] pub struct UuidV4IdFactory;\nimpl UuidV4IdFactory { pub const fn new() -> Self { Self } pub fn mint_v4(&self) -> [u8; 16] { [0,0,0,0,0,0,0x40,0,0x80,0,0,0,0,0,0,2] } }\n#[derive(Debug, Default)] pub struct UlidIdFactory(AtomicU64);\nimpl UlidIdFactory { pub const fn new() -> Self { Self(AtomicU64::new(1)) } pub fn mint_ulid(&self) -> [u8; 16] { let n = self.0.fetch_add(1, Ordering::SeqCst); let mut b = [0u8; 16]; b[8..].copy_from_slice(&n.to_be_bytes()); b } }\n#[derive(Debug)] pub struct SequenceIdFactory { prefix: u64, next: AtomicU64 }\nimpl Default for SequenceIdFactory { fn default() -> Self { Self::new(0, 1) } }\nimpl SequenceIdFactory { pub const fn new(prefix: u64, start: u64) -> Self { Self { prefix, next: AtomicU64::new(start) } } pub fn next_bytes(&self) -> [u8; 16] { let n = self.next.fetch_add(1, Ordering::SeqCst); let mut b = [0u8; 16]; b[..8].copy_from_slice(&self.prefix.to_be_bytes()); b[8..].copy_from_slice(&n.to_be_bytes()); b } }\n",
        ),
        ("runtime/crates/identity/domain/src/lib.rs", domain_lib),
        (
            "runtime/crates/identity/domain/src/interfaces/mod.rs",
            domain_interfaces_mod,
        ),
        (
            "runtime/crates/identity/domain/src/interfaces/id_factory.rs",
            domain_id_factory,
        ),
    ];

    let mut dist_digests = Vec::new();
    for (rel, content) in &dist_files {
        write_file(&dist_repo.join(rel), content);
        dist_digests.push(((*rel).to_string(), sha256_hex(content.as_bytes())));
    }
    dist_digests.sort_by(|a, b| a.0.cmp(&b.0));
    let dist_tree = canonical_manifest_sha(&dist_digests);
    run_git(&dist_repo, &["add", "."]);
    run_git(&dist_repo, &["commit", "-q", "-m", "feat: clean export"]);
    let rev = run_git(&dist_repo, &["rev-parse", "HEAD"]);

    let ext_cat = tmp.path().join("ext-cat-identity");
    let tpl_src = stack_root().join("catalog/templates/rust-identity");
    let tpl_dest = ext_cat.join("templates/rust-identity");
    fs::create_dir_all(&tpl_dest).unwrap();
    let mut tpl_digests = Vec::new();
    let mut tpl_names: Vec<String> = fs::read_dir(&tpl_src)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    tpl_names.sort();
    for name in tpl_names {
        let bytes = fs::read(tpl_src.join(&name)).unwrap();
        fs::write(tpl_dest.join(&name), &bytes).unwrap();
        tpl_digests.push((name, sha256_hex(&bytes)));
    }
    let tpl_tree = canonical_manifest_sha(&tpl_digests);

    let mut manifest = format!(
        r#"schema_version = 1
id = "rust-identity"
version = "0.1.0"
title = "Hexagonal Identifier Factory (UUIDv7, UUIDv4, ULID)"
summary = "Pure zero-dep IdFactory port and single-owner UUIDv7/UUIDv4/ULID/sequence facade."
category = "identity"
capability = "id"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "uuid"
targets = ["rust-backend", "rust-sdk", "rust-runtime"]
msrv = "1.89"
license = "Apache-2.0"
availability = "installable"
features = ["uuid-v7", "uuid-v4", "ulid", "deterministic-sequence", "kernel-reuse"]
tags = ["id", "identity", "uuid", "ulid"]
requires_blocks = []
wraps_external = ["uuid"]
incompatible_external_owners = ["uuid"]
supported_modes = ["reference"]
default_mode = "reference"
reuse_kernel_port = true

[target_slots]
rust-backend = "id"
rust-runtime = "id"
rust-sdk = "id"

[provenance]
repo = "file://{repo}"
subdir = "."
tag = "v0.1.0"
rev = "{rev}"
distribution_tree_sha256 = "{dist_tree}"
templates_dir = "templates/rust-identity"
templates_tree_sha256 = "{tpl_tree}"
notice_path = "NOTICE"
update_policy = "pinned"

[reference]
package_name = "hachi-identity"
package_version = "0.1.0"
default_features = false
optional_features = []

[reference.target_gated_features]

[[reference.facade_files]]
source = "ref_lib.rs"
dest = "src/lib.rs"

[[reference.facade_files]]
source = "ref_adapters_mod.rs"
dest = "src/adapters/mod.rs"

[[reference.facade_files]]
source = "ref_facade.rs"
dest = "src/adapters/facade.rs"

[[reference.kernel_facade_files]]
source = "ref_lib.rs"
dest = "src/lib.rs"

[[reference.kernel_facade_files]]
source = "ref_adapters_mod.rs"
dest = "src/adapters/mod.rs"

[[reference.kernel_facade_files]]
source = "ref_facade.rs"
dest = "src/adapters/facade.rs"

[[port_copy_files]]
source = "runtime/crates/identity/domain/src/lib.rs"
dest = "src/lib.rs"

[[port_copy_files]]
source = "runtime/crates/identity/domain/src/interfaces/mod.rs"
dest = "src/interfaces/mod.rs"

[[port_copy_files]]
source = "runtime/crates/identity/domain/src/interfaces/id_factory.rs"
dest = "src/interfaces/id_factory.rs"
"#,
        repo = dist_repo.display()
    );
    for (p, h) in &tpl_digests {
        manifest.push_str(&format!(
            "\n[[template_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
        ));
    }
    for (p, h) in &dist_digests {
        manifest.push_str(&format!(
            "\n[[distribution_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
        ));
    }
    write_file(&ext_cat.join("blocks/rust-identity.toml"), &manifest);

    // 1. Verify ALL 4 advertised target + kernel shapes pass strict audit=0, boundaries,
    //    module-files, blocks verify, and offline cargo test!
    let matrix = [
        ("rust-runtime", "runtime", false),
        ("rust-sdk", "sdk", false),
        ("rust-backend", "backend", false),
        ("rust-backend", "backend", true),
    ];
    for (target, ws, with_kernel) in matrix {
        let consumer = tmp.path().join(format!(
            "id-{target}-{}",
            if with_kernel { "kernel" } else { "standalone" }
        ));
        init_consumer_repo(&consumer, &["_cross_target", target]);
        let mut ws_toml = "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n".to_string();
        if with_kernel {
            write_file(
                &consumer.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
                "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            );
            write_file(
                &consumer.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
                "pub mod id_factory;\npub use id_factory::IdFactory;\n",
            );
            write_file(
                &consumer.join("contracts/crates/shared/kernel/domain/src/id_factory.rs"),
                "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }\n",
            );
            ws_toml.push_str("\n[workspace.dependencies]\nshared-kernel-domain = { path = \"../contracts/crates/shared/kernel/domain\" }\n");
        }
        write_file(&consumer.join(format!("{ws}/Cargo.toml")), &ws_toml);

        // Unsupported `--mode copy` MUST fail cleanly!
        if target == "rust-runtime" {
            let (ok_c, _, err_c) = run_hachi(
                &consumer,
                &[
                    "blocks",
                    "install",
                    "rust-identity",
                    "--target",
                    target,
                    "--mode",
                    "copy",
                    "--extra-catalog",
                    &ext_cat.display().to_string(),
                    "--cache-dir",
                    &dist_repo.display().to_string(),
                ],
            );
            assert!(!ok_c, "rust-identity copy mode must be rejected");
            assert!(err_c.contains("does not support mode"), "{err_c}");
        }

        let (ok, out, err) = run_hachi(
            &consumer,
            &[
                "blocks",
                "install",
                "rust-identity",
                "--target",
                target,
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            ok,
            "{target}/kernel={with_kernel} install failed:\n{out}\n{err}"
        );

        if with_kernel {
            assert!(
                !consumer.join("backend/crates/shared/id/domain").exists(),
                "kernel mode must NOT duplicate shared-id-domain"
            );
        }

        let cargo_out = Command::new("cargo")
            .current_dir(consumer.join(ws))
            .args(["test", "--workspace"])
            .output()
            .expect("cargo test identity matrix");
        assert!(
            cargo_out.status.success(),
            "{target}/kernel={with_kernel} cargo test failed:\n{}\n{}",
            String::from_utf8_lossy(&cargo_out.stdout),
            String::from_utf8_lossy(&cargo_out.stderr)
        );

        git_track_all(&consumer);
        let (ok_b, out_b, err_b) = run_hachi(&consumer, &["boundaries"]);
        assert!(
            ok_b,
            "{target}/kernel={with_kernel} boundaries failed:\n{out_b}\n{err_b}"
        );
        let (ok_m, out_m, err_m) = run_hachi(&consumer, &["module-files"]);
        assert!(
            ok_m,
            "{target}/kernel={with_kernel} module-files failed:\n{out_m}\n{err_m}"
        );

        let (ok_v, out_v, err_v) = run_hachi(
            &consumer,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            ok_v,
            "{target}/kernel={with_kernel} verify failed:\n{out_v}\n{err_v}"
        );
        let vv: Value = serde_json::from_str(&out_v).unwrap();
        assert_eq!(vv["ok"], true, "{vv}");
        assert_eq!(vv["wiring_drift_count"], 0, "{vv}");
        assert_eq!(vv["blocks"][0]["used_kernel_port"], with_kernel, "{vv}");

        let (ok_a, out_a, err_a) = run_hachi(
            &consumer,
            &[
                "audit",
                "--scope",
                "target",
                "--target",
                target,
                "--format",
                "json",
                "--fail-on",
                "warning",
            ],
        );
        assert!(
            ok_a,
            "{target}/kernel={with_kernel} audit failed:\n{out_a}\n{err_a}"
        );
        let audit: Value = serde_json::from_str(&out_a).unwrap();
        assert_eq!(
            audit["summary"]["total"], 0,
            "{target}/kernel={with_kernel} audit had findings: {audit}"
        );
    }

    // 2. Incompatible existing `uuid` owner in another shared slot MUST be refused!
    let conflict_repo = tmp.path().join("id-uuid-conflict");
    init_consumer_repo(&conflict_repo, &["rust-runtime"]);
    write_file(
        &conflict_repo.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/shared/identifiers/infrastructure\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &conflict_repo.join("runtime/crates/shared/identifiers/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-identifiers-infrastructure\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nuuid = \"1\"\n",
    );
    write_file(
        &conflict_repo.join("runtime/crates/shared/identifiers/infrastructure/src/lib.rs"),
        "",
    );
    let (ok_cf_prev, out_cf_prev, err_cf_prev) = run_hachi(
        &conflict_repo,
        &[
            "blocks",
            "install",
            "rust-identity",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_cf_prev,
        "preview install with conflict must exit non-zero while rendering conflict JSON:\n{out_cf_prev}\n{err_cf_prev}"
    );
    let cf: Value = serde_json::from_str(&out_cf_prev).unwrap();
    assert_eq!(cf["conflicts"][0]["code"], "incompatible_owner", "{cf}");

    let (ok_cf_apply, _, err_cf_apply) = run_hachi(
        &conflict_repo,
        &[
            "blocks",
            "install",
            "rust-identity",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_cf_apply,
        "approve install with existing uuid owner MUST fail closed"
    );
    assert!(
        err_cf_apply.contains("incompatible_owner") || err_cf_apply.contains("already owned"),
        "{err_cf_apply}"
    );
    assert!(!conflict_repo.join("runtime/crates/shared/id").exists());
}

fn snapshot_tree_digests(root: &Path) -> BTreeMap<String, String> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
        paths.sort();
        for p in paths {
            let name = p.file_name().and_then(|s| s.to_str()).unwrap_or_default();
            if name == ".git" || name == "target" {
                continue;
            }
            if p.is_dir() {
                walk(base, &p, out);
            } else if p.is_file() {
                let rel = p
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                let bytes = fs::read(&p).unwrap();
                out.insert(rel, sha256_hex(&bytes));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn setup_identity_fixture_catalog(root: &Path) -> (PathBuf, PathBuf) {
    let dist_repo = root.join("hachi-identity-dist");
    fs::create_dir_all(&dist_repo).unwrap();
    run_git(&dist_repo, &["init", "-q"]);
    run_git(&dist_repo, &["config", "user.name", "Rusty"]);
    run_git(
        &dist_repo,
        &["config", "user.email", "rusty@example.invalid"],
    );

    let domain_lib = "pub mod interfaces;\npub use interfaces::IdFactory;\n";
    let domain_interfaces_mod = "pub mod id_factory;\npub use id_factory::IdFactory;\n";
    let domain_id_factory = "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }\n";

    let dist_files: Vec<(&str, &str)> = vec![
        ("NOTICE", "hachi-identity\nCopyright 2026 Rusty\n"),
        (
            "runtime/Cargo.toml",
            "[package]\nname = \"hachi-identity\"\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n\n[features]\ndefault = []\n\n[dependencies]\n",
        ),
        (
            "runtime/src/lib.rs",
            "use std::sync::atomic::{AtomicU64, Ordering};\n#[derive(Debug, Default)] pub struct UuidIdFactory;\nimpl UuidIdFactory { pub const fn new() -> Self { Self } pub fn mint_v7(&self) -> [u8; 16] { [0,0,0,0,0,0,0x70,0,0x80,0,0,0,0,0,0,1] } }\n#[derive(Clone, Copy, Debug, Default)] pub struct UuidV4IdFactory;\nimpl UuidV4IdFactory { pub const fn new() -> Self { Self } pub fn mint_v4(&self) -> [u8; 16] { [0,0,0,0,0,0,0x40,0,0x80,0,0,0,0,0,0,2] } }\n#[derive(Debug, Default)] pub struct UlidIdFactory(AtomicU64);\nimpl UlidIdFactory { pub const fn new() -> Self { Self(AtomicU64::new(1)) } pub fn mint_ulid(&self) -> [u8; 16] { let n = self.0.fetch_add(1, Ordering::SeqCst); let mut b = [0u8; 16]; b[8..].copy_from_slice(&n.to_be_bytes()); b } }\n#[derive(Debug)] pub struct SequenceIdFactory { prefix: u64, next: AtomicU64 }\nimpl Default for SequenceIdFactory { fn default() -> Self { Self::new(0, 1) } }\nimpl SequenceIdFactory { pub const fn new(prefix: u64, start: u64) -> Self { Self { prefix, next: AtomicU64::new(start) } } pub fn next_bytes(&self) -> [u8; 16] { let n = self.next.fetch_add(1, Ordering::SeqCst); let mut b = [0u8; 16]; b[..8].copy_from_slice(&self.prefix.to_be_bytes()); b[8..].copy_from_slice(&n.to_be_bytes()); b } }\n",
        ),
        ("runtime/crates/identity/domain/src/lib.rs", domain_lib),
        (
            "runtime/crates/identity/domain/src/interfaces/mod.rs",
            domain_interfaces_mod,
        ),
        (
            "runtime/crates/identity/domain/src/interfaces/id_factory.rs",
            domain_id_factory,
        ),
    ];

    let mut dist_digests = Vec::new();
    for (rel, content) in &dist_files {
        write_file(&dist_repo.join(rel), content);
        dist_digests.push(((*rel).to_string(), sha256_hex(content.as_bytes())));
    }
    dist_digests.sort_by(|a, b| a.0.cmp(&b.0));
    let dist_tree = canonical_manifest_sha(&dist_digests);
    run_git(&dist_repo, &["add", "."]);
    run_git(&dist_repo, &["commit", "-q", "-m", "feat: clean export"]);
    let rev = run_git(&dist_repo, &["rev-parse", "HEAD"]);

    let ext_cat = root.join("ext-cat-identity");
    let tpl_src = stack_root().join("catalog/templates/rust-identity");
    let tpl_dest = ext_cat.join("templates/rust-identity");
    fs::create_dir_all(&tpl_dest).unwrap();
    let mut tpl_digests = Vec::new();
    let mut tpl_names: Vec<String> = fs::read_dir(&tpl_src)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    tpl_names.sort();
    for name in tpl_names {
        let bytes = fs::read(tpl_src.join(&name)).unwrap();
        fs::write(tpl_dest.join(&name), &bytes).unwrap();
        tpl_digests.push((name, sha256_hex(&bytes)));
    }
    let tpl_tree = canonical_manifest_sha(&tpl_digests);

    let mut manifest = format!(
        r#"schema_version = 1
id = "rust-identity"
version = "0.1.0"
title = "Hexagonal Identifier Factory (UUIDv7, UUIDv4, ULID)"
summary = "Pure zero-dep IdFactory port and single-owner UUIDv7/UUIDv4/ULID/sequence facade."
category = "identity"
capability = "id"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "uuid"
targets = ["rust-backend", "rust-sdk", "rust-runtime"]
msrv = "1.89"
license = "Apache-2.0"
availability = "installable"
features = ["uuid-v7", "uuid-v4", "ulid", "deterministic-sequence", "kernel-reuse"]
tags = ["id", "identity", "uuid", "ulid"]
requires_blocks = []
wraps_external = ["uuid"]
incompatible_external_owners = ["uuid"]
supported_modes = ["reference"]
default_mode = "reference"
reuse_kernel_port = true

[target_slots]
rust-backend = "id"
rust-runtime = "id"
rust-sdk = "id"

[provenance]
repo = "file://{repo}"
subdir = "."
tag = "v0.1.0"
rev = "{rev}"
distribution_tree_sha256 = "{dist_tree}"
templates_dir = "templates/rust-identity"
templates_tree_sha256 = "{tpl_tree}"
notice_path = "NOTICE"
update_policy = "pinned"

[reference]
package_name = "hachi-identity"
package_version = "0.1.0"
default_features = false
optional_features = []

[reference.target_gated_features]

[[reference.facade_files]]
source = "ref_lib.rs"
dest = "src/lib.rs"

[[reference.facade_files]]
source = "ref_adapters_mod.rs"
dest = "src/adapters/mod.rs"

[[reference.facade_files]]
source = "ref_facade.rs"
dest = "src/adapters/facade.rs"

[[reference.kernel_facade_files]]
source = "ref_lib.rs"
dest = "src/lib.rs"

[[reference.kernel_facade_files]]
source = "ref_adapters_mod.rs"
dest = "src/adapters/mod.rs"

[[reference.kernel_facade_files]]
source = "ref_facade.rs"
dest = "src/adapters/facade.rs"

[[port_copy_files]]
source = "runtime/crates/identity/domain/src/lib.rs"
dest = "src/lib.rs"

[[port_copy_files]]
source = "runtime/crates/identity/domain/src/interfaces/mod.rs"
dest = "src/interfaces/mod.rs"

[[port_copy_files]]
source = "runtime/crates/identity/domain/src/interfaces/id_factory.rs"
dest = "src/interfaces/id_factory.rs"
"#,
        repo = dist_repo.display()
    );
    for (p, h) in &tpl_digests {
        manifest.push_str(&format!(
            "\n[[template_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
        ));
    }
    for (p, h) in &dist_digests {
        manifest.push_str(&format!(
            "\n[[distribution_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
        ));
    }
    write_file(&ext_cat.join("blocks/rust-identity.toml"), &manifest);
    (dist_repo, ext_cat)
}

#[test]
fn installer_refuses_kernel_port_drift_in_both_directions_for_clock_and_identity() {
    let tmp = TempDir::new("kernel-port-drift-guard");
    let (clock_dist, clock_rev, clock_digests, clock_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist,
        &clock_rev,
        &clock_digests,
        &clock_tree,
    );
    let (id_dist, id_cat) = setup_identity_fixture_catalog(tmp.path());

    let canonical_kernel_cargo =
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    let canonical_kernel_lib = r#"
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timestamp(i64);
impl Timestamp {
    pub const fn from_unix_millis(millis: i64) -> Self { Self(millis) }
    pub const fn as_unix_millis(&self) -> i64 { self.0 }
}
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}
pub trait IdFactory: Send + Sync {
    fn new_id(&self) -> [u8; 16];
}
"#;

    let cases: [(&str, &Path, &Path); 2] = [
        ("rust-clock", &clock_cat, &clock_dist),
        ("rust-identity", &id_cat, &id_dist),
    ];

    for (block_id, cat_dir, dist_dir) in cases {
        // Direction 1: Standalone (`used_kernel_port = false`) -> canonical kernel appears later.
        let dir1 = tmp.path().join(format!("{block_id}-standalone-to-kernel"));
        init_consumer_repo(&dir1, &["rust-backend"]);
        write_file(
            &dir1.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );

        let (ok_in, out_in, err_in) = run_hachi(
            &dir1,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            ok_in,
            "{block_id} standalone install failed:\n{out_in}\n{err_in}"
        );

        // Now add a valid canonical shared-kernel-domain after standalone install.
        write_file(
            &dir1.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            canonical_kernel_cargo,
        );
        write_file(
            &dir1.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            canonical_kernel_lib,
        );
        let before = snapshot_tree_digests(&dir1);

        let (ok_prev, out_prev, _) = run_hachi(
            &dir1,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_prev,
            "{block_id} preview standalone->kernel MUST fail closed:\n{out_prev}"
        );
        let prev_json: Value = serde_json::from_str(&out_prev).unwrap();
        assert_eq!(
            prev_json["conflicts"][0]["code"], "kernel_port_mismatch",
            "{prev_json}"
        );
        assert_eq!(prev_json["summary"]["create"], 0, "{prev_json}");
        assert_eq!(prev_json["summary"]["update"], 0, "{prev_json}");

        let (ok_app, _, err_app) = run_hachi(
            &dir1,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_app,
            "{block_id} approve standalone->kernel MUST refuse writes"
        );
        assert!(
            err_app.contains("used_kernel_port=false") || err_app.contains("kernel_port_mismatch"),
            "{err_app}"
        );
        assert_eq!(
            snapshot_tree_digests(&dir1),
            before,
            "{block_id} standalone->kernel refusal MUST leave every file byte-for-byte unchanged"
        );

        // Direction 2: Kernel reuse (`used_kernel_port = true`) -> kernel disappears later.
        let dir2 = tmp.path().join(format!("{block_id}-kernel-to-absent"));
        init_consumer_repo(&dir2, &["rust-backend"]);
        write_file(
            &dir2.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            canonical_kernel_cargo,
        );
        write_file(
            &dir2.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            canonical_kernel_lib,
        );
        write_file(
            &dir2.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace.dependencies]\nshared-kernel-domain = { path = \"../contracts/crates/shared/kernel/domain\" }\n",
        );

        let (ok_k, out_k, err_k) = run_hachi(
            &dir2,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok_k, "{block_id} kernel install failed:\n{out_k}\n{err_k}");

        // Remove the canonical kernel crate and its workspace dependency entry.
        fs::remove_dir_all(dir2.join("contracts")).unwrap();
        let ws_toml = fs::read_to_string(dir2.join("backend/Cargo.toml")).unwrap();
        let stripped: String = ws_toml
            .lines()
            .filter(|l| !l.contains("shared-kernel-domain"))
            .map(|l| format!("{l}\n"))
            .collect();
        write_file(&dir2.join("backend/Cargo.toml"), &stripped);
        let before2 = snapshot_tree_digests(&dir2);

        let (ok_prev2, out_prev2, _) = run_hachi(
            &dir2,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_prev2,
            "{block_id} preview kernel->absent MUST fail closed:\n{out_prev2}"
        );
        let prev2_json: Value = serde_json::from_str(&out_prev2).unwrap();
        assert_eq!(
            prev2_json["conflicts"][0]["code"], "kernel_port_mismatch",
            "{prev2_json}"
        );
        assert_eq!(prev2_json["summary"]["create"], 0, "{prev2_json}");
        assert_eq!(prev2_json["summary"]["update"], 0, "{prev2_json}");

        let (ok_app2, _, err_app2) = run_hachi(
            &dir2,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_app2,
            "{block_id} approve kernel->absent MUST refuse writes"
        );
        assert!(
            err_app2.contains("used_kernel_port=true") || err_app2.contains("kernel_port_mismatch"),
            "{err_app2}"
        );
        assert_eq!(
            snapshot_tree_digests(&dir2),
            before2,
            "{block_id} kernel->absent refusal MUST leave every file byte-for-byte unchanged"
        );
    }
}

#[test]
fn kernel_port_contract_verification_rejects_missing_incompatible_wrong_path_and_accepts_reexports()
{
    let tmp = TempDir::new("kernel-port-contract-checks");
    let (clock_dist, clock_rev, clock_digests, clock_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist,
        &clock_rev,
        &clock_digests,
        &clock_tree,
    );
    let (id_dist, id_cat) = setup_identity_fixture_catalog(tmp.path());

    // 1. Clock-only canonical kernel MUST reject `rust-identity` before writes!
    let clock_only = tmp.path().join("clock-only-kernel");
    init_consumer_repo(&clock_only, &["rust-backend"]);
    write_file(
        &clock_only.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &clock_only.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }\n",
    );
    write_file(
        &clock_only.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace.dependencies]\nshared-kernel-domain = { path = \"../contracts/crates/shared/kernel/domain\" }\n",
    );
    let before_co = snapshot_tree_digests(&clock_only);
    let (ok_co, out_co, _) = run_hachi(
        &clock_only,
        &[
            "blocks",
            "install",
            "rust-identity",
            "--target",
            "rust-backend",
            "--extra-catalog",
            &id_cat.display().to_string(),
            "--cache-dir",
            &id_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_co,
        "Clock-only kernel must reject rust-identity:\n{out_co}"
    );
    let co_json: Value = serde_json::from_str(&out_co).unwrap();
    assert_eq!(
        co_json["conflicts"][0]["code"], "incompatible_kernel_port",
        "{co_json}"
    );
    assert!(
        co_json["conflicts"][0]["message"]
            .as_str()
            .unwrap()
            .contains("IdFactory"),
        "{co_json}"
    );
    let (ok_co_app, _, _) = run_hachi(
        &clock_only,
        &[
            "blocks",
            "install",
            "rust-identity",
            "--target",
            "rust-backend",
            "--approve",
            "--extra-catalog",
            &id_cat.display().to_string(),
            "--cache-dir",
            &id_dist.display().to_string(),
        ],
    );
    assert!(!ok_co_app, "Clock-only kernel must block --approve writes");
    assert_eq!(snapshot_tree_digests(&clock_only), before_co);

    // 2. IdFactory-only kernel MUST reject `rust-clock` before writes!
    let id_only = tmp.path().join("id-only-kernel");
    init_consumer_repo(&id_only, &["rust-backend"]);
    write_file(
        &id_only.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &id_only.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }\n",
    );
    write_file(
        &id_only.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let before_io = snapshot_tree_digests(&id_only);
    let (ok_io, out_io, _) = run_hachi(
        &id_only,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--extra-catalog",
            &clock_cat.display().to_string(),
            "--cache-dir",
            &clock_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_io,
        "IdFactory-only kernel must reject rust-clock:\n{out_io}"
    );
    let io_json: Value = serde_json::from_str(&out_io).unwrap();
    assert_eq!(
        io_json["conflicts"][0]["code"], "incompatible_kernel_port",
        "{io_json}"
    );
    assert_eq!(snapshot_tree_digests(&id_only), before_io);

    // 3. Incompatible signatures (wrong return type, extra required method, unsigned Timestamp,
    //    private/pub(crate) trait) MUST all fail helpfully before writes!
    let bad_sigs = [
        (
            "rust-identity",
            &id_cat,
            &id_dist,
            "pub trait IdFactory: Send + Sync { fn new_id(&self) -> String; }",
        ),
        (
            "rust-identity",
            &id_cat,
            &id_dist,
            "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; fn extra(&self); }",
        ),
        (
            "rust-identity",
            &id_cat,
            &id_dist,
            "pub(crate) trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }",
        ),
        (
            "rust-clock",
            &clock_cat,
            &clock_dist,
            "pub struct Timestamp(u64);\nimpl Timestamp { pub fn from_unix_millis(m: u64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> u64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }",
        ),
        (
            "rust-clock",
            &clock_cat,
            &clock_dist,
            "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> Result<Timestamp, ()>; }",
        ),
    ];
    for (idx, (block_id, cat_dir, dist_dir, lib_src)) in bad_sigs.iter().enumerate() {
        let dir = tmp.path().join(format!("bad-sig-{idx}"));
        init_consumer_repo(&dir, &["rust-backend"]);
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            lib_src,
        );
        write_file(
            &dir.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let before = snapshot_tree_digests(&dir);
        let (ok, out, _) = run_hachi(
            &dir,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(!ok, "bad signature #{idx} must fail before writes:\n{out}");
        let j: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(j["conflicts"][0]["code"], "incompatible_kernel_port", "{j}");
        assert_eq!(snapshot_tree_digests(&dir), before);
    }

    // 4. Wrong kernel path in `[workspace.dependencies]` AND wrong `[package].name` MUST fail
    //    helpfully BEFORE writes (never installing then failing verify)!
    let wrong_path = tmp.path().join("wrong-kernel-path");
    init_consumer_repo(&wrong_path, &["rust-backend"]);
    write_file(
        &wrong_path.join("alt-kernel/Cargo.toml"),
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &wrong_path.join("alt-kernel/src/lib.rs"),
        "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }\n",
    );
    write_file(
        &wrong_path.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace.dependencies]\nshared-kernel-domain = { path = \"../alt-kernel\" }\n",
    );
    let before_wp = snapshot_tree_digests(&wrong_path);
    let (ok_wp, out_wp, _) = run_hachi(
        &wrong_path,
        &[
            "blocks",
            "install",
            "rust-identity",
            "--target",
            "rust-backend",
            "--extra-catalog",
            &id_cat.display().to_string(),
            "--cache-dir",
            &id_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_wp,
        "wrong kernel path must fail before writes:\n{out_wp}"
    );
    let wp_json: Value = serde_json::from_str(&out_wp).unwrap();
    assert_eq!(
        wp_json["conflicts"][0]["code"], "invalid_kernel_domain",
        "{wp_json}"
    );
    assert_eq!(snapshot_tree_digests(&wrong_path), before_wp);

    let wrong_pkg = tmp.path().join("wrong-kernel-pkg");
    init_consumer_repo(&wrong_pkg, &["rust-backend"]);
    write_file(
        &wrong_pkg.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        "[package]\nname = \"spoofed-kernel\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &wrong_pkg.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }\n",
    );
    write_file(
        &wrong_pkg.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let before_pkg = snapshot_tree_digests(&wrong_pkg);
    let (ok_pkg, out_pkg, _) = run_hachi(
        &wrong_pkg,
        &[
            "blocks",
            "install",
            "rust-identity",
            "--target",
            "rust-backend",
            "--extra-catalog",
            &id_cat.display().to_string(),
            "--cache-dir",
            &id_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_pkg,
        "wrong kernel package name must fail before writes:\n{out_pkg}"
    );
    let pkg_json: Value = serde_json::from_str(&out_pkg).unwrap();
    assert_eq!(
        pkg_json["conflicts"][0]["code"], "invalid_kernel_domain",
        "{pkg_json}"
    );
    assert_eq!(snapshot_tree_digests(&wrong_pkg), before_pkg);

    // 5. Canonical reuse with nested `mod` + `pub use` + alias + glob re-exports AND a real
    //    consumer crate compiling & exercising BOTH `&dyn Clock` and `&dyn IdFactory`, plus
    //    verifying post-install port removal is caught immediately by `blocks verify`!
    let reexport_ws = tmp.path().join("canonical-reexport-consumer");
    init_consumer_repo(&reexport_ws, &["rust-backend"]);
    write_file(
        &reexport_ws.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &reexport_ws.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        "mod internal_time;\nmod ports;\npub use crate::internal_time::{Clock, UtcMillis as Timestamp};\npub use self::ports::IdFactory;\n",
    );
    write_file(
        &reexport_ws.join("contracts/crates/shared/kernel/domain/src/internal_time.rs"),
        "#[derive(Clone, Copy, Debug, Eq, PartialEq)]\npub struct UtcMillis(i64);\nimpl UtcMillis {\n    pub const fn from_unix_millis(millis: i64) -> Self { Self(millis) }\n    pub const fn as_unix_millis(&self) -> i64 { self.0 }\n}\npub trait Clock: Send + Sync {\n    fn now(&self) -> UtcMillis;\n}\n",
    );
    write_file(
        &reexport_ws.join("contracts/crates/shared/kernel/domain/src/ports/mod.rs"),
        "mod identity;\npub use identity::*;\n",
    );
    write_file(
        &reexport_ws.join("contracts/crates/shared/kernel/domain/src/ports/identity.rs"),
        "pub trait IdFactory: Send + Sync {\n    fn new_id(&self) -> [u8; 16];\n}\n",
    );
    write_file(
        &reexport_ws.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app_smoke\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &reexport_ws.join("backend/crates/app_smoke/Cargo.toml"),
        "[package]\nname = \"app-smoke\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&reexport_ws.join("backend/crates/app_smoke/src/lib.rs"), "");

    // Install BOTH rust-clock AND rust-identity reusing the canonical re-exported kernel!
    for block_id in ["rust-clock", "rust-identity"] {
        let (ok, out, err) = run_hachi(
            &reexport_ws,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            ok,
            "reexport kernel install {block_id} failed:\n{out}\n{err}"
        );
    }

    // Now wire `app_smoke` to consume the installed workspace crates and verify + test!
    write_file(
        &reexport_ws.join("backend/crates/app_smoke/Cargo.toml"),
        "[package]\nname = \"app-smoke\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nshared-kernel-domain.workspace = true\nshared-time-infrastructure.workspace = true\nshared-id-infrastructure.workspace = true\n",
    );
    write_file(
        &reexport_ws.join("backend/crates/app_smoke/src/lib.rs"),
        r#"
use shared_kernel_domain::{Clock, IdFactory};

pub fn stamp_and_mint(clock: &dyn Clock, ids: &dyn IdFactory) -> (i64, [u8; 16]) {
    (clock.now().as_unix_millis(), ids.new_id())
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared_id_infrastructure::{SequenceIdFactory, UlidIdFactory, UuidIdFactory, UuidV4IdFactory};
    use shared_kernel_domain::Timestamp;
    use shared_time_infrastructure::{FixedClock, SystemClock};

    #[test]
    fn real_consumer_exercises_both_reexported_kernel_ports() {
        let fixed = FixedClock::new(Timestamp::from_unix_millis(-500));
        let live = SystemClock::new();
        let seq = SequenceIdFactory::new(7, 1);
        let v7 = UuidIdFactory::new();
        let v4 = UuidV4IdFactory::new();
        let ulid = UlidIdFactory::new();

        let (t0, id0) = stamp_and_mint(&fixed, &seq);
        assert_eq!(t0, -500);
        assert_eq!(&id0[..8], &7u64.to_be_bytes());
        assert_eq!(&id0[8..], &1u64.to_be_bytes());
        assert!(stamp_and_mint(&live, &v7).0 > 1_577_836_800_000);
        assert_ne!(stamp_and_mint(&fixed, &v4).1, [0u8; 16]);
        assert_ne!(stamp_and_mint(&fixed, &ulid).1, [0u8; 16]);
    }
}
"#,
    );

    let (ok_v, out_v, err_v) = run_hachi(
        &reexport_ws,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &clock_cat.display().to_string(),
            "--extra-catalog",
            &id_cat.display().to_string(),
            "--cache-dir",
            &clock_dist.display().to_string(),
            "--cache-dir",
            &id_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_v, "reexport verify failed:\n{out_v}\n{err_v}");
    let v_json: Value = serde_json::from_str(&out_v).unwrap();
    assert_eq!(v_json["ok"], true, "{v_json}");
    assert_eq!(v_json["installed_blocks"], 2, "{v_json}");
    assert!(
        v_json["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .all(|b| b["used_kernel_port"] == true),
        "{v_json}"
    );

    // Compile and run the real Cargo workspace consumer tests!
    let status = Command::new("cargo")
        .current_dir(reexport_ws.join("backend"))
        .args(["test", "--workspace"])
        .status()
        .expect("run consumer cargo test");
    assert!(status.success(), "real reexport consumer cargo test failed");

    // Now break the kernel crate's IdFactory export after install -> `blocks verify` MUST fail!
    write_file(
        &reexport_ws.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        "mod internal_time;\npub use crate::internal_time::{Clock, UtcMillis as Timestamp};\n",
    );
    let (ok_v_broken, out_v_broken, _) = run_hachi(
        &reexport_ws,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &clock_cat.display().to_string(),
            "--extra-catalog",
            &id_cat.display().to_string(),
            "--cache-dir",
            &clock_dist.display().to_string(),
            "--cache-dir",
            &id_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_v_broken,
        "blocks verify MUST fail when IdFactory is removed from reused kernel:\n{out_v_broken}"
    );
    let vb: Value = serde_json::from_str(&out_v_broken).unwrap();
    assert_eq!(vb["ok"], false, "{vb}");
    assert!(vb["wiring_drift_count"].as_u64().unwrap() >= 1, "{vb}");
}

#[test]
fn syn_kernel_inspector_rejects_compiler_disagreement_and_unrelated_timestamps_and_verifies_real_compiles()
 {
    let tmp = TempDir::new("syn-kernel-compiler-agreement");
    let (clock_dist, clock_rev, clock_digests, clock_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist,
        &clock_rev,
        &clock_digests,
        &clock_tree,
    );
    let (id_dist, id_cat) = setup_identity_fixture_catalog(tmp.path());

    // 1. Positive control: canonical re-exports with extra defaulted methods AND an unrelated
    //    `Timestamp` struct in a second module MUST pass install, verify, AND real `cargo test`!
    let control = tmp.path().join("positive-control");
    init_consumer_repo(&control, &["rust-backend"]);
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let control_lib = r#"
mod real_time;
mod unrelated_time;
mod id_mod;

pub use crate::real_time::{Clock, Timestamp};
pub use crate::id_mod::IdFactory;

pub fn unrelated_check() -> u64 {
    unrelated_time::Timestamp::new(42).raw()
}
"#;
    let control_real_time = r#"
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timestamp(i64);
impl Timestamp {
    pub const fn from_unix_millis(millis: i64) -> Self { Self(millis) }
    pub const fn as_unix_millis(&self) -> i64 { self.0 }
}
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
    fn default_millis(&self) -> i64 { self.now().as_unix_millis() }
}
"#;
    let control_unrelated_time = r#"
pub struct Timestamp(u64);
impl Timestamp {
    pub const fn new(raw: u64) -> Self { Self(raw) }
    pub const fn raw(&self) -> u64 { self.0 }
}
"#;
    let control_id_mod = r#"
pub trait IdFactory: Send + Sync {
    fn new_id(&self) -> [u8; 16];
    fn default_tag(&self) -> u8 { 7 }
}
"#;
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        control_lib,
    );
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/src/real_time.rs"),
        control_real_time,
    );
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/src/unrelated_time.rs"),
        control_unrelated_time,
    );
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/src/id_mod.rs"),
        control_id_mod,
    );
    write_file(
        &control.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/consumer_check\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &control.join("backend/crates/consumer_check/Cargo.toml"),
        "[package]\nname = \"consumer-check\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(
        &control.join("backend/crates/consumer_check/src/lib.rs"),
        "",
    );

    for block_id in ["rust-clock", "rust-identity"] {
        let (ok, out, err) = run_hachi(
            &control,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok, "control install {block_id} failed:\n{out}\n{err}");
    }

    write_file(
        &control.join("backend/crates/consumer_check/Cargo.toml"),
        "[package]\nname = \"consumer-check\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nshared-kernel-domain.workspace = true\nshared-time-infrastructure.workspace = true\nshared-id-infrastructure.workspace = true\n",
    );
    write_file(
        &control.join("backend/crates/consumer_check/src/lib.rs"),
        r#"
#[cfg(test)]
mod tests {
    use shared_id_infrastructure::{SequenceIdFactory, UlidIdFactory, UuidIdFactory, UuidV4IdFactory};
    use shared_kernel_domain::{Clock, IdFactory, Timestamp};
    use shared_time_infrastructure::{FixedClock, SystemClock};

    #[test]
    fn defaulted_trait_methods_and_unrelated_timestamp_module_compile_and_pass() {
        let fixed = FixedClock::new(Timestamp::from_unix_millis(1234));
        let c: &dyn Clock = &fixed;
        assert_eq!(c.default_millis(), 1234);
        assert!(SystemClock::new().now().as_unix_millis() > 1_577_836_800_000);
        let factories: [&dyn IdFactory; 4] = [
            &UuidIdFactory::new(),
            &UuidV4IdFactory::new(),
            &UlidIdFactory::new(),
            &SequenceIdFactory::new(1, 2),
        ];
        for f in factories {
            assert_eq!(f.default_tag(), 7);
            assert_ne!(f.new_id(), [0u8; 16]);
        }
        assert_eq!(shared_kernel_domain::unrelated_check(), 42);
    }
}
"#,
    );

    let verify_control = || {
        run_hachi(
            &control,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        )
    };
    let (ok_vc, out_vc, err_vc) = verify_control();
    assert!(ok_vc, "control verify failed:\n{out_vc}\n{err_vc}");

    let status = Command::new("cargo")
        .current_dir(control.join("backend"))
        .args(["test", "--workspace"])
        .status()
        .expect("run control cargo test");
    assert!(status.success(), "control cargo test failed");

    // 2. Post-install mutations matching every compiler-disagreement case MUST fail `blocks verify`!
    let id_mutations: [(&str, &str); 7] = [
        (
            "assoc-type",
            "pub trait IdFactory: Send + Sync { type Kind; fn new_id(&self) -> [u8; 16]; }",
        ),
        (
            "assoc-const-no-default",
            "pub trait IdFactory: Send + Sync { const BITS: u32; fn new_id(&self) -> [u8; 16]; }",
        ),
        (
            "async-fn",
            "pub trait IdFactory: Send + Sync { async fn new_id(&self) -> [u8; 16]; }",
        ),
        (
            "unsafe-fn",
            "pub trait IdFactory: Send + Sync { unsafe fn new_id(&self) -> [u8; 16]; }",
        ),
        (
            "cfg-any-method",
            "pub trait IdFactory: Send + Sync { #[cfg(any())] fn new_id(&self) -> [u8; 16]; }",
        ),
        (
            "unsafe-trait",
            "pub unsafe trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }",
        ),
        (
            "lifetime-receiver",
            "pub trait IdFactory: Send + Sync { fn new_id(&'static self) -> [u8; 16]; }",
        ),
    ];
    for (label, mutated_id_mod) in id_mutations {
        write_file(
            &control.join("contracts/crates/shared/kernel/domain/src/id_mod.rs"),
            mutated_id_mod,
        );
        let (ok_m, out_m, _) = verify_control();
        assert!(
            !ok_m,
            "blocks verify MUST reject IdFactory mutation '{label}':\n{out_m}"
        );
        let j: Value = serde_json::from_str(&out_m).unwrap();
        assert_eq!(j["ok"], false, "mutation '{label}': {j}");

        // Also confirm fresh pre-install preview refuses BEFORE writes!
        let fresh = tmp.path().join(format!("fresh-id-{label}"));
        init_consumer_repo(&fresh, &["rust-backend"]);
        write_file(
            &fresh.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(
            &fresh.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            mutated_id_mod,
        );
        write_file(
            &fresh.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let before = snapshot_tree_digests(&fresh);
        let (ok_p, out_p, _) = run_hachi(
            &fresh,
            &[
                "blocks",
                "install",
                "rust-identity",
                "--target",
                "rust-backend",
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_p,
            "fresh install preview MUST reject IdFactory mutation '{label}':\n{out_p}"
        );
        let pj: Value = serde_json::from_str(&out_p).unwrap();
        assert_eq!(
            pj["conflicts"][0]["code"], "incompatible_kernel_port",
            "{pj}"
        );
        assert_eq!(snapshot_tree_digests(&fresh), before);
    }
    // Restore clean id_mod.rs and verify green again.
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/src/id_mod.rs"),
        control_id_mod,
    );
    assert!(verify_control().0, "restored control must verify clean");

    // Conditional re-export `#[cfg(any())] pub use ...` MUST also fail both verify & pre-install!
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        "mod real_time;\nmod unrelated_time;\nmod id_mod;\npub use crate::real_time::{Clock, Timestamp};\n#[cfg(any())]\npub use crate::id_mod::IdFactory;\n",
    );
    assert!(
        !verify_control().0,
        "blocks verify MUST reject #[cfg(any())] pub use IdFactory"
    );
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        control_lib,
    );
    assert!(verify_control().0, "restored control_lib must verify clean");

    // 3. Same compiler-disagreement guards on Clock + Timestamp + unrelated Timestamp in another module!
    let clock_mutations: [(&str, &str); 7] = [
        (
            "clock-assoc-type",
            "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { type Instant; fn now(&self) -> Timestamp; }",
        ),
        (
            "clock-assoc-const",
            "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { const SCALE: u32; fn now(&self) -> Timestamp; }",
        ),
        (
            "clock-async-now",
            "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { async fn now(&self) -> Timestamp; }",
        ),
        (
            "clock-cfg-now",
            "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { #[cfg(any())] fn now(&self) -> Timestamp; }",
        ),
        (
            "ts-cfg-from",
            "pub struct Timestamp(i64);\nimpl Timestamp { #[cfg(any())] pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }",
        ),
        (
            "ts-async-as",
            "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub async fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }",
        ),
        (
            "ts-cfg-impl",
            "pub struct Timestamp(i64);\n#[cfg(any())]\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }",
        ),
    ];
    for (label, mutated_time) in clock_mutations {
        write_file(
            &control.join("contracts/crates/shared/kernel/domain/src/real_time.rs"),
            mutated_time,
        );
        let (ok_m, out_m, _) = verify_control();
        assert!(
            !ok_m,
            "blocks verify MUST reject Clock/Timestamp mutation '{label}':\n{out_m}"
        );

        let fresh = tmp.path().join(format!("fresh-clock-{label}"));
        init_consumer_repo(&fresh, &["rust-backend"]);
        write_file(
            &fresh.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(
            &fresh.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            mutated_time,
        );
        write_file(
            &fresh.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let before = snapshot_tree_digests(&fresh);
        let (ok_p, out_p, _) = run_hachi(
            &fresh,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-backend",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_p,
            "fresh install MUST reject Clock/Timestamp mutation '{label}':\n{out_p}"
        );
        let pj: Value = serde_json::from_str(&out_p).unwrap();
        assert_eq!(
            pj["conflicts"][0]["code"], "incompatible_kernel_port",
            "{pj}"
        );
        assert_eq!(snapshot_tree_digests(&fresh), before);
    }

    // 4. Unrelated `Timestamp` in a second module MUST NEVER satisfy root `Timestamp` methods
    //    AND `Clock::now` returning a different module's `Timestamp` MUST be rejected!
    let unrelated_cases: [(&str, &str, &str); 2] = [
        (
            "methods-only-on-other-timestamp",
            "mod other;\npub struct Timestamp(i64);\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }\n",
            "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\n",
        ),
        (
            "clock-returns-other-timestamp",
            "mod other;\npub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> other::Timestamp; }\n",
            "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\n",
        ),
    ];
    for (label, lib_src, other_src) in unrelated_cases {
        let dir = tmp.path().join(format!("unrelated-ts-{label}"));
        init_consumer_repo(&dir, &["rust-backend"]);
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            lib_src,
        );
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/src/other.rs"),
            other_src,
        );
        write_file(
            &dir.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let before = snapshot_tree_digests(&dir);
        let (ok_u, out_u, _) = run_hachi(
            &dir,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-backend",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_u,
            "unrelated Timestamp case '{label}' MUST fail before writes:\n{out_u}"
        );
        let uj: Value = serde_json::from_str(&out_u).unwrap();
        assert_eq!(
            uj["conflicts"][0]["code"], "incompatible_kernel_port",
            "{uj}"
        );
        assert_eq!(snapshot_tree_digests(&dir), before);
    }
}

#[test]
fn round4_dyn_safety_shadowing_blanket_glob_inline_mod_lib_name_and_plain_timestamp() {
    let tmp = TempDir::new("round4-kernel-agreement");
    let (clock_dist, clock_rev, clock_digests, clock_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist,
        &clock_rev,
        &clock_digests,
        &clock_tree,
    );
    let (id_dist, id_cat) = setup_identity_fixture_catalog(tmp.path());

    // 1. Positive controls:
    //    (a) Plain `Timestamp(i64)` WITHOUT `#[derive(Debug, PartialEq)]` compiles and passes
    //        `cargo test --workspace` in BOTH `reference` and `copy` modes!
    //    (b) `IdFactory` & `Clock` with ordinary dyn-safe defaults, `where Self: Sized` generic
    //        helpers, and canonical `use std::fmt; ...: fmt::Debug` compile and pass!
    for mode in ["reference", "copy"] {
        let dir = tmp.path().join(format!("plain-ts-{mode}"));
        init_consumer_repo(&dir, &["rust-backend"]);
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            r#"
use std::fmt;

// Intentionally NO `#[derive(Debug, PartialEq)]` on Timestamp!
pub struct Timestamp(i64);
impl Timestamp {
    pub const fn from_unix_millis(millis: i64) -> Self { Self(millis) }
    pub const fn as_unix_millis(&self) -> i64 { self.0 }
}

pub trait Clock: fmt::Debug + Send + Sync {
    fn now(&self) -> Timestamp;
    fn default_millis(&self) -> i64 { self.now().as_unix_millis() }
    fn observe<T>(&self, _val: T) where Self: Sized {}
}

pub trait IdFactory: Send + Sync {
    fn new_id(&self) -> [u8; 16];
    fn default_tag(&self) -> u8 { 9 }
    fn observe<T>(&self, _val: T) where Self: Sized {}
}
"#,
        );
        write_file(
            &dir.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/consumer_check\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(
            &dir.join("backend/crates/consumer_check/Cargo.toml"),
            "[package]\nname = \"consumer-check\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&dir.join("backend/crates/consumer_check/src/lib.rs"), "");

        for (block_id, block_mode) in [("rust-clock", mode), ("rust-identity", "reference")] {
            let (ok, out, err) = run_hachi(
                &dir,
                &[
                    "blocks",
                    "install",
                    block_id,
                    "--target",
                    "rust-backend",
                    "--mode",
                    block_mode,
                    "--approve",
                    "--extra-catalog",
                    &clock_cat.display().to_string(),
                    "--extra-catalog",
                    &id_cat.display().to_string(),
                    "--cache-dir",
                    &clock_dist.display().to_string(),
                    "--cache-dir",
                    &id_dist.display().to_string(),
                    "--format",
                    "json",
                ],
            );
            assert!(
                ok,
                "plain-ts ({mode}) install {block_id} ({block_mode}) failed:\n{out}\n{err}"
            );
        }

        write_file(
            &dir.join("backend/crates/consumer_check/Cargo.toml"),
            "[package]\nname = \"consumer-check\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nshared-kernel-domain.workspace = true\nshared-time-infrastructure.workspace = true\nshared-id-infrastructure.workspace = true\n",
        );
        write_file(
            &dir.join("backend/crates/consumer_check/src/lib.rs"),
            r#"
#[cfg(test)]
mod tests {
    use shared_id_infrastructure::{SequenceIdFactory, UlidIdFactory, UuidIdFactory};
    use shared_kernel_domain::{Clock, IdFactory, Timestamp};
    use shared_time_infrastructure::{FixedClock, SystemClock};

    #[test]
    fn plain_timestamp_and_where_self_sized_helpers_compile_and_pass() {
        let fixed = FixedClock::new(Timestamp::from_unix_millis(777));
        fixed.observe("ok");
        let dyn_clock: &dyn Clock = &fixed;
        assert_eq!(dyn_clock.default_millis(), 777);
        assert!(SystemClock::new().now().as_unix_millis() > 1_577_836_800_000);

        let ulid = UlidIdFactory::new();
        ulid.observe(42usize);
        let dyn_id: &dyn IdFactory = &ulid;
        assert_eq!(dyn_id.default_tag(), 9);
        assert_ne!(dyn_id.new_id(), [0u8; 16]);
        assert_ne!(UuidIdFactory::new().new_id(), [0u8; 16]);
        assert_ne!(SequenceIdFactory::new(1, 2).new_id(), [0u8; 16]);
    }
}
"#,
        );

        let (ok_v, out_v, err_v) = run_hachi(
            &dir,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok_v, "plain-ts ({mode}) verify failed:\n{out_v}\n{err_v}");

        let status = Command::new("cargo")
            .current_dir(dir.join("backend"))
            .args(["test", "--workspace"])
            .status()
            .expect("run plain-ts cargo test");
        assert!(status.success(), "plain-ts ({mode}) cargo test failed");
    }

    // 2. Establish a verified reference control repo to mutate post-install AND test every
    //    Round-4 negative repro both pre-install (unchanged tree) and post-install (verify fail)!
    let control = tmp.path().join("r4-control");
    init_consumer_repo(&control, &["rust-backend"]);
    let valid_cargo =
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    let valid_lib = r#"
pub struct Timestamp(i64);
impl Timestamp {
    pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
    pub const fn as_unix_millis(&self) -> i64 { self.0 }
}
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}
pub trait IdFactory: Send + Sync {
    fn new_id(&self) -> [u8; 16];
}
"#;
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        valid_cargo,
    );
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        valid_lib,
    );
    write_file(
        &control.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    for block_id in ["rust-clock", "rust-identity"] {
        let (ok, out, err) = run_hachi(
            &control,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok, "r4-control install {block_id} failed:\n{out}\n{err}");
    }

    let verify_control = || {
        run_hachi(
            &control,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        )
    };
    assert!(verify_control().0, "initial r4-control must verify clean");

    // Helper checking BOTH pre-install refusal (no writes) AND post-install verify failure.
    let assert_rejected_both = |label: &str,
                                block_id: &str,
                                cat_dir: &Path,
                                dist_dir: &Path,
                                expected_code: &str,
                                cargo_toml: &str,
                                files: &[(&str, &str)]| {
        // (a) Fresh pre-install check: refused before writes, tree unchanged.
        let fresh = tmp.path().join(format!("r4-fresh-{label}"));
        init_consumer_repo(&fresh, &["rust-backend"]);
        write_file(
            &fresh.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            cargo_toml,
        );
        for (rel, body) in files {
            write_file(
                &fresh
                    .join("contracts/crates/shared/kernel/domain")
                    .join(rel),
                body,
            );
        }
        write_file(
            &fresh.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let before = snapshot_tree_digests(&fresh);
        let (ok_p, out_p, _) = run_hachi(
            &fresh,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_p,
            "Round-4 repro '{label}' MUST fail fresh pre-install for {block_id}:\n{out_p}"
        );
        let pj: Value = serde_json::from_str(&out_p).unwrap();
        assert_eq!(
            pj["conflicts"][0]["code"], expected_code,
            "Round-4 repro '{label}' conflict code mismatch: {pj}"
        );
        assert_eq!(
            snapshot_tree_digests(&fresh),
            before,
            "Round-4 repro '{label}' modified workspace on refusal"
        );

        // (b) Post-install mutation on verified control repo: `blocks verify` MUST fail!
        let kdir = control.join("contracts/crates/shared/kernel/domain");
        let _ = fs::remove_dir_all(kdir.join("src"));
        write_file(&kdir.join("Cargo.toml"), cargo_toml);
        for (rel, body) in files {
            write_file(&kdir.join(rel), body);
        }
        let (ok_v, out_v, _) = verify_control();
        assert!(
            !ok_v,
            "Round-4 repro '{label}' MUST fail post-install blocks verify:\n{out_v}"
        );

        // Restore clean control kernel and confirm green again.
        let _ = fs::remove_dir_all(kdir.join("src"));
        write_file(&kdir.join("Cargo.toml"), valid_cargo);
        write_file(&kdir.join("src/lib.rs"), valid_lib);
        assert!(
            verify_control().0,
            "control must restore cleanly after '{label}'"
        );
    };

    // 1. Default associated const breaks `&dyn` (E0038) on both IdFactory and Clock.
    assert_rejected_both(
        "id-default-assoc-const",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub trait IdFactory: Send + Sync { const BITS: u32 = 128; fn new_id(&self) -> [u8; 16]; }",
        )],
    );
    assert_rejected_both(
        "clock-default-assoc-const",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { const SCALE: u32 = 1000; fn now(&self) -> Timestamp; }",
        )],
    );

    // 2. Receiverless default fn without `where Self: Sized` (E0038).
    assert_rejected_both(
        "id-receiverless-default-fn",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; fn make() {} }",
        )],
    );

    // 3. Generic default fn without `where Self: Sized` (E0038).
    assert_rejected_both(
        "id-generic-default-fn",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; fn observe<T>(&self, _: T) {} }",
        )],
    );

    // 4. `Self`-typed arg/return default fn without `where Self: Sized` (E0038).
    assert_rejected_both(
        "id-self-arg-default-fn",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; fn dup(&self, _: Self) {} }",
        )],
    );

    // 5. RPITIT `-> impl Send`, `where Self: Clone`, and by-value `self` without `where Self: Sized` (E0038).
    assert_rejected_both(
        "id-rpitit-default-fn",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; fn opaque(&self) -> impl Send { 0u8 } }",
        )],
    );
    assert_rejected_both(
        "id-where-self-clone-default-fn",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; fn bound(&self) where Self: Clone {} }",
        )],
    );
    assert_rejected_both(
        "id-by-val-self-default-fn",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; fn consume(self) {} }",
        )],
    );

    // 6. Shadowed primitive `u8` / `i64`.
    assert_rejected_both(
        "shadowed-u8",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "#[allow(non_camel_case_types)]\ntype u8 = u16;\npub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }",
        )],
    );
    assert_rejected_both(
        "shadowed-i64",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "#[allow(non_camel_case_types)]\ntype i64 = u64;\npub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }",
        )],
    );

    // 7. Shadowed `Send`, `Debug`, and `fmt` supertraits.
    assert_rejected_both(
        "shadowed-send",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub trait Send {}\npub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }",
        )],
    );
    assert_rejected_both(
        "shadowed-debug-alias",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "mod seal { pub trait Seal {} }\nuse crate::seal::Seal as Debug;\npub trait IdFactory: Debug + Send + Sync { fn new_id(&self) -> [u8; 16]; }",
        )],
    );
    assert_rejected_both(
        "shadowed-fmt-module",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "mod fmt { pub trait Debug {} }\npub trait IdFactory: fmt::Debug + Send + Sync { fn new_id(&self) -> [u8; 16]; }",
        )],
    );

    // 8. Conflicting blanket `impl<T> Trait for T` (E0119).
    assert_rejected_both(
        "blanket-impl-id-factory",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }\nimpl<T: Send + Sync> IdFactory for T { fn new_id(&self) -> [u8; 16] { [0; 16] } }",
        )],
    );
    assert_rejected_both(
        "blanket-impl-clock",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "pub struct Timestamp(i64);\nimpl Timestamp { pub fn from_unix_millis(m: i64) -> Self { Self(m) } pub fn as_unix_millis(&self) -> i64 { self.0 } }\npub trait Clock: Send + Sync { fn now(&self) -> Timestamp; }\nimpl<T: Send + Sync> Clock for T { fn now(&self) -> Timestamp { Timestamp(0) } }",
        )],
    );

    // 9. Public glob shadowed by private import (E0603).
    assert_rejected_both(
        "glob-shadowed-by-private",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "mod private { pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; } }\nmod good { pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; } }\nuse private::IdFactory;\npub use good::*;",
        )],
    );

    // 10. Two competing glob exports (E0659).
    assert_rejected_both(
        "competing-globs",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[(
            "src/lib.rs",
            "mod a { pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; } }\nmod b { pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; } }\npub use a::*;\npub use b::*;",
        )],
    );

    // 11. Inline `mod outer { pub mod ports; }` must resolve `src/outer/ports.rs` (NOT `src/ports.rs`).
    assert_rejected_both(
        "inline-mod-outer-ports",
        "rust-identity",
        &id_cat,
        &id_dist,
        "incompatible_kernel_port",
        valid_cargo,
        &[
            (
                "src/lib.rs",
                "mod outer { pub mod ports; }\npub use outer::ports::IdFactory;",
            ),
            (
                "src/ports.rs",
                "pub trait IdFactory: Send + Sync { fn new_id(&self) -> [u8; 16]; }",
            ),
            (
                "src/outer/ports.rs",
                "pub trait IdFactory: Send + Sync { fn new_id(&self) -> u32; }",
            ),
        ],
    );

    // 12. Custom `[lib] name = "custom_kernel_lib"` rejected (`invalid_kernel_domain`).
    assert_rejected_both(
        "custom-lib-name",
        "rust-identity",
        &id_cat,
        &id_dist,
        "invalid_kernel_domain",
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"custom_kernel_lib\"\n",
        &[("src/lib.rs", valid_lib)],
    );
}

#[test]
fn round5_alias_blanket_local_glob_shadow_lexical_rebuild_cutoff_dup_path_and_array_angles() {
    let tmp = TempDir::new("round5-kernel-bounds");
    let (clock_dist, clock_rev, clock_digests, clock_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist,
        &clock_rev,
        &clock_digests,
        &clock_tree,
    );
    let (id_dist, id_cat) = setup_identity_fixture_catalog(tmp.path());

    // 1. Positive control: unrelated local blanket impl `impl<T> Marker for T` + legal
    //    nested `Result<[u8; 1], ...>` within angle cap (depth 12) MUST pass verify + cargo test!
    let control = tmp.path().join("r5-control");
    init_consumer_repo(&control, &["rust-backend"]);
    let valid_cargo =
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
    let nested_ok = format!(
        "#[allow(dead_code)]\ntype BoundedNested = {}u8{};",
        "Result<[u8; 1], ".repeat(12),
        ">".repeat(12)
    );
    let valid_lib = format!(
        r#"
{nested_ok}
pub trait UnrelatedMarker {{}}
impl<T> UnrelatedMarker for T {{}}
pub struct Timestamp(i64);
impl Timestamp {{
    pub const fn from_unix_millis(m: i64) -> Self {{ Self(m) }}
    pub const fn as_unix_millis(&self) -> i64 {{ self.0 }}
}}
pub trait Clock: Send + Sync {{
    fn now(&self) -> Timestamp;
}}
pub trait IdFactory: Send + Sync {{
    fn new_id(&self) -> [u8; 16];
}}
"#
    );
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        valid_cargo,
    );
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        &valid_lib,
    );
    write_file(
        &control.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    for block_id in ["rust-clock", "rust-identity"] {
        let (ok, out, err) = run_hachi(
            &control,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok, "r5-control install {block_id} failed:\n{out}\n{err}");
    }

    let verify_control = || {
        run_hachi(
            &control,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        )
    };
    assert!(verify_control().0, "initial r5-control must verify clean");
    let status = Command::new("cargo")
        .current_dir(control.join("backend"))
        .args(["test", "--workspace"])
        .status()
        .expect("run r5-control cargo test");
    assert!(status.success(), "r5-control cargo test failed");

    let assert_rejected_both = |label: &str,
                                block_id: &str,
                                cat_dir: &Path,
                                dist_dir: &Path,
                                files: &[(&str, &str)],
                                must_contain: Option<&str>,
                                must_not_contain: Option<&str>| {
        // (a) Pre-install refusal with byte-for-byte unchanged workspace.
        let fresh = tmp.path().join(format!("r5-fresh-{label}"));
        init_consumer_repo(&fresh, &["rust-backend"]);
        write_file(
            &fresh.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            valid_cargo,
        );
        for (rel, body) in files {
            write_file(
                &fresh
                    .join("contracts/crates/shared/kernel/domain")
                    .join(rel),
                body,
            );
        }
        write_file(
            &fresh.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let before = snapshot_tree_digests(&fresh);
        let (ok_p, out_p, _) = run_hachi(
            &fresh,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_p,
            "Round-5 repro '{label}' MUST fail fresh pre-install for {block_id}:\n{out_p}"
        );
        let pj: Value = serde_json::from_str(&out_p).unwrap();
        assert_eq!(
            pj["conflicts"][0]["code"], "incompatible_kernel_port",
            "Round-5 repro '{label}' conflict code mismatch: {pj}"
        );
        let msg = pj["conflicts"][0]["message"].as_str().unwrap_or("");
        if let Some(needle) = must_contain {
            assert!(
                msg.contains(needle),
                "Round-5 repro '{label}' message '{msg}' missing '{needle}'"
            );
        }
        if let Some(forbidden) = must_not_contain {
            assert!(
                !msg.contains(forbidden),
                "Round-5 repro '{label}' message '{msg}' should not contain '{forbidden}'"
            );
        }
        assert_eq!(
            snapshot_tree_digests(&fresh),
            before,
            "Round-5 repro '{label}' modified workspace on refusal"
        );

        // (b) Post-install mutation on verified control repo: `blocks verify` MUST fail!
        let kdir = control.join("contracts/crates/shared/kernel/domain");
        let _ = fs::remove_dir_all(kdir.join("src"));
        for (rel, body) in files {
            write_file(&kdir.join(rel), body);
        }
        let (ok_v, out_v, _) = verify_control();
        assert!(
            !ok_v,
            "Round-5 repro '{label}' MUST fail post-install blocks verify:\n{out_v}"
        );

        // Restore clean control kernel and confirm green again.
        let _ = fs::remove_dir_all(kdir.join("src"));
        write_file(&kdir.join("src/lib.rs"), &valid_lib);
        assert!(
            verify_control().0,
            "r5-control must restore cleanly after '{label}'"
        );
    };

    // 1a. Blanket impl via module alias (`use crate::port as kernel; impl<T> kernel::IdFactory for T`).
    assert_rejected_both(
        "blanket-via-module-alias",
        "rust-identity",
        &id_cat,
        &id_dist,
        &[(
            "src/lib.rs",
            r#"
mod port {
    pub trait IdFactory: Send + Sync {
        fn new_id(&self) -> [u8; 16];
    }
}
pub use port::IdFactory;
use crate::port as kernel;
impl<T: Send + Sync> kernel::IdFactory for T {
    fn new_id(&self) -> [u8; 16] { [0; 16] }
}
"#,
        )],
        Some("outside the supported verification subset"),
        Some("E0119"),
    );

    // 1b. Explicit `pub use v2::IdFactory` overriding `pub use v1::*` before blanket impl.
    assert_rejected_both(
        "blanket-after-explicit-over-glob",
        "rust-identity",
        &id_cat,
        &id_dist,
        &[(
            "src/lib.rs",
            r#"
mod v1 {
    pub trait IdFactory {}
}
mod v2 {
    pub trait IdFactory: Send + Sync {
        fn new_id(&self) -> [u8; 16];
    }
}
pub use v1::*;
pub use v2::IdFactory;
impl<T: Send + Sync> IdFactory for T {
    fn new_id(&self) -> [u8; 16] { [0; 16] }
}
"#,
        )],
        Some("outside the supported verification subset"),
        Some("E0119"),
    );

    // 1c. Fn-constrained blanket impl: conservatively refused as unsupported (no definitive conflict claim).
    assert_rejected_both(
        "blanket-fn-constrained",
        "rust-identity",
        &id_cat,
        &id_dist,
        &[(
            "src/lib.rs",
            r#"
pub trait IdFactory: Send + Sync {
    fn new_id(&self) -> [u8; 16];
}
impl<T: Fn() + Send + Sync> IdFactory for T {
    fn new_id(&self) -> [u8; 16] { [0; 16] }
}
"#,
        )],
        Some("outside the supported verification subset"),
        Some("E0119"),
    );

    // 2. Local glob importing shadowed reserved name `Send` (and `fmt` module).
    assert_rejected_both(
        "local-glob-shadowed-send",
        "rust-identity",
        &id_cat,
        &id_dist,
        &[(
            "src/lib.rs",
            r#"
mod domain {
    pub trait Send {}
}
use domain::*;
pub trait IdFactory: Send + Sync {
    fn new_id(&self) -> [u8; 16];
}
"#,
        )],
        Some("shadows reserved"),
        None,
    );
    assert_rejected_both(
        "local-glob-shadowed-fmt-mod",
        "rust-identity",
        &id_cat,
        &id_dist,
        &[(
            "src/lib.rs",
            r#"
mod domain {
    pub mod fmt {
        pub trait Debug {}
    }
}
use domain::*;
pub trait IdFactory: fmt::Debug + Send + Sync {
    fn new_id(&self) -> [u8; 16];
}
"#,
        )],
        Some("shadows reserved"),
        None,
    );

    // 3. Explicit `pub use crate::bridge::Stamp` overriding `pub use crate::primary::*` inside `service`.
    assert_rejected_both(
        "lexical-rebuild-explicit-over-glob",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        &[(
            "src/lib.rs",
            r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub fn as_unix_millis(&self) -> i64 { self.0 }
    }
    pub use Timestamp as Stamp;
}
mod alternate {
    pub struct Stamp(i64);
}
mod bridge {
    pub use crate::alternate::Stamp;
}
mod service {
    pub use crate::primary::*;
    pub use crate::bridge::Stamp;
    pub trait Clock: Send + Sync {
        fn now(&self) -> Stamp;
    }
}
pub use crate::primary::Timestamp;
pub use crate::service::Clock;
"#,
        )],
        Some("does not resolve to the crate-root `Timestamp`"),
        None,
    );

    // 4a. Exact 32-module chain (`layer0..layer31`) and 33-module chain (`layer0..layer32`) must
    //     both fail closed at the convergence cutoff (never accepting stale primary Timestamp!).
    for depth in [31usize, 32usize] {
        let mut chain_src = String::from(
            r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub fn as_unix_millis(&self) -> i64 { self.0 }
    }
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
    }
}
mod alternate {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod layer0 { pub use crate::alternate::Timestamp; }
"#,
        );
        for idx in 1..=depth {
            chain_src.push_str(&format!(
                "mod layer{idx} {{ pub use crate::layer{}::Timestamp; }}\n",
                idx - 1
            ));
        }
        chain_src.push_str(&format!(
            "pub use crate::primary::*;\npub use crate::layer{depth}::Timestamp;\n"
        ));
        assert_rejected_both(
            &format!("reexport-chain-cutoff-{depth}"),
            "rust-clock",
            &clock_cat,
            &clock_dist,
            &[("src/lib.rs", &chain_src)],
            Some("did not converge"),
            None,
        );
    }

    // 4b. Root module alias re-export & external explicit `pub use` overriding glob must both fail closed!
    assert_rejected_both(
        "root-module-alias-reexport",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        &[(
            "src/lib.rs",
            r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub fn as_unix_millis(&self) -> i64 { self.0 }
    }
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
    }
}
mod alternate {
    pub struct Timestamp(i64);
}
pub use primary::*;
use crate::alternate as alt;
pub use alt::Timestamp;
"#,
        )],
        Some("outside the supported verification subset"),
        None,
    );
    assert_rejected_both(
        "external-explicit-pub-use-over-glob",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        &[(
            "src/lib.rs",
            r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub fn as_unix_millis(&self) -> i64 { self.0 }
    }
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
    }
}
pub use primary::*;
pub use core::time::Duration as Timestamp;
"#,
        )],
        Some("outside the supported verification subset"),
        None,
    );

    // 5. Duplicate `#[path = "time.rs"]` modules defining two distinct module identities.
    assert_rejected_both(
        "duplicate-path-attr-modules",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        &[
            (
                "src/lib.rs",
                r#"
#[path = "time.rs"]
mod primary;
#[path = "time.rs"]
mod alternate;
pub use crate::primary::*;
pub use crate::alternate::Timestamp;
"#,
            ),
            (
                "src/time.rs",
                r#"
pub struct Timestamp(i64);
impl Timestamp {
    pub fn from_unix_millis(m: i64) -> Self { Self(m) }
    pub fn as_unix_millis(&self) -> i64 { self.0 }
}
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}
"#,
            ),
        ],
        Some("duplicate module source file"),
        None,
    );

    // 6. 49 nested `Result<[u8; 1], ...>` where `;` inside `[u8; 1]` MUST NOT reset outer angle depth!
    let deep_array_angles = format!(
        r#"
#[allow(dead_code)]
type Deep = {}u8{};
pub trait IdFactory: Send + Sync {{
    fn new_id(&self) -> [u8; 16];
}}
"#,
        "Result<[u8; 1], ".repeat(49),
        ">".repeat(49)
    );
    assert_rejected_both(
        "nested-result-array-semicolon-angle-cap",
        "rust-identity",
        &id_cat,
        &id_dist,
        &[("src/lib.rs", &deep_array_angles)],
        Some("generic angle nesting depth"),
        None,
    );
}

#[test]
fn round6_opaque_local_override_ancestor_glob_shadow_edge_upgrade_and_qualified_angles() {
    let tmp = TempDir::new("round6-kernel-bounds");
    let (clock_dist, clock_rev, clock_digests, clock_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist,
        &clock_rev,
        &clock_digests,
        &clock_tree,
    );
    let (id_dist, id_cat) = setup_identity_fixture_catalog(tmp.path());

    let valid_cargo =
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";

    // 1. Positive control (a): multi-hop explicit edge overriding provisional glob (`legacy::*`
    //    overridden by `bridge::Timestamp -> primary::Timestamp`, re-exported by root) compiles!
    let pos_a = tmp.path().join("r6-pos-edge-upgrade");
    init_consumer_repo(&pos_a, &["rust-backend"]);
    write_file(
        &pos_a.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        valid_cargo,
    );
    write_file(
        &pos_a.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod legacy {
    pub struct Timestamp;
    pub struct Label;
}
mod bridge {
    pub use crate::primary::Timestamp;
}
mod ports {
    pub use crate::legacy::*;
    pub use crate::bridge::Timestamp;
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
        fn label(&self) -> Label { Label }
    }
}
pub use ports::{Clock, Timestamp};
"#,
    );
    write_file(
        &pos_a.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let (ok_a, out_a, err_a) = run_hachi(
        &pos_a,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &clock_cat.display().to_string(),
            "--cache-dir",
            &clock_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_a, "r6 pos-a install failed:\n{out_a}\n{err_a}");
    let (ok_va, out_va, err_va) = run_hachi(
        &pos_a,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &clock_cat.display().to_string(),
            "--cache-dir",
            &clock_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_va, "r6 pos-a verify failed:\n{out_va}\n{err_va}");
    assert!(
        Command::new("cargo")
            .current_dir(pos_a.join("backend"))
            .args(["test", "--workspace"])
            .status()
            .expect("cargo test pos-a")
            .success(),
        "r6 pos-a cargo test failed"
    );

    // 2. Positive control (b): child module importing parent private `Timestamp` via `use super::*`!
    let pos_b = tmp.path().join("r6-pos-super-private");
    init_consumer_repo(&pos_b, &["rust-backend"]);
    write_file(
        &pos_b.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        valid_cargo,
    );
    write_file(
        &pos_b.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod holder {
    use crate::primary::Timestamp;
    pub mod child {
        use super::*;
        pub trait Clock: Send + Sync {
            fn now(&self) -> Timestamp;
        }
    }
}
pub use holder::child::Clock;
pub use primary::Timestamp;
"#,
    );
    write_file(
        &pos_b.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let (ok_b, out_b, err_b) = run_hachi(
        &pos_b,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &clock_cat.display().to_string(),
            "--cache-dir",
            &clock_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_b, "r6 pos-b install failed:\n{out_b}\n{err_b}");
    assert!(
        Command::new("cargo")
            .current_dir(pos_b.join("backend"))
            .args(["test", "--workspace"])
            .status()
            .expect("cargo test pos-b")
            .success(),
        "r6 pos-b cargo test failed"
    );

    // 3. Verified control repo for post-install `blocks verify` mutation checks alongside fresh pre-install.
    let control = tmp.path().join("r6-control");
    init_consumer_repo(&control, &["rust-backend"]);
    let valid_lib = r#"
pub struct Timestamp(i64);
impl Timestamp {
    pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
    pub const fn as_unix_millis(&self) -> i64 { self.0 }
}
pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}
pub trait IdFactory: Send + Sync {
    fn new_id(&self) -> [u8; 16];
}
"#;
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        valid_cargo,
    );
    write_file(
        &control.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        valid_lib,
    );
    write_file(
        &control.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    for block_id in ["rust-clock", "rust-identity"] {
        let (ok, out, err) = run_hachi(
            &control,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok, "r6 control install {block_id} failed:\n{out}\n{err}");
    }
    let verify_control = || {
        run_hachi(
            &control,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--extra-catalog",
                &id_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--cache-dir",
                &id_dist.display().to_string(),
                "--format",
                "json",
            ],
        )
    };
    assert!(verify_control().0, "r6 control must verify clean");

    let assert_rejected_both = |label: &str,
                                block_id: &str,
                                cat_dir: &Path,
                                dist_dir: &Path,
                                lib_src: &str| {
        let fresh = tmp.path().join(format!("r6-fresh-{label}"));
        init_consumer_repo(&fresh, &["rust-backend"]);
        write_file(
            &fresh.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            valid_cargo,
        );
        write_file(
            &fresh.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            lib_src,
        );
        write_file(
            &fresh.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let before = snapshot_tree_digests(&fresh);
        let (ok_p, out_p, _) = run_hachi(
            &fresh,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_p,
            "Round-6 repro '{label}' MUST fail fresh pre-install for {block_id}:\n{out_p}"
        );
        let pj: Value = serde_json::from_str(&out_p).unwrap();
        assert_eq!(
            pj["conflicts"][0]["code"], "incompatible_kernel_port",
            "Round-6 repro '{label}' code mismatch: {pj}"
        );
        assert_eq!(
            snapshot_tree_digests(&fresh),
            before,
            "Round-6 repro '{label}' modified workspace on refusal"
        );

        write_file(
            &control.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            lib_src,
        );
        let (ok_v, out_v, _) = verify_control();
        assert!(
            !ok_v,
            "Round-6 repro '{label}' MUST fail post-install blocks verify:\n{out_v}"
        );
        write_file(
            &control.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            valid_lib,
        );
        assert!(
            verify_control().0,
            "r6 control must restore cleanly after '{label}'"
        );
    };

    // Repro 1a: `bridge` publicly re-exports `std::time::Instant as Timestamp`; `ports` imports
    // `use crate::primary::*; use crate::bridge::Timestamp;` (explicit opaque overrides glob!).
    assert_rejected_both(
        "opaque-std-instant-override-glob",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub fn as_unix_millis(&self) -> i64 { self.0 }
    }
    pub struct Label;
}
mod bridge {
    pub use std::time::Instant as Timestamp;
}
mod ports {
    use crate::primary::*;
    use crate::bridge::Timestamp;
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
        fn label(&self) -> Label { Label }
    }
}
pub use primary::Timestamp;
pub use ports::Clock;
"#,
    );

    // Repro 1b: `bridge` declares `pub(crate) type Timestamp = crate::alternative::Tick;`;
    // `ports` imports `use crate::primary::*; use crate::bridge::Timestamp;`.
    assert_rejected_both(
        "pub-crate-type-alias-override-glob",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub fn as_unix_millis(&self) -> i64 { self.0 }
    }
    pub struct Label;
}
mod alternative {
    pub struct Tick;
}
mod bridge {
    pub(crate) type Timestamp = crate::alternative::Tick;
}
mod ports {
    use crate::primary::*;
    use crate::bridge::Timestamp;
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
        fn label(&self) -> Label { Label }
    }
}
pub use primary::Timestamp;
pub use ports::Clock;
"#,
    );

    // Repro 2: Child module `use super::*;` inheriting ancestor private `use crate::domain::Send;`!
    assert_rejected_both(
        "ancestor-private-send-via-super-glob",
        "rust-identity",
        &id_cat,
        &id_dist,
        r#"
mod domain {
    pub trait Send {}
}
mod services {
    use crate::domain::Send;
    mod ids {
        use super::*;
        pub trait IdFactory: Send + Sync {
            fn new_id(&self) -> [u8; 16];
        }
    }
    pub use ids::IdFactory;
}
pub use services::IdFactory;
"#,
    );

    // Repro 4: 49 nested `Result<<u8 as Word>::Out, ...>` with `<<` qualified paths!
    let deep_qualified = format!(
        r#"
pub trait Word {{ type Out; }}
impl Word for u8 {{ type Out = u8; }}
#[allow(dead_code)]
type Deep = {}u8{};
pub trait IdFactory: Send + Sync {{
    fn new_id(&self) -> [u8; 16];
}}
"#,
        "Result<<u8 as Word>::Out, ".repeat(49),
        ">".repeat(49)
    );
    assert_rejected_both(
        "nested-qualified-double-lt-angle-cap",
        "rust-identity",
        &id_cat,
        &id_dist,
        &deep_qualified,
    );
}

#[test]
fn round7_multihop_bridge_wildcards_super_chain_shift_const_and_competing_opaque_glob() {
    let tmp = TempDir::new("round7-bridge-wildcards");
    let (clock_dist, clock_rev, clock_digests, clock_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist,
        &clock_rev,
        &clock_digests,
        &clock_tree,
    );
    let (id_dist, id_cat) = setup_identity_fixture_catalog(tmp.path());

    let valid_cargo =
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";

    let assert_valid_compiles = |label: &str,
                                 block_id: &str,
                                 cat_dir: &Path,
                                 dist_dir: &Path,
                                 lib_src: &str| {
        let dir = tmp.path().join(format!("r7-ok-{label}"));
        init_consumer_repo(&dir, &["rust-backend"]);
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            valid_cargo,
        );
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            lib_src,
        );
        write_file(
            &dir.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let (ok, out, err) = run_hachi(
            &dir,
            &[
                "blocks",
                "install",
                block_id,
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok, "r7 valid '{label}' install failed:\n{out}\n{err}");
        let (ok_v, out_v, err_v) = run_hachi(
            &dir,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &cat_dir.display().to_string(),
                "--cache-dir",
                &dist_dir.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok_v, "r7 valid '{label}' verify failed:\n{out_v}\n{err_v}");
        assert!(
            Command::new("cargo")
                .current_dir(dir.join("backend"))
                .args(["test", "--workspace"])
                .status()
                .expect("cargo test r7 valid")
                .success(),
            "r7 valid '{label}' cargo test failed"
        );
    };

    // 1. Multi-hop bridge `IdFactory` re-exported via wildcard `pub use ports::*;`.
    assert_valid_compiles(
        "bridge-id-wildcard",
        "rust-identity",
        &id_cat,
        &id_dist,
        r#"
mod primary {
    pub trait IdFactory: Send + Sync {
        fn new_id(&self) -> [u8; 16];
    }
}
mod bridge {
    pub use crate::primary::IdFactory;
}
mod ports {
    pub use crate::bridge::IdFactory;
}
pub use ports::*;
"#,
    );

    // 2a. Multi-hop bridge `Timestamp` -> `ports` defining `Clock`, root `pub use ports::*;`.
    assert_valid_compiles(
        "bridge-clock-wildcard",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod bridge {
    pub use crate::primary::Timestamp;
}
mod ports {
    pub use crate::bridge::Timestamp;
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
    }
}
pub use ports::*;
"#,
    );

    // 2b. Same bridge + explicit `pub use primary::Timestamp;` alongside `pub use ports::*;`.
    assert_valid_compiles(
        "bridge-clock-wildcard-plus-explicit",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod bridge {
    pub use crate::primary::Timestamp;
}
mod ports {
    pub use crate::bridge::Timestamp;
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
    }
}
pub use ports::*;
pub use primary::Timestamp;
"#,
    );

    // 3. Multi-hop private parent chain `holder -> mid -> child` with `use super::*;`.
    assert_valid_compiles(
        "private-parent-super-chain",
        "rust-clock",
        &clock_cat,
        &clock_dist,
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod holder {
    use crate::primary::Timestamp;
    pub mod mid {
        use super::Timestamp;
        pub mod child {
            use super::*;
            pub trait Clock: Send + Sync {
                fn now(&self) -> Timestamp;
            }
        }
    }
}
pub use holder::mid::child::Clock;
pub use primary::Timestamp;
"#,
    );

    // 4. Flat arithmetic bitmask shifts `1u64 << 0 | ... | 1u64 << 24` must NOT trip angle depth!
    let bitmask_expr: String = (0..=24)
        .map(|b| format!("(1u64 << {b})"))
        .collect::<Vec<_>>()
        .join(" | ");
    let shift_lib = format!(
        r#"
pub const MASK: u64 = {bitmask_expr};
pub trait IdFactory: Send + Sync {{
    fn new_id(&self) -> [u8; 16];
}}
"#
    );
    assert_valid_compiles(
        "arithmetic-shift-bitmask",
        "rust-identity",
        &id_cat,
        &id_dist,
        &shift_lib,
    );

    // 5. Competing real glob + opaque glob (`std::time::Instant as Timestamp`) MUST still fail!
    let bad = tmp.path().join("r7-bad-competing-opaque-glob");
    init_consumer_repo(&bad, &["rust-backend"]);
    write_file(
        &bad.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        valid_cargo,
    );
    write_file(
        &bad.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
    }
}
mod bad_bridge {
    pub use std::time::Instant as Timestamp;
}
pub use primary::*;
pub use bad_bridge::*;
"#,
    );
    write_file(
        &bad.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let before = snapshot_tree_digests(&bad);
    let (ok_bad, out_bad, _) = run_hachi(
        &bad,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--extra-catalog",
            &clock_cat.display().to_string(),
            "--cache-dir",
            &clock_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_bad,
        "competing real + opaque glob MUST fail pre-install:\n{out_bad}"
    );
    assert_eq!(snapshot_tree_digests(&bad), before);
}

#[test]
fn round8_overlapping_wildcards_same_def_and_conflict_refusals() {
    let tmp = TempDir::new("round8-overlapping-wildcards");
    let (clock_dist, clock_rev, clock_digests, clock_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist,
        &clock_rev,
        &clock_digests,
        &clock_tree,
    );

    let valid_cargo =
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";

    let assert_valid_compiles = |label: &str, lib_src: &str| {
        let dir = tmp.path().join(format!("r8-ok-{label}"));
        init_consumer_repo(&dir, &["rust-backend"]);
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            valid_cargo,
        );
        write_file(
            &dir.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            lib_src,
        );
        write_file(
            &dir.join("backend/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        let (ok, out, err) = run_hachi(
            &dir,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok, "r8 valid '{label}' install failed:\n{out}\n{err}");
        let (ok_v, out_v, err_v) = run_hachi(
            &dir,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat.display().to_string(),
                "--cache-dir",
                &clock_dist.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok_v, "r8 valid '{label}' verify failed:\n{out_v}\n{err_v}");
        assert!(
            Command::new("cargo")
                .current_dir(dir.join("backend"))
                .args(["test", "--workspace"])
                .status()
                .expect("cargo test r8 valid")
                .success(),
            "r8 valid '{label}' cargo test failed"
        );
    };

    // 1. Exact Round-8 repro: overlapping `pub use crate::primary::*; pub use ports::*;` at root
    // where `ports` re-exports `bridge::Timestamp` -> `primary::Timestamp` (same DefId!).
    assert_valid_compiles(
        "overlapping-root-wildcards-same-def",
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod bridge {
    pub use crate::primary::Timestamp;
}
mod ports {
    pub use crate::bridge::Timestamp;
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
    }
}
pub use crate::primary::*;
pub use ports::*;
"#,
    );

    // 2. Intermediate module with overlapping wildcards + explicit root `pub use mid::Timestamp;`.
    assert_valid_compiles(
        "overlapping-mid-wildcards-explicit-root",
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod bridge {
    pub use crate::primary::Timestamp;
}
mod ports {
    pub use crate::bridge::Timestamp;
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
    }
}
mod mid {
    pub use crate::primary::*;
    pub use crate::ports::*;
}
pub use mid::Clock;
pub use mid::Timestamp;
"#,
    );

    // 3. Overlapping private `use super::*;` + `use crate::primary::*;` resolving to same DefId.
    assert_valid_compiles(
        "overlapping-private-super-and-primary-wildcards",
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod holder {
    use crate::primary::Timestamp;
    pub mod mid {
        use super::Timestamp;
        pub mod child {
            use crate::primary::*;
            use super::*;
            pub trait Clock: Send + Sync {
                fn now(&self) -> Timestamp;
            }
        }
    }
}
pub use holder::mid::child::Clock;
pub use primary::Timestamp;
"#,
    );

    // 4. Negative control: swapping `bridge` to `std::time::Instant as Timestamp` MUST STILL FAIL
    // cleanly without claiming false E0659 when opaque!
    let bad_instant = tmp.path().join("r8-bad-swapped-instant");
    init_consumer_repo(&bad_instant, &["rust-backend"]);
    write_file(
        &bad_instant.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        valid_cargo,
    );
    write_file(
        &bad_instant.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod bridge {
    pub use std::time::Instant as Timestamp;
}
mod ports {
    pub use crate::bridge::Timestamp;
    pub trait Clock: Send + Sync {
        fn now(&self) -> Timestamp;
    }
}
pub use crate::primary::*;
pub use ports::*;
"#,
    );
    write_file(
        &bad_instant.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let (ok_bi, out_bi, _) = run_hachi(
        &bad_instant,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--extra-catalog",
            &clock_cat.display().to_string(),
            "--cache-dir",
            &clock_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_bi,
        "overlapping wildcards with swapped Instant MUST fail:\n{out_bi}"
    );
    assert!(
        !out_bi.contains("E0659"),
        "diagnostic should not hardcode E0659 on opaque/unprovable overlap:\n{out_bi}"
    );

    // 5. Negative control: overlapping wildcards pointing to two DIFFERENT local structs MUST FAIL!
    let bad_local = tmp.path().join("r8-bad-two-local-structs");
    init_consumer_repo(&bad_local, &["rust-backend"]);
    write_file(
        &bad_local.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        valid_cargo,
    );
    write_file(
        &bad_local.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        r#"
mod primary {
    pub struct Timestamp(i64);
    impl Timestamp {
        pub const fn from_unix_millis(m: i64) -> Self { Self(m) }
        pub const fn as_unix_millis(&self) -> i64 { self.0 }
    }
}
mod other {
    pub struct FakeTimestamp(i64);
}
mod bridge {
    pub use crate::other::FakeTimestamp as Timestamp;
}
mod ports {
    pub use crate::bridge::Timestamp;
    pub trait Clock: Send + Sync {
        fn now(&self) -> crate::primary::Timestamp;
    }
}
pub use crate::primary::*;
pub use ports::*;
"#,
    );
    write_file(
        &bad_local.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let (ok_bl, out_bl, _) = run_hachi(
        &bad_local,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--extra-catalog",
            &clock_cat.display().to_string(),
            "--cache-dir",
            &clock_dist.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_bl,
        "overlapping wildcards resolving to two distinct local structs MUST fail:\n{out_bl}"
    );
}

fn build_observability_dist_and_catalog(dist_repo: &Path, ext_cat: &Path) -> String {
    fs::create_dir_all(dist_repo).unwrap();
    run_git(dist_repo, &["init", "-q", "-b", "main"]);
    run_git(dist_repo, &["config", "user.name", "Rusty"]);
    run_git(
        dist_repo,
        &[
            "config",
            "user.email",
            "5301274+mikhilraj@users.noreply.github.com",
        ],
    );

    // Self-contained zero-network offline `hachi-observability` fixture matching the real API
    // surface (including opt-in `json` feature), paired with the REAL bundled
    // `catalog/templates/rust-observability/*` templates!
    let domain_lib = r#"//! Purpose: Exposes pure zero-dependency observability domain contracts for structured
//! telemetry across backend, SDK, and runtime targets without leaking external tracing crates.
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
Module Title: Observability Domain Root Module

Module Description: Declares the pure domain observability errors, interfaces, and models
submodules exposing TelemetryPort, TelemetryEvent, SpanContext, TelemetryLevel,
TelemetryLimits, CorrelationId, AttributeValue, TelemetryAttribute, and ObservabilityError
with zero external dependencies across backend, SDK, and runtime targets cleanly.

Purpose: Declares the domain observability errors, interfaces, and models submodules
containing the inward Hexagonal TelemetryPort trait, domain errors, and bounded value
objects implemented by concrete infrastructure tracing, recording, and no-op adapters while
keeping domain and application layers decoupled from third-party tracing crates across
backend, SDK, and runtime workspaces.

Architecture Layer: Domain layer (shared observability capability).

Bounded Context: Shared portable structured telemetry and span correlation context.

Domain Responsibility: Defines the pure inward port and bounded value objects through which
domain and application logic emits redacted structured events without importing tracing.

Business Rules:
- Structured telemetry events and spans must stay strictly within configured TelemetryLimits.
- Domain and application crates must never depend directly on tracing or tracing-subscriber.

Cross-Cutting Usage: Consumed by domain services, application handlers, and owning
infrastructure adapters implementing TelemetryPort across workspace crates.

Key Constants: MAX_ALLOWED_ATTRIBUTES_PER_RECORD and bounded byte ceilings live in limits.

Usage Guidelines:
- Inject &dyn TelemetryPort, Arc<dyn TelemetryPort>, or generic TelemetryPort bounds into
  application services and wire TracingTelemetry, RecordingTelemetry, or NoopTelemetry at
  the composition root.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod errors;

/*
Module Title: Observability Domain Interfaces Module

Module Description: Declares the pure domain observability interfaces submodule exposing
the object-safe Send + Sync TelemetryPort trait implemented by concrete tracing, recording,
and no-op adapters without exposing third-party tracing crates across backend, SDK, and
runtime targets cleanly.

Purpose: Declares the domain observability interfaces submodule containing Hachi's inward
Hexagonal TelemetryPort trait implemented by single-owner infrastructure adapters while
keeping domain and application layers completely free of tracing dependencies across all
workspace targets.

Architecture Layer: Domain layer (shared observability interfaces).

Bounded Context: Shared portable structured telemetry and span correlation context.

Domain Responsibility: Defines the pure inward port contract through which domain and
application code emits bounded redacted events and scopes spans safely.

Business Rules:
- All structured telemetry emission and span scoping flows strictly through TelemetryPort.

Cross-Cutting Usage: Consumed by domain services, application handlers, and infrastructure adapters.

Key Constants: None declared in interfaces; bounds live in TelemetryLimits.

Usage Guidelines:
- Inject &dyn TelemetryPort, Arc<dyn TelemetryPort>, or generic TelemetryPort bounds into
  application services and wire TracingTelemetry, RecordingTelemetry, or NoopTelemetry at
  the composition root.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod interfaces;

/*
Module Title: Observability Domain Models Module

Module Description: Declares the pure domain observability models submodule exposing
TelemetryLevel, TelemetryLimits, CorrelationId, AttributeValue, TelemetryAttribute,
TelemetryEvent, and SpanContext value objects with zero external crate dependencies across
backend, SDK, and runtime targets cleanly.

Purpose: Declares the domain observability models submodule containing all pure domain
observability value objects, safety budgets, and bounded event and span descriptors shared
cleanly across domain, application, and infrastructure layers with zero external crates.

Architecture Layer: Domain layer (shared observability models).

Bounded Context: Shared portable structured telemetry and span correlation context.

Domain Responsibility: Encapsulates validated severity levels, resource budgets, correlation
identifiers, redacted attributes, events, and span descriptors.

Business Rules:
- All identifiers, names, and attributes obey configured byte limits and ASCII hygiene.

Cross-Cutting Usage: Consumed by domain services, TelemetryPort signatures, and infrastructure adapters.

Key Constants: Shipped default limits live on TelemetryLimits::default_limits().

Usage Guidelines:
- Construct validated CorrelationId, TelemetryEvent, and SpanContext instances through their
  fallible domain constructors using shipped or custom TelemetryLimits budgets before passing
  borrowed references into TelemetryPort across backend, SDK, and runtime application
  handlers cleanly.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod models;

pub use errors::ObservabilityError;
pub use interfaces::TelemetryPort;
pub use models::{
    AttributeValue, CorrelationId, SpanContext, TelemetryAttribute, TelemetryEvent, TelemetryLevel,
    TelemetryLimits,
};
"#;

    let domain_errors_mod = r#"//! Purpose: Exposes pure domain observability errors submodule.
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
Module Title: Observability Domain Errors Module

Module Description: Declares the observability_error submodule containing the pure domain
ObservabilityError enumeration shared across models, interfaces, and infrastructure adapters
without leaking external tracing or subscriber parser error types across domain boundaries.

Purpose: Declares the observability_error submodule exposing the pure domain ObservabilityError
enumeration shared across observability domain models, TelemetryPort contracts, and
infrastructure adapters without coupling business logic to third-party tracing crates.

Architecture Layer: Domain layer (shared observability error catalog).

Bounded Context: Shared portable structured telemetry and span correlation context.

Domain Responsibility: Defines typed domain validation, safety limit, and subscriber
initialization failure variants deterministically across all Rust workspace targets.

Business Rules Enforced:
- Reject invalid span names, keys, correlation IDs, limit budgets, and duplicate subscriber init fail-closed.

Error Categories:
- Validation failures, limit budget errors, filter errors, and subscriber lifecycle failures.

Error Context:
Returned by fallible observability domain value constructors (CorrelationId, TelemetryEvent,
SpanContext, TelemetryLimits) and composition-root global or thread-scoped subscriber
bootstrap helpers whenever input hygiene, limit ceilings, filter parsing, or registration
invariants fail across backend, SDK, and runtime targets.

Key Errors:
- ObservabilityError enumerating all seven typed observability failure conditions.

Recovery Patterns:
- Reject bad config at startup; treat SubscriberAlreadyInitialized idempotently when expected.

Usage Context:
Re-exported at crate root for domain models, application services, composition-root startup
bootstrap handlers, and infrastructure facades so callers match concrete failure variants
deterministically without importing external tracing or tracing-subscriber error types.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod observability_error;

pub use observability_error::ObservabilityError;
"#;

    let domain_errors_file = r#"//! Purpose: Defines pure domain ObservabilityError enumeration.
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
Purpose: ObservabilityError enumerates the seven pure domain failure modes for telemetry
validation, limit configuration, filter directives, and fail-closed global subscriber
initialization across backend, SDK, and runtime workspaces without allocating heap memory
or leaking third-party tracing or tracing-subscriber error types across Hexagonal domain
boundaries so callers classify, log, and recover from observability configuration, input
validation, filter syntax rejection, and duplicate global subscriber registration failures
deterministically across every workspace crate, composition root, integration test harness,
and target architecture cleanly without panicking or losing diagnostic fidelity.

Error Categories:
- Validation, limit budget, filter syntax, and subscriber lifecycle failures.

Business Implications:
- Rejects malformed inputs and duplicate global subscriber bootstrap fail-closed.

Recovery Guidance:
- Reject invalid configuration at startup; handle SubscriberAlreadyInitialized idempotently.

Usage Context:
Returned by fallible telemetry constructors and global/scoped subscriber bootstrap helpers.

Variants:
- InvalidSpanName: rejected empty, oversized, or control-character span or event target name.
- InvalidAttributeKey: rejected empty, oversized, or disallowed structured attribute key.
- InvalidCorrelationId: rejected empty, whitespace, or control-character correlation identifier.
- InvalidLimitConfig: rejected zero or out-of-range TelemetryLimits configuration.
- InvalidFilterDirective: rejected oversized, control-character, or malformed filter directive.
- SubscriberAlreadyInitialized: global tracing subscriber was already registered in this process.
- SubscriberInitFailed: underlying global tracing subscriber installation failed.

Generics:
None - declares no generic type parameters.

Lifetimes:
None - Copy enum with no lifetime parameters.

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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservabilityError {
    InvalidSpanName,
    InvalidAttributeKey,
    InvalidCorrelationId,
    InvalidLimitConfig,
    InvalidFilterDirective,
    SubscriberAlreadyInitialized,
    SubscriberInitFailed,
    UnsupportedConfiguration,
}
"#;

    let domain_models_mod = r#"//! Purpose: Exposes pure domain observability value objects submodule.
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
Module Title: Observability Domain Models Module

Module Description: Declares the telemetry_models submodule exposing TelemetryLevel,
TelemetryLimits, CorrelationId, AttributeValue, TelemetryAttribute, TelemetryEvent, and
SpanContext value objects with zero external crate dependencies across backend, SDK, and
runtime workspaces so domain and application callers build bounded, redacted structured
telemetry records cleanly without ever importing third-party tracing libraries directly.

Purpose: Declares the telemetry_models submodule containing all pure domain observability
value objects, safety limits, and bounded event and span models shared cleanly across
domain, application, and infrastructure crates without depending on third-party tracing
libraries.

Architecture Layer: Domain layer (shared observability models).

Bounded Context: Shared portable structured telemetry and span correlation context.

Domain Responsibility: Encapsulates validated severity levels, bounded resource budgets,
correlation IDs, redacted attributes, events, and spans with strict invariants.

Business Rules:
- All identifiers and attributes obey configured byte ceilings and printable ASCII hygiene.

Key Aggregates:
- TelemetryLimits, CorrelationId, TelemetryAttribute, TelemetryEvent, and SpanContext value objects.

Team: Rusty (Core Architecture), Tyler (Senior Domain Architect), Sonny (Product Owner).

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
pub mod telemetry_models;

pub use telemetry_models::{
    AttributeValue, CorrelationId, SpanContext, TelemetryAttribute, TelemetryEvent, TelemetryLevel,
    TelemetryLimits,
};
"#;

    let domain_interfaces_mod = r#"//! Purpose: Groups inward Hexagonal domain observability port traits inside interfaces.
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
Module Purpose: Declares and re-exports the telemetry_port submodule containing Hachi's
canonical inward Hexagonal TelemetryPort trait so backend, SDK, and runtime workspaces
decouple structured logging, event emission, and correlated span scoping completely from
external tracing and tracing-subscriber crates while preserving automatic sensitive-key
redaction, bounded memory caps, and deterministic testing across every architectural layer
and deployment profile cleanly.

Purpose: Declares the telemetry_port submodule exporting the inward Hexagonal TelemetryPort
trait implemented by single-owner observability infrastructure adapters without leaking
external tracing dependencies across backend, SDK, and runtime workspace layers.

Contract Philosophy: Global tracing subscribers and log sinks are impure infrastructure
concerns that break test determinism when called directly inside business logic. Modeling
observability strictly behind an object-safe Send + Sync TelemetryPort keeps domain crates
zero-dependency and enables deterministic RecordingTelemetry and NoopTelemetry test doubles.

Design Principles:
- Keep TelemetryPort minimal and object-safe with three focused operations (is_enabled, emit,
  and synchronous closure-scoped with_span) so callers never handle non-Send span guards.
- Enforce Send + Sync supertraits so shared telemetry handles compose cleanly across concurrent
  async tasks and multi-threaded worker pools.
- Keep zero external crate dependencies on the trait definition and all parameter models.

Key Contracts:
- TelemetryPort: inward Hexagonal trait emitting bounded events and scoping spans safely.

Implementation Location: Implemented strictly inside the owning shared observability
infrastructure crate via TracingTelemetry, RecordingTelemetry, and NoopTelemetry.

Related Modules:
- Crate root lib.rs: re-exports TelemetryPort and supporting domain value objects for all callers.
- Owning infrastructure facade: implements TelemetryPort over pinned hachi-observability.

Usage Patterns:
- Accept &dyn TelemetryPort, Arc<dyn TelemetryPort>, or generic TelemetryPort bounds inside
  domain services and application handlers so production composition roots inject
  TracingTelemetry wired to a global subscriber, while unit and integration tests inject
  RecordingTelemetry or NoopTelemetry cleanly without mutating global subscriber state or
  coupling business logic to tracing.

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
pub mod telemetry_port;

pub use telemetry_port::TelemetryPort;
"#;

    let domain_models_file = r#"//! Purpose: Defines minimal zero-dep observability domain value objects matching the
//! exact public surface consumed by catalog/templates/rust-observability/ref_facade.rs.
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

use crate::ObservabilityError;

/*
Purpose: TelemetryLevel defines the five ordered pure domain severity levels Trace, Debug,
Info, Warn, and Error used by TelemetryPort implementations, structured telemetry events,
scoped spans, and subscriber configuration builders across backend, SDK, and runtime
workspaces without exposing external tracing::Level types across domain layer boundaries
so severity threshold checks, minimum-level filtering, canonical lowercase ASCII
formatting, and case-insensitive directive parsing remain deterministic, total, compile-time
exhaustive, and completely allocation-free across every workspace crate, composition root,
service bootstrap routine, and unit or integration testing harness across all supported
Rust workspace targets cleanly.

Implements:
Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, and PartialOrd.

Entries:
- Trace, Debug, Info, Warn, Error ordered from most verbose to highest severity.

Entry Data:
All five TelemetryLevel variants are zero-sized unit enum variants carrying no associated
payload fields, strings, or heap buffers, so severity values occupy a single discriminant
byte and copy freely in CPU registers across every workspace layer without allocations.

Variants:
- Trace, Debug, Info, Warn, Error.

Variant Data:
Unit variants with zero heap allocations.

Business Rules:
- Ordering satisfies Trace < Debug < Info < Warn < Error.

State Transitions:
TelemetryLevel is an immutable Copy value enumeration representing an event or span severity
classification at construction time with zero mutable internal state and no runtime
state-machine transitions; callers select higher or lower thresholds solely by constructing
distinct values or comparing existing levels via total Ord ordering across adapters.

Default Behavior:
Defaults explicitly to TelemetryLevel::Info via #[default], providing balanced operational
visibility across production services and test harnesses without verbose debug noise or
silencing normal lifecycle events.

Serialization:
Infrastructure adapters serialize TelemetryLevel deterministically to canonical lowercase
ASCII strings ("trace", "debug", "info", "warn", "error") for structured logs, JSON fields,
and EnvFilter directives without depending on serde or third-party tracing::Level formatting
across domain crate boundaries in any backend, SDK, or runtime workspace.

Pattern Matching:
Callers and single-owner infrastructure adapters match exhaustively across all five closed
TelemetryLevel variants (Trace, Debug, Info, Warn, Error) with zero wildcard catch-all arms
so any future severity change fails at compile time rather than silently misclassifying
structured telemetry records.

Generics:
None - declares no generic type parameters.

Lifetimes:
None - Copy enum with no lifetime parameters.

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
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum TelemetryLevel {
    Trace,
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

/*
Purpose: AttributeValue represents the typed, bounded, control-character-sanitized, or
automatically sensitive-redacted value attached to a structured telemetry attribute inside
TelemetryEvent or SpanContext across backend, SDK, and runtime workspaces without retaining
raw secret strings or unbounded text payloads inside telemetry records, preserving
deterministic zero-surprise formatting across text strings, signed 64-bit integers, unsigned
64-bit integers, boolean flags, and explicitly redacted sensitive fields across every
infrastructure tracing bridge, in-memory ring recorder, and single-owner facade converter
without leaking third-party tracing field types or exposing unredacted credentials to any
downstream log collector or test capture.

Implements:
Clone, Debug, Eq, and PartialEq.

Entries:
- Text(String), Int(i64), Uint(u64), Bool(bool), and Redacted.

Entry Data:
Text holds a bounded sanitized UTF-8 String; Int holds i64; Uint holds u64; Bool holds bool;
Redacted is a zero-sized unit variant retaining zero raw secret bytes anywhere in memory.

Variants:
- Text, Int, Uint, Bool, Redacted.

Variant Data:
Bounded scalar or String payloads with Redacted carrying no secret bytes.

Business Rules:
- Sensitive keys always store AttributeValue::Redacted with zero raw secret retention.

State Transitions:
AttributeValue is an immutable domain value object constructed once during attribute
validation and redaction with zero runtime state transitions; sensitive keys transition
irreversibly to AttributeValue::Redacted prior to storage so original secret payloads can
never be recovered, mutated, or logged by downstream infrastructure adapters.

Default Behavior:
AttributeValue intentionally implements no Default variant so domain callers must choose an
explicit typed scalar or sanitized text representation (or automatic Redacted replacement)
at construction rather than emitting ambiguous empty placeholder attributes.

Serialization:
Infrastructure formatters serialize Text as bounded sanitized UTF-8 without control bytes,
Int and Uint as base-10 decimal numerals, Bool as lowercase "true"/"false", and Redacted
unconditionally as the static "[REDACTED]" placeholder across both plain text and opt-in JSON
structured log sinks.

Pattern Matching:
Single-owner infrastructure adapters and facade converters match exhaustively across all five
AttributeValue variants (Text, Int, Uint, Bool, Redacted) without catch-all arms, routing
Redacted entries strictly to safe placeholder or empty-input redaction paths so secrets never
leak into external tracing sinks.

Generics:
None - declares no generic type parameters.

Lifetimes:
None - owns any String payload directly.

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
pub enum AttributeValue {
    Text(String),
    Int(i64),
    Uint(u64),
    Bool(bool),
    Redacted,
}

/*
Purpose: TelemetryLimits encapsulates the nine validated per-instance resource budgets
governing structured attribute counts, attribute key byte lengths, text value byte lengths,
structured event message byte lengths, span and target name byte lengths, active
per-thread span nesting depth, correlation ID byte lengths, in-memory recording ring
capacities, and subscriber filter directive byte limits across backend, SDK, and runtime
workspaces so structured observability stays strictly bounded in heap memory and worker
stack depth under both normal traffic and adversarial telemetry floods without depending on
any third-party crates.

Aggregate Boundaries:
Standalone Copy value object passed by value into telemetry constructors, adapters, and
subscriber builders across domain and infrastructure layers without managing external
handles, locks, or persistent storage resources of any kind.

Business Rules:
- Every field is strictly positive and bounded by hard domain safety ceilings.

Invariants:
- default_limits() returns documented positive ceilings valid for all adapters.

Implements:
Clone, Copy, Debug, Default, Eq, and PartialEq.

Fields:
- max_attributes_per_record (usize): cap on attributes per event or span.
- max_key_bytes (usize): cap on attribute key length in bytes.
- max_value_bytes (usize): cap on UTF-8 text attribute value length in bytes.
- max_message_bytes (usize): cap on UTF-8 event message length in bytes.
- max_span_name_bytes (usize): cap on span or target name length in bytes.
- max_span_depth (usize): cap on active nested spans per OS thread.
- max_correlation_id_bytes (usize): cap on correlation ID length in bytes.
- max_recorded_events (usize): FIFO ring-buffer cap for recording adapters.
- max_recorded_bytes (usize): aggregate occupied-record byte budget for recording adapters.
- max_filter_bytes (usize): cap on subscriber EnvFilter directive length in bytes.

Methods:
- default_limits() and const getters for all nine validated usize limit fields.

Generics:
None - declares no generic type parameters.

Lifetimes:
None - Copy value struct with no lifetime parameters.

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
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TelemetryLimits {
    max_attributes_per_record: usize,
    max_key_bytes: usize,
    max_value_bytes: usize,
    max_message_bytes: usize,
    max_span_name_bytes: usize,
    max_span_depth: usize,
    max_correlation_id_bytes: usize,
    max_recorded_events: usize,
    max_recorded_bytes: usize,
    max_filter_bytes: usize,
}

impl Default for TelemetryLimits {
    /*
    Purpose: Returns the shipped default TelemetryLimits budget via default_limits() so
    composition roots, domain constructors, and test harnesses construct valid bounded
    observability safety budgets consistently across backend, SDK, and runtime targets
    without repeating magic numeric constants or failing range checks at initialization.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Delegates directly to Self::default_limits().

    Validation Steps:
    1. Return shipped positive constants guaranteed within hard ceilings.

    Business Rules Applied:
    - Shipped defaults always satisfy all nine safety bounds.

    Business Impact:
    Ensures deterministic bounded memory and stack safety by default across every workspace.

    Domain Errors:
    None - infallible default constructor returns Self directly.

    Parameters:
    None - takes no explicit arguments.

    Returns:
    Self populated with shipped positive observability safety limits across all nine fields.

    Side Effects:
    Pure stack value initialization performing zero heap allocations or external I/O.

    Pre/Post Conditions:
    - Pre: None required.
    - Post: Every returned limit is strictly positive and within hard ceilings.

    Performance:
    O(1) constant-time stack initialization with zero allocations.

    Thread Safety:
    Pure Copy constructor safely callable concurrently across all threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - returns owned Copy struct.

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
        Self::default_limits()
    }
}

impl TelemetryLimits {
    /*
    Purpose: Constructs the documented shipped default TelemetryLimits budget as a const
    value with positive attribute, key, value, message, span name, nesting depth,
    correlation ID, recording ring, and filter directive limits so static composition-root
    configurations initialize bounded observability settings with zero runtime overhead
    across backend, SDK, and runtime targets.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Initializes all nine fields with shipped positive default constants.

    Validation Steps:
    1. Populate every limit field with compile-time valid positive defaults.

    Business Rules Applied:
    - Every shipped default respects hard domain ceilings.

    Business Impact:
    Prevents unbounded telemetry allocations and recursive span exhaustion by default.

    Domain Errors:
    None - infallible const constructor returns Self directly.

    Parameters:
    None - takes no explicit arguments.

    Returns:
    Self populated with shipped positive observability limits across all nine fields.

    Side Effects:
    Pure const initialization performing zero heap allocations or external side effects.

    Pre/Post Conditions:
    - Pre: None required.
    - Post: Every field holds a valid positive safety limit.

    Performance:
    O(1) compile-time const initialization with zero runtime overhead.

    Thread Safety:
    Pure Copy const constructor safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - returns owned Copy struct.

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
    pub const fn default_limits() -> Self {
        Self {
            max_attributes_per_record: 32,
            max_key_bytes: 64,
            max_value_bytes: 512,
            max_message_bytes: 1024,
            max_span_name_bytes: 128,
            max_span_depth: 32,
            max_correlation_id_bytes: 128,
            max_recorded_events: 1024,
            max_recorded_bytes: 2 * 1024 * 1024,
            max_filter_bytes: 512,
        }
    }

    /*
    Purpose: Returns the validated maximum number of structured attributes retained per
    TelemetryEvent or SpanContext record before overflow attributes are counted rather than
    appended so infrastructure facades and domain builders enforce strict per-record heap
    bounds consistently across backend, SDK, and runtime workspaces.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.max_attributes_per_record.

    Validation Steps:
    1. Return pre-validated positive usize limit directly.

    Business Rules Applied:
    - Bounds per-record structured attribute cardinality strictly.

    Business Impact:
    Prevents unbounded attribute floods from exhausting process memory.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize maximum structured attributes retained per telemetry record.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryLimits receiver.
    - Post: Returned value is strictly positive within safety ceilings.

    Performance:
    O(1) const field read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn max_attributes_per_record(&self) -> usize {
        self.max_attributes_per_record
    }

    /*
    Purpose: Returns the validated maximum ASCII byte length permitted for structured
    telemetry attribute keys enforced prior to heap allocation so oversized untrusted keys
    are rejected deterministically across backend, SDK, and runtime workspaces without
    consuming unbounded memory in structured log sinks.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.max_key_bytes.

    Validation Steps:
    1. Return pre-validated positive usize limit directly.

    Business Rules Applied:
    - Bounds structured attribute key byte length strictly.

    Business Impact:
    Protects structured logging pipelines from oversized key allocations.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize maximum structured attribute key length in bytes.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryLimits receiver.
    - Post: Returned value is strictly positive within safety ceilings.

    Performance:
    O(1) const field read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn max_key_bytes(&self) -> usize {
        self.max_key_bytes
    }

    /*
    Purpose: Returns the validated maximum UTF-8 byte length permitted for sanitized text
    attribute values before char-boundary truncation occurs so single-owner infrastructure
    facades and domain builders bound worst-case per-attribute heap allocation cleanly across
    backend, SDK, and runtime workspaces.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.max_value_bytes.

    Validation Steps:
    1. Return pre-validated positive usize limit directly.

    Business Rules Applied:
    - Bounds structured text attribute payload sizes strictly.

    Business Impact:
    Prevents megabyte text attributes from bloating structured log lines.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize maximum UTF-8 text attribute value length in bytes.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryLimits receiver.
    - Post: Returned value is strictly positive within safety ceilings.

    Performance:
    O(1) const field read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn max_value_bytes(&self) -> usize {
        self.max_value_bytes
    }

    /*
    Purpose: Returns the validated maximum UTF-8 byte length permitted for sanitized
    TelemetryEvent messages before char-boundary truncation occurs so every structured log
    line emitted through TelemetryPort stays strictly bounded across backend, SDK, and
    runtime workspaces without risking unbounded memory growth.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.max_message_bytes.

    Validation Steps:
    1. Return pre-validated positive usize limit directly.

    Business Rules Applied:
    - Bounds structured event message byte length strictly.

    Business Impact:
    Guarantees bounded log-line payloads across all telemetry adapters.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize maximum UTF-8 event message length in bytes.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryLimits receiver.
    - Post: Returned value is strictly positive within safety ceilings.

    Performance:
    O(1) const field read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn max_message_bytes(&self) -> usize {
        self.max_message_bytes
    }

    /*
    Purpose: Returns the validated maximum printable ASCII byte length permitted for
    SpanContext names and TelemetryEvent targets enforced fail-closed prior to allocation so
    observability adapters across backend, SDK, and runtime workspaces preserve bounded,
    injection-safe span and subsystem labels.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.max_span_name_bytes.

    Validation Steps:
    1. Return pre-validated positive usize limit directly.

    Business Rules Applied:
    - Bounds span and event target name length strictly.

    Business Impact:
    Prevents oversized untrusted span identifiers from polluting trace backends.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize maximum printable ASCII span or target name length in bytes.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryLimits receiver.
    - Post: Returned value is strictly positive within safety ceilings.

    Performance:
    O(1) const field read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn max_span_name_bytes(&self) -> usize {
        self.max_span_name_bytes
    }

    /*
    Purpose: Returns the validated maximum active nested span depth permitted per OS thread
    so TracingTelemetry and RecordingTelemetry degrade safely inline once depth reaches cap
    without risking stack overflow or unbounded span-stack growth under deeply recursive call
    graphs across backend, SDK, and runtime workspaces.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.max_span_depth.

    Validation Steps:
    1. Return pre-validated positive usize limit directly.

    Business Rules Applied:
    - Caps thread-local span recursion depth strictly.

    Business Impact:
    Protects constrained worker stacks from span-induced stack exhaustion.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize maximum active nested span levels allowed per OS thread.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryLimits receiver.
    - Post: Returned value is strictly positive within safety ceilings.

    Performance:
    O(1) const field read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn max_span_depth(&self) -> usize {
        self.max_span_depth
    }

    /*
    Purpose: Returns the validated maximum printable non-whitespace ASCII byte length allowed
    for CorrelationId values enforced fail-closed prior to allocation so request and workflow
    correlation headers stay bounded across backend, SDK, and runtime telemetry boundaries.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.max_correlation_id_bytes.

    Validation Steps:
    1. Return pre-validated positive usize limit directly.

    Business Rules Applied:
    - Bounds correlation identifier byte length strictly.

    Business Impact:
    Prevents oversized correlation headers from bloating every log event.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize maximum correlation identifier length in bytes.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryLimits receiver.
    - Post: Returned value is strictly positive within safety ceilings.

    Performance:
    O(1) const field read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn max_correlation_id_bytes(&self) -> usize {
        self.max_correlation_id_bytes
    }

    /*
    Purpose: Returns the validated maximum number of events and entered span names retained
    inside bounded FIFO in-memory recording adapters such as RecordingTelemetry before oldest
    entries are evicted deterministically so long test loops stay bounded across backend,
    SDK, and runtime test harnesses.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.max_recorded_events.

    Validation Steps:
    1. Return pre-validated positive usize limit directly.

    Business Rules Applied:
    - Caps in-memory recording ring buffer capacity strictly.

    Business Impact:
    Guarantees test double memory stays bounded under burst telemetry loops.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize maximum recorded events retained before oldest eviction occurs.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryLimits receiver.
    - Post: Returned value is strictly positive within safety ceilings.

    Performance:
    O(1) const field read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn max_recorded_events(&self) -> usize {
        self.max_recorded_events
    }

    /*
    Purpose: Returns the validated maximum aggregate estimated byte budget retained across
    queued TelemetryEvent records inside RecordingTelemetry ring buffers so long-running or
    large-payload test harnesses enforce deterministic upper memory bounds alongside event
    count caps cleanly across backend, SDK, and runtime workspaces without external crates.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const accessor returning the shipped two-mebibyte aggregate recorder byte budget.

    Validation Steps:
    1. Return the validated positive aggregate byte budget directly.

    Business Rules Applied:
    - Bounds aggregate in-memory recorded event footprint deterministically.

    Business Impact:
    Prevents large multi-attribute test events from exhausting memory in recording test doubles.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize maximum aggregate recorded event byte budget.

    Side Effects:
    Pure read-only accessor with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryLimits receiver.
    - Post: Returned value is strictly positive within safety ceilings.

    Performance:
    O(1) const read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn max_recorded_bytes(&self) -> usize {
        self.max_recorded_bytes
    }

    /*
    Purpose: Updates the maximum aggregate occupied-record byte budget retained across queued
    events and span names inside bounded RecordingTelemetry adapters, rejecting zero or values
    above 16 MiB fail-closed with ObservabilityError::InvalidLimitConfig across backend, SDK,
    and runtime test and diagnostic harnesses.
    This pure zero-dependency setter keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Checks 1 <= value <= 16 MiB and returns updated Copy TelemetryLimits.

    Validation Steps:
    1. Reject zero or values exceeding 16 * 1024 * 1024 with InvalidLimitConfig.

    Business Rules Applied:
    - Enforces strictly positive bounded aggregate recording memory limits.

    Business Impact:
    Allows tests and callers to tighten aggregate recording byte limits deterministically.

    Domain Errors:
    Returns ObservabilityError::InvalidLimitConfig when value is zero or exceeds 16 MiB.

    Parameters:
    - value: Candidate maximum retained occupied-record byte budget.

    Returns:
    Result<Self, ObservabilityError> carrying the updated validated TelemetryLimits.

    Side Effects:
    Pure value update with zero heap allocations or global state mutations.

    Pre/Post Conditions:
    - Pre: Caller supplies candidate positive usize budget.
    - Post: On Ok, returned max_recorded_bytes() equals value.

    Performance:
    O(1) const check with zero allocations.

    Thread Safety:
    Pure Copy value builder safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - consumes and returns owned Copy Self.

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
    pub const fn with_max_recorded_bytes(
        mut self,
        value: usize,
    ) -> Result<Self, ObservabilityError> {
        if value == 0 || value > 16 * 1024 * 1024 {
            return Err(ObservabilityError::InvalidLimitConfig);
        }
        self.max_recorded_bytes = value;
        Ok(self)
    }

    /*
    Purpose: Updates the maximum per-thread nested span depth enforced by live and recording
    TelemetryPort adapters, rejecting zero or values above 256 fail-closed with
    ObservabilityError::InvalidLimitConfig across backend, SDK, and runtime workspaces.
    This pure zero-dependency setter keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Checks 1 <= value <= 256 and returns updated Copy TelemetryLimits.

    Validation Steps:
    1. Reject zero or values exceeding 256 with InvalidLimitConfig.

    Business Rules Applied:
    - Enforces strictly positive bounded span nesting depth caps.

    Business Impact:
    Allows callers and tests to tighten span nesting ceilings deterministically.

    Domain Errors:
    Returns ObservabilityError::InvalidLimitConfig when value is zero or exceeds 256.

    Parameters:
    - value: Candidate maximum per-thread span nesting depth.

    Returns:
    Result<Self, ObservabilityError> carrying the updated validated TelemetryLimits.

    Side Effects:
    Pure value update with zero heap allocations or global state mutations.

    Pre/Post Conditions:
    - Pre: Caller supplies candidate positive usize depth cap.
    - Post: On Ok, returned max_span_depth() equals value.

    Performance:
    O(1) const check with zero allocations.

    Thread Safety:
    Pure Copy value builder safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    None - consumes and returns owned Copy Self.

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
    pub const fn with_max_span_depth(mut self, value: usize) -> Result<Self, ObservabilityError> {
        if value == 0 || value > 256 {
            return Err(ObservabilityError::InvalidLimitConfig);
        }
        self.max_span_depth = value;
        Ok(self)
    }

    /*
    Purpose: Returns the validated maximum printable ASCII byte length allowed for subscriber
    EnvFilter directive strings enforced fail-closed prior to handing any caller-configured
    directive text to tracing-subscriber parsers across backend, SDK, and runtime composition
    roots so pathological or oversized filter expressions never exhaust startup parser
    memory or panic during bootstrap.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.max_filter_bytes.

    Validation Steps:
    1. Return pre-validated positive usize limit directly.

    Business Rules Applied:
    - Bounds subscriber filter directive byte length strictly.

    Business Impact:
    Protects startup subscriber initialization from pathological filter directive strings.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize maximum subscriber filter directive length in bytes.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryLimits receiver.
    - Post: Returned value is strictly positive within safety ceilings.

    Performance:
    O(1) const field read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn max_filter_bytes(&self) -> usize {
        self.max_filter_bytes
    }
}

/*
Purpose: CorrelationId holds a validated immutable printable non-whitespace ASCII request
or workflow correlation identifier attached optionally to TelemetryEvent and SpanContext
records across backend, SDK, and runtime workspaces so structured logs and distributed
traces correlate cleanly across request handlers, background jobs, and service hops without
risking newline or control-character log injection or unbounded string allocations inside
telemetry sinks, keeping the underlying owned String strictly private behind fallible
constructors and read-only slice accessors across every workspace crate, composition root,
and integration test harness without ever leaking unvalidated external header payloads.

Aggregate Boundaries:
Standalone immutable value object embedded optionally inside TelemetryEvent and SpanContext
to propagate validated request and workflow correlation IDs across domain, application, and
infrastructure boundaries without owning persistent storage, mutexes, subscriber state, or
external I/O handles of any kind.

Business Rules:
- Must be non-empty printable non-whitespace ASCII within configured bounds.

Invariants:
- Internal String is strictly validated before storage.

Implements:
Clone, Debug, Eq, and PartialEq.

Fields:
- value (private String): stores the validated bounded printable non-whitespace ASCII
  correlation identifier string exposed strictly read-only through as_str() so no caller
  can bypass byte hygiene or length invariants after construction.

Methods:
- new(&str) -> Result<Self, ObservabilityError> and as_str(&self) -> &str.

Generics:
None - declares no generic type parameters.

Lifetimes:
None - owns its validated String buffer.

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
pub struct CorrelationId {
    value: String,
}

impl CorrelationId {
    /*
    Purpose: Constructs a validated CorrelationId value object verifying that raw is
    non-empty printable non-whitespace ASCII within default byte ceilings before allocating
    the owned String so untrusted headers or control characters are rejected fail-closed at
    request boundaries across backend, SDK, and runtime workspaces.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Checks raw non-empty and printable non-whitespace ASCII before allocating String.

    Validation Steps:
    1. Reject empty strings or non-printable/whitespace ASCII bytes.
    2. Allocate owned String only after validation passes.

    Business Rules Applied:
    - Enforces printable non-whitespace ASCII correlation ID hygiene.

    Business Impact:
    Prevents newline log injection through untrusted correlation headers.

    Domain Errors:
    Returns ObservabilityError::InvalidCorrelationId when raw violates byte or length rules.

    Parameters:
    - raw: Candidate UTF-8 correlation identifier string slice.

    Returns:
    Result<Self, ObservabilityError> holding validated CorrelationId or InvalidCorrelationId.

    Side Effects:
    Allocates bounded String only after all validation checks succeed.

    Pre/Post Conditions:
    - Pre: Caller provides any UTF-8 string slice.
    - Post: Returned CorrelationId is guaranteed printable non-whitespace ASCII.

    Performance:
    O(raw.len()) validation pass with zero allocation on rejection.

    Thread Safety:
    Pure stateless constructor safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Borrows raw only during validation and bounded copy.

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
    pub fn new(raw: &str) -> Result<Self, ObservabilityError> {
        if raw.is_empty() || !raw.bytes().all(|b| (0x21..=0x7E).contains(&b)) {
            return Err(ObservabilityError::InvalidCorrelationId);
        }
        Ok(Self {
            value: raw.to_string(),
        })
    }

    /*
    Purpose: Borrows the validated printable non-whitespace ASCII correlation identifier as a
    read-only string slice without allocating heap memory so tracing facades, recording test
    adapters, and diagnostic formatters forward correlation metadata cleanly across crate
    boundaries with zero runtime overhead.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Returns &self.value directly as a borrowed &str slice.

    Validation Steps:
    1. Return pre-validated immutable string slice directly.

    Business Rules Applied:
    - Exposes correlation identifier read-only preserving construction invariants.

    Business Impact:
    Enables zero-allocation correlation propagation into structured telemetry sinks.

    Domain Errors:
    None - infallible borrow getter returns &str directly.

    Parameters:
    None - borrows only &self.

    Returns:
    &str slice borrowing the validated printable ASCII correlation identifier.

    Side Effects:
    Pure read-only borrow performing zero heap allocations or state mutations.

    Pre/Post Conditions:
    - Pre: Validated CorrelationId receiver.
    - Post: Returned slice is non-empty printable non-whitespace ASCII.

    Performance:
    O(1) constant-time zero-allocation string slice borrow.

    Thread Safety:
    Shared &self getter safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Returned slice borrows &self.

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
    pub fn as_str(&self) -> &str {
        &self.value
    }
}

/*
Purpose: TelemetryAttribute pairs a validated ASCII structured field key with a bounded,
sanitized, or automatically sensitive-redacted AttributeValue inside TelemetryEvent and
SpanContext records across backend, SDK, and runtime workspaces so structured logs stay
protected against key injection, control characters, unbounded text payloads, and accidental
credential or token leaks across every telemetry adapter, keeping both key and value
strictly private behind validated constructors and read-only accessors so no downstream
adapter, facade converter, or test harness can mutate or un-redact sensitive attributes
after domain construction cleanly across all targets.

Aggregate Boundaries:
Immutable value object owned strictly inside TelemetryEvent and SpanContext attribute
vectors across domain, application, and infrastructure layers without managing external
resources, subscriber handles, synchronization locks, or persistent database storage of any
kind.

Business Rules:
- Key is validated ASCII [a-zA-Z0-9._-] and sensitive keys store AttributeValue::Redacted.

Invariants:
- Key and value remain immutable after construction.

Implements:
Clone, Debug, Eq, and PartialEq.

Fields:
- key (private String): validated ASCII structured field key guaranteed safe for all log sinks.
- value (private AttributeValue): bounded, sanitized, or automatically sensitive-redacted
  typed value exposed strictly read-only via value().

Methods:
- key(&self) -> &str and value(&self) -> &AttributeValue.

Generics:
None - declares no generic type parameters.

Lifetimes:
None - owns its validated key and value buffers.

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
pub struct TelemetryAttribute {
    key: String,
    value: AttributeValue,
}

impl TelemetryAttribute {
    /*
    Purpose: Borrows the validated ASCII structured attribute key as a read-only string slice
    without allocating heap memory so tracing bridges, recording test doubles, and facade
    converters inspect structured field names safely across crate boundaries while preserving
    construction-time key hygiene invariants.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Returns &self.key directly as a borrowed &str slice.

    Validation Steps:
    1. Return pre-validated immutable key slice directly.

    Business Rules Applied:
    - Exposes validated attribute key read-only.

    Business Impact:
    Enables zero-allocation field key forwarding to tracing adapters.

    Domain Errors:
    None - infallible borrow getter returns &str directly.

    Parameters:
    None - borrows only &self.

    Returns:
    &str slice borrowing the validated ASCII structured attribute key.

    Side Effects:
    Pure read-only borrow performing zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryAttribute receiver.
    - Post: Returned key is non-empty safe ASCII.

    Performance:
    O(1) constant-time zero-allocation string slice borrow.

    Thread Safety:
    Shared &self getter safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Returned slice borrows &self.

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
    pub fn key(&self) -> &str {
        &self.key
    }

    /*
    Purpose: Borrows an immutable reference to the bounded, sanitized, or automatically
    sensitive-redacted AttributeValue stored in this TelemetryAttribute so infrastructure
    adapters and facade converters forward structured field values safely across workspace
    boundaries with zero extra heap allocation.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Returns &self.value directly as a shared reference.

    Validation Steps:
    1. Return pre-validated immutable AttributeValue reference directly.

    Business Rules Applied:
    - Exposes bounded and redacted attribute value read-only.

    Business Impact:
    Ensures every infrastructure adapter preserves automatic sensitive-key redaction and bounded payload guarantees consistently.

    Domain Errors:
    None - infallible borrow getter returns &AttributeValue directly.

    Parameters:
    None - borrows only &self.

    Returns:
    &AttributeValue borrowing the bounded or redacted attribute payload.

    Side Effects:
    Pure read-only borrow performing zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryAttribute receiver.
    - Post: Returned reference matches construction-time bounded or redacted value.

    Performance:
    O(1) constant-time zero-allocation shared reference borrow.

    Thread Safety:
    Shared &self getter safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Returned reference borrows &self.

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
    pub const fn value(&self) -> &AttributeValue {
        &self.value
    }
}

/*
Purpose: TelemetryEvent encapsulates a validated, bounded structured telemetry log record
carrying severity level, printable ASCII subsystem target, sanitized UTF-8 message, optional
CorrelationId, bounded redacted TelemetryAttribute entries, and exact dropped-attribute
overflow count passed into TelemetryPort::emit across backend, SDK, and runtime workspaces
without exposing third-party tracing event types across domain layer boundaries so every
emitted log record enforces strict memory bounds, injection safety, and automatic secret
redaction consistently before reaching any live tracing subscriber, bounded test ring
buffer, or zero-cost no-op infrastructure sink cleanly.

Aggregate Boundaries:
Immutable value record constructed by domain and application callers and handed by shared
reference into TelemetryPort::emit without owning I/O handles, subscriber state, or
persistent database resources across any workspace layer.

Business Rules:
- Target is validated printable ASCII; attributes remain strictly bounded with overflow counted.

Invariants:
- Validated at construction and read-only through accessor methods.

Implements:
Clone, Debug, Eq, and PartialEq.

Fields:
- level (TelemetryLevel): immutable severity classification of this event.
- target (String): validated printable ASCII subsystem target label.
- message (String): bounded sanitized UTF-8 diagnostic message body.
- correlation_id (Option<CorrelationId>): optional validated request or workflow correlation ID.
- attributes (Vec<TelemetryAttribute>): bounded redacted structured attributes.
- dropped_attributes (usize): exact saturating count of attributes dropped at cap.

Methods:
- new, level, target, message, correlation_id, attributes, and dropped_attributes.

Generics:
None - declares no generic type parameters.

Lifetimes:
None - owns its bounded Strings and attribute Vec.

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
pub struct TelemetryEvent {
    level: TelemetryLevel,
    target: String,
    message: String,
    correlation_id: Option<CorrelationId>,
    attributes: Vec<TelemetryAttribute>,
    dropped_attributes: usize,
}

impl TelemetryEvent {
    /*
    Purpose: Constructs a validated TelemetryEvent verifying that target is non-empty
    printable ASCII before storing level, target, and message so domain and application
    services build clean structured telemetry records without depending on tracing crates
    across backend, SDK, and runtime workspaces.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Validates target is non-empty printable ASCII, then builds owned TelemetryEvent.

    Validation Steps:
    1. Reject empty or non-printable target names fail-closed.
    2. Construct owned TelemetryEvent with empty attributes and zero dropped count.

    Business Rules Applied:
    - Enforces printable ASCII event target hygiene before allocation.

    Business Impact:
    Prevents malformed targets from injecting control sequences into structured logs.

    Domain Errors:
    Returns ObservabilityError::InvalidSpanName when target is empty or contains control bytes.

    Parameters:
    - level: Severity level of the event.
    - target: Logical subsystem target name.
    - message: Event diagnostic message text.

    Returns:
    Result<Self, ObservabilityError> holding the validated TelemetryEvent or InvalidSpanName.

    Side Effects:
    Allocates bounded target and message Strings only after validation succeeds.

    Pre/Post Conditions:
    - Pre: Caller provides target and message slices.
    - Post: Returned event satisfies printable ASCII target invariants.

    Performance:
    O(target.len() + message.len()) single-pass construction.

    Thread Safety:
    Pure stateless constructor safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Borrows target and message only during validation and copy.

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
    pub fn new(
        level: TelemetryLevel,
        target: &str,
        message: &str,
    ) -> Result<Self, ObservabilityError> {
        if target.is_empty() || !target.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
            return Err(ObservabilityError::InvalidSpanName);
        }
        Ok(Self {
            level,
            target: target.to_string(),
            message: message.to_string(),
            correlation_id: None,
            attributes: Vec::new(),
            dropped_attributes: 0,
        })
    }

    /*
    Purpose: Returns the immutable TelemetryLevel severity assigned to this TelemetryEvent
    so live tracing facades, bounded in-memory recording test doubles, and minimum-severity
    filters evaluate event priority deterministically with zero heap allocations across
    backend, SDK, and runtime targets before formatting or cloning any payload fields.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.level.

    Validation Steps:
    1. Return stored Copy TelemetryLevel directly.

    Business Rules Applied:
    - Preserves immutable event severity after construction.

    Business Impact:
    Allows immediate severity short-circuiting on disabled log levels.

    Domain Errors:
    None - infallible const getter returns TelemetryLevel directly.

    Parameters:
    None - borrows only &self.

    Returns:
    TelemetryLevel Copy severity enum assigned to this event.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryEvent receiver.
    - Post: Matches construction-time severity level.

    Performance:
    O(1) const read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn level(&self) -> TelemetryLevel {
        self.level
    }

    /*
    Purpose: Borrows the validated printable ASCII target label of this TelemetryEvent as a
    read-only string slice without allocating heap memory so tracing facades and recording
    adapters attribute emitted events to their originating subsystem reliably across all
    workspace targets.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Returns &self.target directly as a borrowed &str slice.

    Validation Steps:
    1. Return pre-validated immutable target slice directly.

    Business Rules Applied:
    - Exposes validated event target read-only.

    Business Impact:
    Supports clean subsystem attribution in structured logs without extra copies.

    Domain Errors:
    None - infallible borrow getter returns &str directly.

    Parameters:
    None - borrows only &self.

    Returns:
    &str slice borrowing the validated printable ASCII event target name.

    Side Effects:
    Pure read-only borrow performing zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryEvent receiver.
    - Post: Returned target slice is non-empty printable ASCII.

    Performance:
    O(1) constant-time zero-allocation string slice borrow.

    Thread Safety:
    Shared &self getter safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Returned slice borrows &self.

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
    pub fn target(&self) -> &str {
        &self.target
    }

    /*
    Purpose: Borrows the bounded sanitized UTF-8 message body of this TelemetryEvent as a
    read-only string slice without allocating heap memory so tracing facades and recording
    test adapters forward log bodies safely across crate boundaries.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Returns &self.message directly as a borrowed &str slice.

    Validation Steps:
    1. Return stored immutable message slice directly.

    Business Rules Applied:
    - Exposes bounded event message read-only.

    Business Impact:
    Avoids unnecessary string copies while forwarding structured log messages.

    Domain Errors:
    None - infallible borrow getter returns &str directly.

    Parameters:
    None - borrows only &self.

    Returns:
    &str slice borrowing the bounded UTF-8 event message text.

    Side Effects:
    Pure read-only borrow performing zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryEvent receiver.
    - Post: Returned message matches validated construction state.

    Performance:
    O(1) constant-time zero-allocation string slice borrow.

    Thread Safety:
    Shared &self getter safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Returned slice borrows &self.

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
    pub fn message(&self) -> &str {
        &self.message
    }

    /*
    Purpose: Borrows the optional validated CorrelationId attached to this TelemetryEvent
    without cloning or allocating heap memory so live tracing adapters, single-owner facades,
    and deterministic recording snapshots include request and workflow correlation identifiers
    cleanly across layer boundaries with zero extra String copies.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Returns self.correlation_id.as_ref() directly.

    Validation Steps:
    1. Return optional shared reference directly.

    Business Rules Applied:
    - Preserves optional correlation linkage read-only.

    Business Impact:
    Enables end-to-end request correlation across structured log lines.

    Domain Errors:
    None - infallible borrow getter returns Option<&CorrelationId> directly.

    Parameters:
    None - borrows only &self.

    Returns:
    Option<&CorrelationId> referencing the attached CorrelationId when present.

    Side Effects:
    Pure read-only borrow performing zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryEvent receiver.
    - Post: Returns Some only when a validated CorrelationId was attached.

    Performance:
    O(1) constant-time zero-allocation optional reference borrow.

    Thread Safety:
    Shared &self getter safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Returned reference borrows &self.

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
    pub fn correlation_id(&self) -> Option<&CorrelationId> {
        self.correlation_id.as_ref()
    }

    /*
    Purpose: Borrows the bounded slice of validated, sanitized, and sensitive-key-redacted
    TelemetryAttribute entries stored on this TelemetryEvent so single-owner infrastructure
    sinks, tracing bridges, and facade converters iterate and format structured key-value
    fields cleanly across workspace layers without allocating intermediate vectors or
    exposing mutable internal storage.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Returns &self.attributes directly as a borrowed slice.

    Validation Steps:
    1. Return immutable attribute slice directly.

    Business Rules Applied:
    - Exposes strictly bounded redacted attributes read-only.

    Business Impact:
    Allows adapters to iterate structured fields with zero extra copies.

    Domain Errors:
    None - infallible borrow getter returns &[TelemetryAttribute] directly.

    Parameters:
    None - borrows only &self.

    Returns:
    &[TelemetryAttribute] slice of bounded structured attributes on this event.

    Side Effects:
    Pure read-only borrow performing zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryEvent receiver.
    - Post: Slice length obeys configured record attribute caps.

    Performance:
    O(1) constant-time zero-allocation string slice borrow.

    Thread Safety:
    Shared &self getter safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Returned slice borrows &self.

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
    pub fn attributes(&self) -> &[TelemetryAttribute] {
        &self.attributes
    }

    /*
    Purpose: Returns the exact saturating count of excess structured attributes dropped after
    this TelemetryEvent reached its configured attribute ceiling so observability sinks and
    diagnostic assertions surface attribute-cap pressure deterministically across backend,
    SDK, and runtime targets.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.dropped_attributes.

    Validation Steps:
    1. Return stored usize overflow count directly.

    Business Rules Applied:
    - Tracks dropped attribute overflow explicitly rather than silently discarding data.

    Business Impact:
    Gives operators visibility when records exceed structured attribute limits.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize exact count of excess attributes dropped at record capacity.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryEvent receiver.
    - Post: Matches exact saturating overflow count accumulated on this event.

    Performance:
    O(1) const read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn dropped_attributes(&self) -> usize {
        self.dropped_attributes
    }

    /*
    Purpose: Computes a deterministic estimated memory footprint in bytes for this
    TelemetryEvent covering the struct size, target string, sanitized message, optional
    correlation identifier, and retained attribute keys and text values so RecordingTelemetry
    enforces aggregate byte budgets accurately across backend, SDK, and runtime test suites
    without external allocator hooks or third-party dependencies.

    Algorithm:
    Sums size_of::<Self>() plus string lengths of target, message, correlation_id, and attributes using saturating arithmetic.

    Validation Steps:
    1. Sum fixed struct size and borrowed string byte lengths with saturating_add.

    Business Rules Applied:
    - Supplies deterministic aggregate byte accounting for RecordingTelemetry eviction.

    Business Impact:
    Enables RecordingTelemetry to cap retained memory deterministically regardless of payload size.

    Domain Errors:
    None - infallible saturating byte sum.

    Parameters:
    None - borrows only &self.

    Returns:
    usize estimated retained byte footprint of this event.

    Side Effects:
    Pure read-only calculation with zero heap allocations.

    Pre/Post Conditions:
    - Pre: Validated TelemetryEvent receiver.
    - Post: Returned estimate is strictly positive and never overflows usize.

    Performance:
    O(attributes.len()) linear scan with zero allocations.

    Thread Safety:
    Immutable shared &self method safe across all concurrent threads.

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
    pub fn estimated_bytes(&self) -> usize {
        let mut total = std::mem::size_of::<Self>()
            .saturating_add(self.target.len())
            .saturating_add(self.message.len())
            .saturating_add(std::mem::size_of_val(self.attributes.as_slice()));
        if let Some(corr) = &self.correlation_id {
            total = total.saturating_add(corr.as_str().len());
        }
        for attr in &self.attributes {
            total = total.saturating_add(attr.key().len());
            if let AttributeValue::Text(s) = attr.value() {
                total = total.saturating_add(s.len());
            }
        }
        total
    }
}

/*
Purpose: SpanContext describes a validated, bounded telemetry span passed into
TelemetryPort::with_span carrying printable ASCII span name, severity level, optional
CorrelationId, bounded redacted TelemetryAttribute entries, and exact dropped-attribute
overflow count across backend, SDK, and runtime workspaces without exposing third-party
tracing::Span handles or non-Send EnteredSpan guards across domain layer boundaries so
every nested operation carries injection-safe span names, automatic secret redaction, and
bounded metadata across all live tracing subscribers, bounded test recorders, and no-op
infrastructure sinks cleanly across all targets and concurrent execution contexts cleanly.

Aggregate Boundaries:
Immutable descriptor value object constructed by domain or application callers and borrowed
by TelemetryPort::with_span without owning tracing span guards, OS threads, locks, or
persistent storage resources across any workspace layer.

Business Rules:
- Span name is validated printable ASCII; attributes remain strictly bounded with overflow counted.

Invariants:
- Validated at construction and read-only through accessor methods.

Implements:
Clone, Debug, Eq, and PartialEq.

Fields:
- name (String): validated printable ASCII span or operation identifier.
- level (TelemetryLevel): immutable severity classification of this span.
- correlation_id (Option<CorrelationId>): optional validated request or workflow correlation ID.
- attributes (Vec<TelemetryAttribute>): bounded redacted structured span attributes.
- dropped_attributes (usize): exact saturating count of attributes dropped at cap.

Methods:
- new, name, level, correlation_id, attributes, and dropped_attributes.

Generics:
None - declares no generic type parameters.

Lifetimes:
None - owns its bounded name String and attribute Vec.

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
pub struct SpanContext {
    name: String,
    level: TelemetryLevel,
    correlation_id: Option<CorrelationId>,
    attributes: Vec<TelemetryAttribute>,
    dropped_attributes: usize,
}

impl SpanContext {
    /*
    Purpose: Constructs a validated SpanContext verifying that name is non-empty printable
    ASCII before storing level and name so domain and application workflows open scoped
    tracing spans cleanly without coupling to third-party tracing crates across backend, SDK,
    and runtime workspaces.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Validates name is non-empty printable ASCII, then builds owned SpanContext.

    Validation Steps:
    1. Reject empty or non-printable span names fail-closed.
    2. Construct owned SpanContext with empty attributes and zero dropped count.

    Business Rules Applied:
    - Enforces printable ASCII span name hygiene before allocation.

    Business Impact:
    Prevents malformed span names from injecting control sequences into trace output.

    Domain Errors:
    Returns ObservabilityError::InvalidSpanName when name is empty or contains control bytes.

    Parameters:
    - level: Severity level of the span.
    - name: Logical operation or span name.

    Returns:
    Result<Self, ObservabilityError> holding the validated SpanContext or InvalidSpanName.

    Side Effects:
    Allocates bounded name String only after validation succeeds.

    Pre/Post Conditions:
    - Pre: Caller provides span name slice.
    - Post: Returned SpanContext satisfies printable ASCII name invariants.

    Performance:
    O(name.len()) single-pass validation and allocation.

    Thread Safety:
    Pure stateless constructor safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Borrows name only during validation and copy.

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
    pub fn new(level: TelemetryLevel, name: &str) -> Result<Self, ObservabilityError> {
        if name.is_empty() || !name.bytes().all(|b| (0x20..=0x7E).contains(&b)) {
            return Err(ObservabilityError::InvalidSpanName);
        }
        Ok(Self {
            name: name.to_string(),
            level,
            correlation_id: None,
            attributes: Vec::new(),
            dropped_attributes: 0,
        })
    }

    /*
    Purpose: Borrows the validated printable ASCII span name of this SpanContext as a
    read-only string slice without allocating heap memory so tracing facades and recording
    adapters open and record spans cleanly across crate boundaries.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Returns &self.name directly as a borrowed &str slice.

    Validation Steps:
    1. Return pre-validated immutable span name slice directly.

    Business Rules Applied:
    - Exposes validated span name read-only.

    Business Impact:
    Enables zero-allocation span name inspection in adapters and tests.

    Domain Errors:
    None - infallible borrow getter returns &str directly.

    Parameters:
    None - borrows only &self.

    Returns:
    &str slice borrowing the validated printable ASCII span name.

    Side Effects:
    Pure read-only borrow performing zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated SpanContext receiver.
    - Post: Returned span name is non-empty printable ASCII.

    Performance:
    O(1) constant-time zero-allocation string slice borrow.

    Thread Safety:
    Shared &self getter safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Returned slice borrows &self.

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
    pub fn name(&self) -> &str {
        &self.name
    }

    /*
    Purpose: Returns the immutable TelemetryLevel severity assigned to this SpanContext so
    tracing facades, recording test doubles, and severity filters decide whether to enter
    this span deterministically with zero allocations across backend, SDK, and runtime targets.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.level.

    Validation Steps:
    1. Return stored Copy TelemetryLevel directly.

    Business Rules Applied:
    - Preserves immutable span severity after construction.

    Business Impact:
    Allows immediate inline bypass when span severity is filtered out.

    Domain Errors:
    None - infallible const getter returns TelemetryLevel directly.

    Parameters:
    None - borrows only &self.

    Returns:
    TelemetryLevel Copy severity enum assigned to this span.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated SpanContext receiver.
    - Post: Matches construction-time severity level.

    Performance:
    O(1) const read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn level(&self) -> TelemetryLevel {
        self.level
    }

    /*
    Purpose: Borrows the optional validated CorrelationId attached to this SpanContext
    without cloning or allocating heap memory so live tracing adapters, single-owner facades,
    and deterministic recording snapshots carry request and workflow correlation identifiers
    cleanly across nested span scopes with zero extra String copies.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Returns self.correlation_id.as_ref() directly.

    Validation Steps:
    1. Return optional shared reference directly.

    Business Rules Applied:
    - Preserves optional correlation linkage read-only.

    Business Impact:
    Enables end-to-end trace correlation across nested service operations.

    Domain Errors:
    None - infallible borrow getter returns Option<&CorrelationId> directly.

    Parameters:
    None - borrows only &self.

    Returns:
    Option<&CorrelationId> referencing the attached CorrelationId when present.

    Side Effects:
    Pure read-only borrow performing zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated SpanContext receiver.
    - Post: Returns Some only when a validated CorrelationId was attached.

    Performance:
    O(1) constant-time zero-allocation optional reference borrow.

    Thread Safety:
    Shared &self getter safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Returned reference borrows &self.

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
    pub fn correlation_id(&self) -> Option<&CorrelationId> {
        self.correlation_id.as_ref()
    }

    /*
    Purpose: Borrows the bounded slice of validated, sanitized, and sensitive-key-redacted
    TelemetryAttribute entries stored on this SpanContext so single-owner infrastructure
    adapters, tracing bridges, and facade converters attach structured span fields cleanly
    across workspace layers without allocating intermediate vectors or exposing mutable
    internal storage.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Returns &self.attributes directly as a borrowed slice.

    Validation Steps:
    1. Return immutable attribute slice directly.

    Business Rules Applied:
    - Exposes strictly bounded redacted span attributes read-only.

    Business Impact:
    Allows adapters to serialize span attributes with zero extra copies.

    Domain Errors:
    None - infallible borrow getter returns &[TelemetryAttribute] directly.

    Parameters:
    None - borrows only &self.

    Returns:
    &[TelemetryAttribute] slice of bounded structured attributes on this span.

    Side Effects:
    Pure read-only borrow performing zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated SpanContext receiver.
    - Post: Slice length obeys configured record attribute caps.

    Performance:
    O(1) constant-time zero-allocation string slice borrow.

    Thread Safety:
    Shared &self getter safe across all concurrent threads.

    Generics:
    None - declares no generic type parameters.

    Lifetimes:
    Returned slice borrows &self.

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
    pub fn attributes(&self) -> &[TelemetryAttribute] {
        &self.attributes
    }

    /*
    Purpose: Returns the exact saturating count of excess structured attributes dropped after
    this SpanContext reached its configured attribute ceiling so observability adapters and
    diagnostic tests detect span attribute budget overflow deterministically across backend,
    SDK, and runtime targets.
    This pure zero-dependency accessor keeps domain validation invariants, bounded memory safety, and Hexagonal decoupling intact across every backend, SDK, and runtime crate.

    Algorithm:
    Direct const field read returning self.dropped_attributes.

    Validation Steps:
    1. Return stored usize overflow count directly.

    Business Rules Applied:
    - Tracks dropped span attribute overflow explicitly rather than silently dropping data.

    Business Impact:
    Gives operators visibility when spans exceed structured attribute limits.

    Domain Errors:
    None - infallible const getter returns usize directly.

    Parameters:
    None - borrows only &self.

    Returns:
    usize exact count of excess attributes dropped at span record capacity.

    Side Effects:
    Pure read-only field access with zero heap allocations or mutations.

    Pre/Post Conditions:
    - Pre: Validated SpanContext receiver.
    - Post: Matches exact saturating overflow count accumulated on this span.

    Performance:
    O(1) const read with zero allocations.

    Thread Safety:
    Pure Copy getter safe across all concurrent threads.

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
    pub const fn dropped_attributes(&self) -> usize {
        self.dropped_attributes
    }
}
"#;

    let domain_telemetry_port = r#"//! Purpose: Defines Hachi's inward Hexagonal TelemetryPort trait with zero external crates.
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

use crate::{SpanContext, TelemetryEvent, TelemetryLevel};

/*
Description: TelemetryPort is Hachi's canonical inward Hexagonal domain observability trait
through which domain services and application handlers query active severity interest, emit
validated bounded TelemetryEvent records, and execute synchronous business operations inside
depth-bounded correlated spans without importing tracing or tracing-subscriber directly,
preserving strict dependency purity and enabling deterministic test doubles across backend,
SDK, and runtime workspaces cleanly.

Purpose: Defines the object-safe, thread-safe inward observability boundary implemented by
single-owner infrastructure adapters (TracingTelemetry, RecordingTelemetry, and NoopTelemetry)
across backend, SDK, and runtime workspaces with zero external crate dependencies.

Persistence Rules:
TelemetryPort performs strictly non-transactional, best-effort structured observability
reporting and never writes to business databases, mutates persistent domain aggregates, or
participates in transactional rollback boundaries. Implementations must bound memory and
stack depth deterministically using TelemetryLimits without blocking business workflows or
corrupting persistent application state on subscriber saturation or depth overflow.

Persistence Impact:
Zero persistent storage mutation; telemetry output flows strictly to process log sinks or
bounded in-memory ring buffers for diagnostics and automated testing.

Persistence Errors:
None - TelemetryPort methods are infallible best-effort reporting calls that degrade cleanly
under depth or buffer caps without returning storage errors.

Persistence Standards:
Follows Hachi Hexagonal single-owner observability isolation keeping tracing crates strictly
confined to owning infrastructure adapters.

Contract Guarantees:
- Object-safe Send + Sync trait callable concurrently through &dyn TelemetryPort or Arc<dyn TelemetryPort>.
- Synchronous closure-scoped with_span guarantees exact execution of caller work and panic-safe span cleanup.
- Best-effort emit and with_span degrade cleanly under depth or buffer caps without panicking.

Implementation Responsibilities:
- Single-owner infrastructure adapters isolate all tracing and tracing-subscriber imports internally.
- Enforce per-thread max_span_depth restoration via RAII guards on both normal exit and panic unwind.
- Short-circuit disabled severity levels before allocating formatted attribute summaries.

Usage Context:
Injected into domain services and application command handlers across backend, SDK, and
runtime workspaces with TracingTelemetry wired at production composition roots and
RecordingTelemetry or NoopTelemetry wired in tests and benchmarks.

Methods:
- is_enabled(&self, TelemetryLevel) -> bool: reports whether severity is active.
- emit(&self, &TelemetryEvent): emits one validated bounded structured event.
- with_span(&self, &SpanContext, &mut dyn FnMut()): runs action synchronously inside span.

Generics:
None - TelemetryPort declares no generic type parameters so &dyn TelemetryPort stays object-safe.

Lifetimes:
None - methods borrow receiver, event, span, and closure references transiently.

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
pub trait TelemetryPort: Send + Sync {
    /*
    Description: Queries whether the concrete telemetry adapter currently accepts structured
    events or spans at the requested TelemetryLevel severity so domain and application callers
    avoid allocating messages and attributes whenever verbose severity levels are filtered out
    by the active subscriber or test double configuration.

    Purpose: Reports whether structured telemetry records at level will be processed by this
    adapter so callers skip constructing unused diagnostic payloads on filtered severity levels.

    Algorithm:
    Concrete infrastructure adapters inspect the active process or thread-local tracing filter
    or compare level directly against a configured min_level severity threshold in O(1) time
    without allocating heap memory or mutating shared state.

    Persistence Rules:
    Read-only in-memory severity interest evaluation performing zero database reads, writes,
    or transactional state mutations across any persistence store, ensuring observability
    checks never interfere with business repository transactions or lock acquisition order
    under concurrent request workloads across backend, SDK, and runtime workspaces.

    Persistence Impact:
    Zero persistent storage or business database impact; operates strictly on in-memory
    subscriber filter metadata or local threshold fields without opening handles, taking
    repository locks, or performing disk or network I/O.

    Persistence Errors:
    None - infallible read-only interest query returning bool directly without storage errors.

    Persistence Standards:
    Pure non-persistent observability boundary keeping telemetry decoupled from storage layers.

    Validation Steps:
    1. Evaluate severity interest strictly via read-only subscriber or configured min_level threshold checks.
    2. Return immediately without mutating adapter state, cloning strings, or allocating heap memory.

    Parameters:
    - level: Ordered local domain TelemetryLevel severity requested by the caller before constructing an event, sanitizing messages, or opening a scoped telemetry span across any workspace layer.

    Returns:
    Returns true when the concrete adapter or active tracing subscriber will process telemetry
    records at level, and false when callers may skip payload construction immediately.

    Pre-conditions:
    - The concrete TelemetryPort implementation has been initialized cleanly by the composition
      root or test harness and remains valid for concurrent shared reads through &self.

    Post-conditions:
    - Returns a deterministic boolean interest answer matching the active tracing filter or
      configured minimum severity without mutating adapter state, acquiring exclusive locks,
      or performing I/O.

    Side Effects:
    Read-only severity interest check performing zero heap allocations or persistent mutations.

    Performance:
    O(1) constant-time interest check with zero heap allocations.

    Thread Safety:
    Safe for concurrent calls across multiple threads via the trait's Send + Sync supertraits.

    Generics:
    None - declares no generic type parameters.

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
    fn is_enabled(&self, level: TelemetryLevel) -> bool;

    /*
    Description: Dispatches one validated, control-character-sanitized, and sensitive-redacted
    TelemetryEvent through the concrete infrastructure adapter (live tracing subscriber,
    bounded in-memory FIFO test recorder, or zero-cost no-op sink) without blocking domain
    invariants, mutating persistent aggregates, or leaking third-party tracing types into
    domain and application caller crates across backend, SDK, and runtime workspaces.

    Purpose: Emits a single validated bounded structured TelemetryEvent through the configured
    infrastructure sink while preserving redaction, correlation IDs, and memory bounds.

    Algorithm:
    Concrete adapters short-circuit immediately when is_enabled returns false, otherwise
    forward or retain bounded validated event fields while enforcing configured attribute,
    message, and ring-buffer capacity limits deterministically without panicking.

    Persistence Rules:
    Non-transactional best-effort telemetry dispatch that never writes to business databases,
    participates in repository rollbacks, or blocks domain persistence commits; sink saturation
    or ring-buffer eviction degrades cleanly inside the observability adapter without mutating
    persistent domain aggregates or surfacing storage errors to application callers.

    Persistence Impact:
    Zero business storage or database impact; structured telemetry writes flow solely to the
    configured process log sink or bounded in-memory FIFO recording ring buffer without
    touching persistent domain aggregates.

    Persistence Errors:
    None - infallible best-effort event emission never returns persistence errors.

    Persistence Standards:
    Strict Hexagonal observability boundary isolating telemetry sinks from persistence layers.

    Validation Steps:
    1. Check active severity interest via is_enabled before formatting attributes or copying strings.
    2. Enforce configured adapter buffer, field-summary, and FIFO ring capacity limits cleanly without panicking.

    Parameters:
    - event: Borrowed validated local domain TelemetryEvent carrying severity, printable ASCII target, sanitized message, optional correlation ID, redacted attributes, and dropped-attribute overflow count.

    Returns:
    None - returns unit () unconditionally after dispatching, recording, or filtering the supplied
    validated TelemetryEvent without surfacing best-effort sink saturation as domain errors.

    Pre-conditions:
    - Caller supplies a borrowed TelemetryEvent constructed through validated domain builders
      enforcing printable ASCII target hygiene, UTF-8 message bounds, and sensitive-key redaction.

    Post-conditions:
    - Event has been dispatched to the active tracing subscriber, appended to the bounded
      recording ring with oldest-first eviction, or dropped cleanly with zero allocations if disabled.

    Side Effects:
    Writes one bounded structured record to the active telemetry sink or recording ring buffer.

    Performance:
    O(1) when disabled; bounded strictly by TelemetryLimits attribute and message byte ceilings.

    Thread Safety:
    Safe for concurrent calls across multiple threads via the trait's Send + Sync supertraits.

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
    fn emit(&self, event: &TelemetryEvent);

    /*
    Description: Executes the caller-supplied synchronous closure exactly once inside a
    depth-bounded telemetry span described by span while guaranteeing panic-safe restoration
    of thread-local span depth and tracing dispatcher context upon return or unwind, without
    ever exposing non-Send EnteredSpan guards across trait boundaries.

    Purpose: Runs action synchronously within a bounded correlated span scope so nested
    telemetry events inherit span context cleanly while enforcing max_span_depth safety caps.

    Algorithm:
    Concrete adapters execute action inline when disabled or once thread-local depth reaches
    max_span_depth, otherwise install an RAII depth guard, enter a thread-scoped span with
    bounded redacted metadata, invoke action once, and restore depth unconditionally on exit.

    Persistence Rules:
    Non-transactional synchronous span scoping that never opens database transactions, holds
    persistent locks, or alters domain persistence state; hitting max_span_depth executes the
    caller closure inline cleanly so observability depth caps never abort or roll back
    business workflows or repository operations across backend, SDK, and runtime services.

    Persistence Impact:
    Zero business storage or database impact; manages strictly transient thread-local span
    scoping context and bounded in-memory ring records without touching persistent domain
    aggregates or transactional handles.

    Persistence Errors:
    None - infallible best-effort span scoping propagates only panics from the caller closure.

    Persistence Standards:
    Synchronous closure-scoped span boundary preventing non-Send guard leakage across layers.

    Validation Steps:
    1. Check severity interest and thread-local span depth before entering a new span.
    2. Restore span depth unconditionally via RAII drop on normal exit or panic unwind.

    Parameters:
    - span: Borrowed validated SpanContext describing span severity, name, correlation ID, and redacted attributes.
    - action: Synchronous closure executed once inside the bounded span scope.

    Returns:
    None - returns unit () unconditionally after executing action exactly once either inside the
    entered bounded span or inline when disabled or at max_span_depth.

    Pre-conditions:
    - Caller supplies a validated SpanContext constructed through domain builders alongside a
      synchronous FnMut closure ready to execute once inside the bounded span scope.

    Post-conditions:
    - Caller action executed exactly once and active thread-local span nesting depth plus any
      entered tracing span context are restored identically on normal return or panic unwind.

    Side Effects:
    Temporarily activates a thread-scoped span while running caller action once.

    Performance:
    Zero allocations when disabled; bounded strictly by max_span_depth and field format caps.

    Thread Safety:
    Safe for concurrent calls across multiple threads; active span guards stay thread-local.

    Generics:
    None - uses &mut dyn FnMut() to preserve object safety for &dyn TelemetryPort.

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
    fn with_span(&self, span: &SpanContext, action: &mut dyn FnMut());
}
"#;

    let upstream_lib = r#"
pub const MAX_ALLOWED_FILTER_BYTES: usize = 4_096;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub enum TelemetryLevel { Trace, Debug, #[default] Info, Warn, Error }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TelemetryFormat {
    #[default]
    Compact,
    Full,
    #[cfg(feature = "json")]
    Json,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservabilityError {
    InvalidSpanName, InvalidAttributeKey, InvalidCorrelationId, InvalidLimitConfig,
    InvalidFilterDirective, SubscriberAlreadyInitialized, SubscriberInitFailed,
    UnsupportedConfiguration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BorrowedAttributeValue<'a> {
    Text(&'a str),
    Int(i64),
    Uint(u64),
    Bool(bool),
    Redacted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BorrowedAttribute<'a> {
    pub key: &'a str,
    pub value: BorrowedAttributeValue<'a>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TelemetryLimits {
    max_span_depth: usize,
}
impl TelemetryLimits {
    pub const fn default_limits() -> Self { Self { max_span_depth: 32 } }
    pub const fn with_max_attributes_per_record(self, _: usize) -> Result<Self, ObservabilityError> { Ok(self) }
    pub const fn with_max_key_bytes(self, _: usize) -> Result<Self, ObservabilityError> { Ok(self) }
    pub const fn with_max_value_bytes(self, _: usize) -> Result<Self, ObservabilityError> { Ok(self) }
    pub const fn with_max_message_bytes(self, _: usize) -> Result<Self, ObservabilityError> { Ok(self) }
    pub const fn with_max_span_name_bytes(self, _: usize) -> Result<Self, ObservabilityError> { Ok(self) }
    pub const fn with_max_span_depth(mut self, v: usize) -> Result<Self, ObservabilityError> { self.max_span_depth = v; Ok(self) }
    pub const fn with_max_correlation_id_bytes(self, _: usize) -> Result<Self, ObservabilityError> { Ok(self) }
    pub const fn with_max_recorded_events(self, _: usize) -> Result<Self, ObservabilityError> { Ok(self) }
    pub const fn with_max_recorded_bytes(self, _: usize) -> Result<Self, ObservabilityError> { Ok(self) }
    pub const fn with_max_filter_bytes(self, _: usize) -> Result<Self, ObservabilityError> { Ok(self) }
}

pub trait TelemetryPort: Send + Sync {
    fn is_enabled(&self, level: TelemetryLevel) -> bool;
}

std::thread_local! {
    static FIXTURE_DEPTH: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FIXTURE_CAPTURED: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

#[derive(Debug)]
pub struct TracingTelemetry {
    max_span_depth: usize,
    dropped_spans: std::sync::atomic::AtomicUsize,
}
impl Default for TracingTelemetry {
    fn default() -> Self { Self::new() }
}
impl TracingTelemetry {
    pub const fn new() -> Self {
        Self { max_span_depth: 32, dropped_spans: std::sync::atomic::AtomicUsize::new(0) }
    }
    pub const fn with_limits(limits: TelemetryLimits) -> Self {
        Self { max_span_depth: limits.max_span_depth, dropped_spans: std::sync::atomic::AtomicUsize::new(0) }
    }
    pub fn dropped_spans_count(&self) -> usize {
        self.dropped_spans.load(std::sync::atomic::Ordering::Relaxed)
    }
    pub fn emit_borrowed<'a, I>(&self, _: TelemetryLevel, target: &str, _: Option<&str>, msg: &str, attrs: I, dropped_attributes: usize)
    where
        I: IntoIterator<Item = BorrowedAttribute<'a>>,
    {
        let count = attrs.into_iter().count();
        FIXTURE_CAPTURED.with(|buf| {
            use std::fmt::Write;
            let _ = writeln!(buf.borrow_mut(), "event target={target} msg={msg} attrs={count} dropped_attributes={dropped_attributes}");
        });
    }
    pub fn with_span_borrowed<'a, FAttrs, I>(&self, _: TelemetryLevel, name: &str, _: Option<&str>, dropped_attributes: usize, build_attrs: FAttrs, action: &mut dyn FnMut())
    where
        FAttrs: FnOnce() -> I,
        I: IntoIterator<Item = BorrowedAttribute<'a>>,
    {
        let current = FIXTURE_DEPTH.with(std::cell::Cell::get);
        if current >= self.max_span_depth {
            self.dropped_spans.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            action();
            return;
        }
        FIXTURE_DEPTH.with(|d| d.set(current + 1));
        let count = build_attrs().into_iter().count();
        FIXTURE_CAPTURED.with(|buf| {
            use std::fmt::Write;
            let _ = writeln!(buf.borrow_mut(), "span name={name} attrs={count} dropped_attributes={dropped_attributes}");
        });
        action();
        FIXTURE_DEPTH.with(|d| d.set(current));
    }
}
impl TelemetryPort for TracingTelemetry {
    fn is_enabled(&self, _: TelemetryLevel) -> bool { true }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct NoopTelemetry;
impl NoopTelemetry {
    pub const fn new() -> Self { Self }
}
impl TelemetryPort for NoopTelemetry {
    fn is_enabled(&self, _: TelemetryLevel) -> bool { false }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SubscriberOptions {
    format: TelemetryFormat,
}
impl SubscriberOptions {
    pub const fn new() -> Self { Self { format: TelemetryFormat::Compact } }
    pub const fn with_default_level(self, _: TelemetryLevel) -> Self { self }
    pub fn with_filter_directive(self, _: &str) -> Self { self }
    pub const fn with_format(mut self, format: TelemetryFormat) -> Self { self.format = format; self }
    pub const fn with_ansi(self, _: bool) -> Self { self }
    pub const fn with_target(self, _: bool) -> Self { self }
    pub const fn with_thread_ids(self, _: bool) -> Self { self }
    pub const fn with_limits(self, _: TelemetryLimits) -> Self { self }
}

pub fn init_global_tracing(_: &SubscriberOptions) -> Result<(), ObservabilityError> { Ok(()) }
pub fn with_captured_tracing<F: FnOnce()>(opts: &SubscriberOptions, action: F) -> Result<String, ObservabilityError> {
    FIXTURE_CAPTURED.with(|buf| buf.borrow_mut().clear());
    action();
    let tag = match opts.format {
        TelemetryFormat::Compact => "compact",
        TelemetryFormat::Full => "full",
        #[cfg(feature = "json")]
        TelemetryFormat::Json => "{\"format\":\"json\"}",
    };
    let body = FIXTURE_CAPTURED.with(|buf| buf.borrow().clone());
    Ok(format!("{tag}\n{body}"))
}
"#;

    let dist_files: Vec<(&str, &str)> = vec![
        ("NOTICE", "hachi-observability\nCopyright 2026 Rusty\n"),
        (
            "runtime/Cargo.toml",
            "[package]\nname = \"hachi-observability\"\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n\n[features]\ndefault = []\njson = []\n\n[dependencies]\n",
        ),
        ("runtime/src/lib.rs", upstream_lib),
        ("runtime/crates/observability/domain/src/lib.rs", domain_lib),
        (
            "runtime/crates/observability/domain/src/errors/mod.rs",
            domain_errors_mod,
        ),
        (
            "runtime/crates/observability/domain/src/errors/observability_error.rs",
            domain_errors_file,
        ),
        (
            "runtime/crates/observability/domain/src/models/mod.rs",
            domain_models_mod,
        ),
        (
            "runtime/crates/observability/domain/src/models/telemetry_models.rs",
            domain_models_file,
        ),
        (
            "runtime/crates/observability/domain/src/interfaces/mod.rs",
            domain_interfaces_mod,
        ),
        (
            "runtime/crates/observability/domain/src/interfaces/telemetry_port.rs",
            domain_telemetry_port,
        ),
    ];

    let mut dist_digests = Vec::new();
    for (rel, content) in &dist_files {
        write_file(&dist_repo.join(rel), content);
        dist_digests.push(((*rel).to_string(), sha256_hex(content.as_bytes())));
    }
    dist_digests.sort_by(|a, b| a.0.cmp(&b.0));
    let dist_tree = canonical_manifest_sha(&dist_digests);
    run_git(dist_repo, &["add", "."]);
    run_git(dist_repo, &["commit", "-q", "-m", "feat: clean export"]);
    let rev = run_git(dist_repo, &["rev-parse", "HEAD"]);

    let tpl_src = stack_root().join("catalog/templates/rust-observability");
    let tpl_dest = ext_cat.join("templates/rust-observability");
    fs::create_dir_all(&tpl_dest).unwrap();
    let mut tpl_digests = Vec::new();
    let mut tpl_names: Vec<String> = fs::read_dir(&tpl_src)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    tpl_names.sort();
    for name in tpl_names {
        let bytes = fs::read(tpl_src.join(&name)).unwrap();
        fs::write(tpl_dest.join(&name), &bytes).unwrap();
        tpl_digests.push((name, sha256_hex(&bytes)));
    }
    let tpl_tree = canonical_manifest_sha(&tpl_digests);

    let mut manifest = format!(
        r#"schema_version = 1
id = "rust-observability"
version = "0.1.0"
title = "Hexagonal Structured Telemetry & Single-Owner Tracing Adapter"
summary = "Pure zero-dep TelemetryPort and single-owner tracing/tracing-subscriber facade with opt-in json."
category = "observability"
capability = "observability"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "tracing"
targets = ["rust-backend", "rust-sdk", "rust-runtime"]
msrv = "1.89"
license = "Apache-2.0"
availability = "installable"
features = ["structured-tracing", "sensitive-redaction", "bounded-recording", "json"]
tags = ["observability", "logging", "tracing", "telemetry", "span", "correlation", "redaction", "json"]
requires_blocks = []
wraps_external = ["tracing", "tracing-subscriber"]
incompatible_external_owners = ["tracing", "tracing-subscriber"]
supported_modes = ["reference"]
default_mode = "reference"
reuse_kernel_port = false

[target_slots]
rust-backend = "observability"
rust-runtime = "observability"
rust-sdk = "observability"

[provenance]
repo = "file://{repo}"
subdir = "."
tag = "v0.1.0"
rev = "{rev}"
distribution_tree_sha256 = "{dist_tree}"
templates_dir = "templates/rust-observability"
templates_tree_sha256 = "{tpl_tree}"
notice_path = "NOTICE"
update_policy = "pinned"

[reference]
package_name = "hachi-observability"
package_version = "0.1.0"
default_features = false
optional_features = ["json"]

[reference.target_gated_features]

[[reference.facade_files]]
source = "ref_lib.rs"
dest = "src/lib.rs"

[[reference.facade_files]]
source = "ref_adapters_mod.rs"
dest = "src/adapters/mod.rs"

[[reference.facade_files]]
source = "ref_facade.rs"
dest = "src/adapters/facade.rs"

[[port_copy_files]]
source = "runtime/crates/observability/domain/src/lib.rs"
dest = "src/lib.rs"

[[port_copy_files]]
source = "runtime/crates/observability/domain/src/errors/mod.rs"
dest = "src/errors/mod.rs"

[[port_copy_files]]
source = "runtime/crates/observability/domain/src/errors/observability_error.rs"
dest = "src/errors/observability_error.rs"

[[port_copy_files]]
source = "runtime/crates/observability/domain/src/models/mod.rs"
dest = "src/models/mod.rs"

[[port_copy_files]]
source = "runtime/crates/observability/domain/src/models/telemetry_models.rs"
dest = "src/models/telemetry_models.rs"

[[port_copy_files]]
source = "runtime/crates/observability/domain/src/interfaces/mod.rs"
dest = "src/interfaces/mod.rs"

[[port_copy_files]]
source = "runtime/crates/observability/domain/src/interfaces/telemetry_port.rs"
dest = "src/interfaces/telemetry_port.rs"
"#,
        repo = dist_repo.display()
    );
    for (p, h) in &tpl_digests {
        manifest.push_str(&format!(
            "\n[[template_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
        ));
    }
    for (p, h) in &dist_digests {
        manifest.push_str(&format!(
            "\n[[distribution_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
        ));
    }
    write_file(&ext_cat.join("blocks/rust-observability.toml"), &manifest);
    rev
}

#[test]
fn rust_observability_all_targets_default_json_and_tracing_owner_conflict() {
    let tmp = TempDir::new("observability-all-targets");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);

    // 1. Verify ALL 3 advertised targets pass strict audit=0, boundaries, module-files,
    //    blocks verify, and offline cargo test (both default AND additive `--feature json`)!
    for (target, ws) in [
        ("rust-runtime", "runtime"),
        ("rust-sdk", "sdk"),
        ("rust-backend", "backend"),
    ] {
        let consumer = tmp.path().join(format!("obs-{target}"));
        init_consumer_repo(&consumer, &["_cross_target", target]);
        write_file(
            &consumer.join(format!("{ws}/Cargo.toml")),
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n",
        );

        // Unsupported `--mode copy` and undeclared `--feature bogus` MUST fail cleanly!
        if target == "rust-runtime" {
            let (ok_c, _, err_c) = run_hachi(
                &consumer,
                &[
                    "blocks",
                    "install",
                    "rust-observability",
                    "--target",
                    target,
                    "--mode",
                    "copy",
                    "--extra-catalog",
                    &ext_cat.display().to_string(),
                    "--cache-dir",
                    &dist_repo.display().to_string(),
                ],
            );
            assert!(!ok_c, "rust-observability copy mode must be rejected");
            assert!(err_c.contains("does not support mode"), "{err_c}");

            let (ok_bf, _, err_bf) = run_hachi(
                &consumer,
                &[
                    "blocks",
                    "install",
                    "rust-observability",
                    "--target",
                    target,
                    "--mode",
                    "reference",
                    "--feature",
                    "bogus",
                    "--extra-catalog",
                    &ext_cat.display().to_string(),
                    "--cache-dir",
                    &dist_repo.display().to_string(),
                ],
            );
            assert!(!ok_bf, "undeclared feature must be rejected");
            assert!(
                err_bf.contains("does not declare optional feature"),
                "{err_bf}"
            );
        }

        // First install default (no `json` feature).
        let (ok, out, err) = run_hachi(
            &consumer,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                target,
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok, "{target} default install failed:\n{out}\n{err}");

        let cargo_out = Command::new("cargo")
            .current_dir(consumer.join(ws))
            .args(["test", "--workspace"])
            .output()
            .expect("cargo test obs default");
        assert!(
            cargo_out.status.success(),
            "{target} default cargo test failed:\n{}\n{}",
            String::from_utf8_lossy(&cargo_out.stdout),
            String::from_utf8_lossy(&cargo_out.stderr)
        );

        // Now additively enable `--feature json` strictly on the owning edge!
        let (ok_j, out_j, err_j) = run_hachi(
            &consumer,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                target,
                "--mode",
                "reference",
                "--feature",
                "json",
                "--approve",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok_j, "{target} json install failed:\n{out_j}\n{err_j}");

        let ws_cargo_after = fs::read_to_string(consumer.join(format!("{ws}/Cargo.toml"))).unwrap();
        assert!(
            ws_cargo_after.contains("default-features = false"),
            "workspace dependency must remain default-features = false:\n{ws_cargo_after}"
        );
        let owner_cargo = fs::read_to_string(consumer.join(format!(
            "{ws}/crates/shared/observability/infrastructure/Cargo.toml"
        )))
        .unwrap();
        assert!(
            owner_cargo.contains("\"json\""),
            "json feature must be enabled on owning crate edge:\n{owner_cargo}"
        );

        let cargo_j = Command::new("cargo")
            .current_dir(consumer.join(ws))
            .args(["test", "--workspace"])
            .output()
            .expect("cargo test obs json");
        assert!(
            cargo_j.status.success(),
            "{target} json cargo test failed:\n{}\n{}",
            String::from_utf8_lossy(&cargo_j.stdout),
            String::from_utf8_lossy(&cargo_j.stderr)
        );

        git_track_all(&consumer);
        let (ok_b, out_b, err_b) = run_hachi(&consumer, &["boundaries"]);
        assert!(ok_b, "{target} boundaries failed:\n{out_b}\n{err_b}");
        let (ok_m, out_m, err_m) = run_hachi(&consumer, &["module-files"]);
        assert!(ok_m, "{target} module-files failed:\n{out_m}\n{err_m}");

        let (ok_v, out_v, err_v) = run_hachi(
            &consumer,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(ok_v, "{target} verify failed:\n{out_v}\n{err_v}");
        let vv: Value = serde_json::from_str(&out_v).unwrap();
        assert_eq!(vv["ok"], true, "{vv}");
        assert_eq!(vv["wiring_drift_count"], 0, "{vv}");

        let (ok_a, out_a, err_a) = run_hachi(
            &consumer,
            &[
                "audit",
                "--scope",
                "target",
                "--target",
                target,
                "--format",
                "json",
                "--fail-on",
                "warning",
            ],
        );
        assert!(ok_a, "{target} audit failed:\n{out_a}\n{err_a}");
        let audit: Value = serde_json::from_str(&out_a).unwrap();
        assert_eq!(
            audit["summary"]["total"], 0,
            "{target} audit had findings: {audit}"
        );
    }

    // 2. Existing external `tracing` or `tracing-subscriber` owner in another shared slot MUST
    //    be refused fail-closed!
    for conflicting_dep in ["tracing", "tracing-subscriber"] {
        let conflict_repo = tmp.path().join(format!("obs-conflict-{conflicting_dep}"));
        init_consumer_repo(&conflict_repo, &["rust-runtime"]);
        write_file(
            &conflict_repo.join("runtime/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/shared/logging/infrastructure\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(
            &conflict_repo.join("runtime/crates/shared/logging/infrastructure/Cargo.toml"),
            &format!(
                "[package]\nname = \"shared-logging-infrastructure\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\n{conflicting_dep} = \"0.1\"\n"
            ),
        );
        write_file(
            &conflict_repo.join("runtime/crates/shared/logging/infrastructure/src/lib.rs"),
            "",
        );
        let (ok_cf, out_cf, err_cf) = run_hachi(
            &conflict_repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-runtime",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat.display().to_string(),
                "--cache-dir",
                &dist_repo.display().to_string(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_cf,
            "existing {conflicting_dep} owner MUST fail preview:\n{out_cf}\n{err_cf}"
        );
        let cf: Value = serde_json::from_str(&out_cf).unwrap();
        assert_eq!(cf["conflicts"][0]["code"], "incompatible_owner", "{cf}");
        assert!(
            !conflict_repo
                .join("runtime/crates/shared/observability")
                .exists()
        );
    }
}

#[test]
fn round2_preview_workspace_features_effective_msrv_post_install_owners_and_dev_edges() {
    let tmp = TempDir::new("obs-round2-gates");
    let dist_repo = tmp.path().join("hachi-observability-dist");
    let ext_cat = tmp.path().join("ext-obs-catalog");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);

    // 1. Pre-existing `[workspace.dependencies]` with `features = ["json"]` MUST fail preview
    //    BEFORE writing any files (no install-then-verify contradiction).
    let pre_feat_repo = tmp.path().join("pre-ws-features");
    init_consumer_repo(&pre_feat_repo, &["rust-runtime"]);
    write_file(
        &pre_feat_repo.join("runtime/Cargo.toml"),
        &format!(
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nhachi-observability = {{ git = \"file://{}\", rev = \"{_rev}\", default-features = false, features = [\"json\"] }}\n",
            dist_repo.display()
        ),
    );
    let (ok_pf, out_pf, err_pf) = run_hachi(
        &pre_feat_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_pf,
        "workspace-wide features MUST fail preview before writing:\n{out_pf}\n{err_pf}"
    );
    let pf_val: Value = serde_json::from_str(&out_pf).unwrap();
    assert_eq!(
        pf_val["conflicts"][0]["code"], "workspace_dep_conflict",
        "{pf_val}"
    );
    assert!(
        !pre_feat_repo
            .join("runtime/crates/shared/observability")
            .exists(),
        "preview conflict must not write any files"
    );

    // 2. Workspace `[workspace.package].rust-version = "1.85"` with NO `--msrv` flag MUST fail
    //    install preview AND fail verify if downgraded post-install.
    let low_msrv_repo = tmp.path().join("low-ws-msrv");
    init_consumer_repo(&low_msrv_repo, &["rust-runtime"]);
    write_file(
        &low_msrv_repo.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.85\"\n",
    );
    let (ok_msrv, out_msrv, err_msrv) = run_hachi(
        &low_msrv_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
        ],
    );
    assert!(
        !ok_msrv,
        "workspace rust-version 1.85 without --msrv MUST fail preview:\n{out_msrv}\n{err_msrv}"
    );
    assert!(
        err_msrv.contains("1.85") && err_msrv.contains("1.89"),
        "expected clear MSRV mismatch diagnostic, got: {err_msrv}"
    );

    // 3. Clean runtime install, then verify post-install drift detection:
    //    (a) downgrading `[workspace.package].rust-version` to "1.85" fails `blocks verify`
    //    (b) adding `crates/shared/logging/infrastructure` owning `tracing` (direct AND workspace
    //        alias AND SDK-style `external = ["tracing"]`) fails `blocks verify`!
    let drift_repo = tmp.path().join("post-install-drift");
    init_consumer_repo(&drift_repo, &["rust-runtime"]);
    write_file(
        &drift_repo.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_inst, out_inst, err_inst) = run_hachi(
        &drift_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_inst, "clean install failed:\n{out_inst}\n{err_inst}");

    let orig_ws_cargo = fs::read_to_string(drift_repo.join("runtime/Cargo.toml")).unwrap();
    write_file(
        &drift_repo.join("runtime/Cargo.toml"),
        &orig_ws_cargo.replace("rust-version = \"1.89\"", "rust-version = \"1.85\""),
    );
    let (ok_v_msrv, out_v_msrv, _) = run_hachi(
        &drift_repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_v_msrv,
        "downgraded MSRV must fail verify:\n{out_v_msrv}"
    );
    assert!(out_v_msrv.contains("1.85"), "{out_v_msrv}");
    write_file(&drift_repo.join("runtime/Cargo.toml"), &orig_ws_cargo);

    // 3b. Direct `tracing` owner added post-install -> `blocks verify` MUST fail!
    write_file(
        &drift_repo.join("runtime/crates/shared/logging/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-logging-infrastructure\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    write_file(
        &drift_repo.join("runtime/crates/shared/logging/infrastructure/src/lib.rs"),
        "",
    );
    let (ok_v_dir, out_v_dir, _) = run_hachi(
        &drift_repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_v_dir,
        "post-install direct tracing owner must fail verify:\n{out_v_dir}"
    );
    assert!(
        out_v_dir.contains("incompatible external owner") && out_v_dir.contains("tracing"),
        "{out_v_dir}"
    );

    // 3c. Workspace-aliased `tracing` owner added post-install -> `blocks verify` MUST fail!
    let aliased_ws =
        format!("{orig_ws_cargo}\nlog_core = {{ package = \"tracing\", version = \"0.1\" }}\n");
    write_file(&drift_repo.join("runtime/Cargo.toml"), &aliased_ws);
    write_file(
        &drift_repo.join("runtime/crates/shared/logging/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-logging-infrastructure\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nlog_core = { workspace = true }\n",
    );
    let (ok_v_alias, out_v_alias, _) = run_hachi(
        &drift_repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_v_alias,
        "post-install aliased tracing owner must fail verify:\n{out_v_alias}"
    );
    assert!(
        out_v_alias.contains("incompatible external owner") && out_v_alias.contains("tracing"),
        "{out_v_alias}"
    );

    // 4. SDK second shared crate adding `[dev-dependencies] hachi-observability = { workspace = true, features = ["json"] }`
    //    MUST fail `blocks verify`!
    let sdk_repo = tmp.path().join("sdk-dev-dep-escape");
    init_consumer_repo(&sdk_repo, &["rust-sdk"]);
    write_file(
        &sdk_repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/shared/extra/infrastructure\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &sdk_repo.join("sdk/crates/shared/extra/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-extra-infrastructure\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(
        &sdk_repo.join("sdk/crates/shared/extra/infrastructure/src/lib.rs"),
        "",
    );
    let (ok_si, out_si, err_si) = run_hachi(
        &sdk_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_si, "sdk install failed:\n{out_si}\n{err_si}");

    // Sneak `[dev-dependencies] hachi-observability = { workspace = true, features = ["json"] }`
    // into the second shared crate!
    write_file(
        &sdk_repo.join("sdk/crates/shared/extra/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-extra-infrastructure\"\nversion.workspace = true\nedition.workspace = true\n\n[dev-dependencies]\nhachi-observability = { workspace = true, features = [\"json\"] }\n",
    );
    let (ok_sv, out_sv, _) = run_hachi(
        &sdk_repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_sv,
        "second crate dev-dependency on hachi-observability MUST fail verify:\n{out_sv}"
    );
    assert!(
        out_sv.contains("non-owner crate")
            && out_sv.contains("dev-dependencies:hachi-observability"),
        "{out_sv}"
    );
}

#[test]
fn installed_observability_public_consumer_zero_alloc_exact_drops_and_real_provider_regressions() {
    let tmp = TempDir::new("obs-public-consumer-r2");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);

    // 1. Always-on offline installed public consumer verifying the REAL bundled `ref_facade.rs`:
    //    - 0 heap allocations for 1 MiB invalid filter directive in builder AND at use
    //    - `with_ansi(true)` fails closed with `UnsupportedConfiguration`
    //    - 0 heap allocations on depth-capped skipped nested spans (`max_span_depth = 1`)
    //    - exact `dropped_attributes = 1025` (no 1024 cap) via `emit_borrowed` & `with_span_borrowed`
    //    - `RecordingTelemetry` aggregate byte budget + zero-clone `take_events()`
    let consumer = tmp.path().join("installed-consumer");
    init_consumer_repo(&consumer, &["_cross_target", "rust-runtime"]);
    write_file(
        &consumer.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n",
    );
    let (ok_i, out_i, err_i) = run_hachi(
        &consumer,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat.display().to_string(),
            "--cache-dir",
            &dist_repo.display().to_string(),
            "--format",
            "json",
        ],
    );
    assert!(ok_i, "install failed:\n{out_i}\n{err_i}");

    write_file(
        &consumer.join("runtime/crates/smoke/infrastructure/Cargo.toml"),
        "[package]\nname = \"smoke-infrastructure\"\nversion.workspace = true\nedition.workspace = true\nrust-version.workspace = true\n\n[dependencies]\nshared-observability-domain = { workspace = true }\nshared-observability-infrastructure = { workspace = true }\n",
    );
    write_file(
        &consumer.join("runtime/crates/smoke/infrastructure/src/lib.rs"),
        "pub fn marker() {}\n",
    );
    write_file(
        &consumer.join("runtime/crates/smoke/infrastructure/tests/facade_regressions.rs"),
        r#"
use shared_observability_domain::{
    ObservabilityError, SpanContext, TelemetryEvent, TelemetryLevel, TelemetryLimits, TelemetryPort,
};
use shared_observability_infrastructure::{
    RecordingTelemetry, SubscriberOptions, TracingTelemetry, init_global_tracing,
    with_captured_tracing,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct CountingAlloc;
static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[test]
fn facade_zero_alloc_filter_and_skipped_span_and_exact_1025_drops() {
    // 1. with_ansi(true) fails closed with UnsupportedConfiguration.
    assert_eq!(
        with_captured_tracing(&SubscriberOptions::new().with_ansi(true), || {}),
        Err(ObservabilityError::UnsupportedConfiguration)
    );
    assert_eq!(
        init_global_tracing(&SubscriberOptions::new().with_ansi(true)),
        Err(ObservabilityError::UnsupportedConfiguration)
    );

    // 2. 1 MiB invalid filter allocates 0 bytes in builder AND at use, overwrite still works.
    let huge = "a".repeat(1024 * 1024);
    ALLOC_CALLS.store(0, Ordering::SeqCst);
    ALLOC_BYTES.store(0, Ordering::SeqCst);
    let opts = SubscriberOptions::new().with_filter_directive(&huge);
    let res = with_captured_tracing(&opts, || {});
    assert_eq!(res, Err(ObservabilityError::InvalidFilterDirective));
    assert_eq!(ALLOC_CALLS.load(Ordering::SeqCst), 0);
    assert_eq!(ALLOC_BYTES.load(Ordering::SeqCst), 0);
    assert!(with_captured_tracing(&opts.with_filter_directive("info"), || {}).is_ok());

    // 3. Skipped depth-capped span at default max_span_depth (32) incurs 0 allocations through installed facade.
    let outer = SpanContext::new(TelemetryLevel::Info, "outer").unwrap();
    let inner = SpanContext::new(TelemetryLevel::Info, "inner").unwrap();
    let tel = TracingTelemetry::new();
    fn descend(tel: &TracingTelemetry, outer: &SpanContext, inner: &SpanContext, remaining: usize, ran: &mut usize) {
        if remaining == 0 {
            ALLOC_CALLS.store(0, Ordering::SeqCst);
            ALLOC_BYTES.store(0, Ordering::SeqCst);
            tel.with_span(inner, &mut || {
                *ran += 1;
            });
            assert_eq!(ALLOC_CALLS.load(Ordering::SeqCst), 0);
            assert_eq!(ALLOC_BYTES.load(Ordering::SeqCst), 0);
        } else {
            tel.with_span(outer, &mut || {
                descend(tel, outer, inner, remaining - 1, ran);
            });
        }
    }
    let mut ran = 0usize;
    descend(&tel, &outer, &inner, TelemetryLimits::default_limits().max_span_depth(), &mut ran);
    assert_eq!(ran, 1);
    assert_eq!(tel.dropped_spans_count(), 1);

    // 4. RecordingTelemetry shared event + span_names byte budget, cross-queue eviction,
    //    oversized span depth guard, zero-clone take_events(), and clear().
    let ev = TelemetryEvent::new(TelemetryLevel::Info, "svc", "msg").unwrap();
    let sp = SpanContext::new(TelemetryLevel::Info, "span.alpha").unwrap();
    let expected_span_bytes = std::mem::size_of::<String>() + "span.alpha".len();
    let rec = RecordingTelemetry::new(TelemetryLevel::Info);
    rec.emit(&ev);
    let mut sp_ran = false;
    rec.with_span(&sp, &mut || sp_ran = true);
    assert!(sp_ran);
    assert_eq!(rec.retained_bytes(), ev.estimated_bytes() + expected_span_bytes);

    // take_events() resets ONLY retained_event_bytes, preserving retained_span_bytes!
    let taken = rec.take_events();
    assert_eq!(taken.len(), 1);
    assert!(rec.events_snapshot().is_empty());
    assert_eq!(rec.span_names_snapshot(), vec!["span.alpha".to_string()]);
    assert_eq!(rec.retained_bytes(), expected_span_bytes);
    rec.clear();
    assert_eq!(rec.retained_bytes(), 0);
    assert!(rec.span_names_snapshot().is_empty());

    // Bounded shared max_recorded_bytes:
    // (a) Oversized single span drops with evicted_spans += 1 AND still runs action() inside depth guard!
    let tiny_span_cap = TelemetryLimits::default_limits()
        .with_max_recorded_bytes(std::mem::size_of::<String>() + 4)
        .unwrap()
        .with_max_span_depth(1)
        .unwrap();
    let tiny_rec = RecordingTelemetry::with_limits(TelemetryLevel::Info, tiny_span_cap);
    let big_span = SpanContext::new(TelemetryLevel::Info, "oversized.span.name").unwrap();
    let small_inner = SpanContext::new(TelemetryLevel::Info, "ok").unwrap();
    let mut outer_ran = false;
    let mut inner_ran = false;
    tiny_rec.with_span(&big_span, &mut || {
        outer_ran = true;
        // Depth guard MUST be active even when big_span was evicted as oversized!
        tiny_rec.with_span(&small_inner, &mut || {
            inner_ran = true;
        });
    });
    assert!(outer_ran && inner_ran);
    assert_eq!(tiny_rec.evicted_spans_count(), 1);
    assert_eq!(tiny_rec.dropped_spans_count(), 1);
    assert!(tiny_rec.span_names_snapshot().is_empty());
    assert_eq!(tiny_rec.retained_bytes(), 0);

    // (b) Cross-queue eviction: emit evicts oldest events first then oldest spans;
    //     with_span evicts oldest spans first then oldest events; retained_bytes <= max_bytes always!
    let ev_sz = ev.estimated_bytes();
    let sp_name_1 = "s1".repeat(4);
    let sp_name_2 = "s2".repeat(4);
    let sp1 = SpanContext::new(TelemetryLevel::Info, &sp_name_1).unwrap();
    let sp2 = SpanContext::new(TelemetryLevel::Info, &sp_name_2).unwrap();
    let sp_sz = std::mem::size_of::<String>() + sp_name_1.len();
    let tight_budget = ev_sz + sp_sz;
    let cross_limits = TelemetryLimits::default_limits()
        .with_max_recorded_bytes(tight_budget)
        .unwrap();
    let cross_rec = RecordingTelemetry::with_limits(TelemetryLevel::Info, cross_limits);
    cross_rec.emit(&ev);
    cross_rec.with_span(&sp1, &mut || {});
    assert_eq!(cross_rec.retained_bytes(), ev_sz + sp_sz);
    // Adding a second span must evict oldest span first (leaving event intact since ev_sz + sp_sz fits).
    cross_rec.with_span(&sp2, &mut || {});
    assert_eq!(cross_rec.span_names_snapshot(), vec![sp_name_2.clone()]);
    assert_eq!(cross_rec.events_snapshot().len(), 1);
    assert_eq!(cross_rec.evicted_spans_count(), 1);
    assert_eq!(cross_rec.evicted_events_count(), 0);
    assert!(cross_rec.retained_bytes() <= tight_budget);

    // Now test budget that holds ONLY 1 event OR 1 span (ev_sz > sp_sz):
    // emit evicts oldest span when events queue is empty; with_span evicts oldest event when span queue is empty!
    let single_ev_limits = TelemetryLimits::default_limits()
        .with_max_recorded_bytes(ev_sz)
        .unwrap();
    let single_rec = RecordingTelemetry::with_limits(TelemetryLevel::Info, single_ev_limits);
    single_rec.with_span(&sp1, &mut || {});
    assert_eq!(single_rec.span_names_snapshot().len(), 1);
    single_rec.emit(&ev);
    assert!(single_rec.span_names_snapshot().is_empty());
    assert_eq!(single_rec.events_snapshot().len(), 1);
    assert_eq!(single_rec.evicted_spans_count(), 1);
    assert!(single_rec.retained_bytes() <= ev_sz);
    single_rec.with_span(&sp2, &mut || {});
    assert!(single_rec.events_snapshot().is_empty());
    assert_eq!(single_rec.span_names_snapshot(), vec![sp_name_2]);
    assert_eq!(single_rec.evicted_events_count(), 1);
    assert!(single_rec.retained_bytes() <= ev_sz);

    // Oversized single event drops with evicted_events += 1 and does not evict existing records.
    let big_ev = TelemetryEvent::new(TelemetryLevel::Info, "svc", &"x".repeat(256)).unwrap();
    let before_bytes = single_rec.retained_bytes();
    single_rec.emit(&big_ev);
    assert_eq!(single_rec.evicted_events_count(), 2);
    assert_eq!(single_rec.retained_bytes(), before_bytes);
}
"#,
    );
    let ws_cargo = fs::read_to_string(consumer.join("runtime/Cargo.toml")).unwrap();
    write_file(
        &consumer.join("runtime/Cargo.toml"),
        &ws_cargo.replacen(
            "\"crates/shared/observability/infrastructure\"",
            "\"crates/shared/observability/infrastructure\", \"crates/smoke/infrastructure\"",
            1,
        ),
    );
    let cargo_out = Command::new("cargo")
        .current_dir(consumer.join("runtime"))
        .args(["test", "-p", "smoke-infrastructure"])
        .output()
        .expect("cargo test installed public consumer");
    assert!(
        cargo_out.status.success(),
        "installed public consumer test failed:\n{}\n{}",
        String::from_utf8_lossy(&cargo_out.stdout),
        String::from_utf8_lossy(&cargo_out.stderr)
    );

    // 2. If the real clean export repo is present locally (HACHI_OBSERVABILITY_EXPORT_DIR or
    //    /tmp/hachi-observability-clean-export matching the pinned catalog rev), ALSO run a
    //    REAL installed public consumer against the real `tracing-subscriber` provider!
    let export_dir = std::env::var_os("HACHI_OBSERVABILITY_EXPORT_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/hachi-observability-clean-export"));
    if export_dir.join(".git").is_dir() {
        let pinned_manifest =
            fs::read_to_string(stack_root().join("catalog/blocks/rust-observability.toml"))
                .unwrap_or_default();
        let actual_rev = run_git(&export_dir, &["rev-parse", "HEAD"]);
        if pinned_manifest.contains(&format!("rev = \"{actual_rev}\"")) {
            let real_cache = tmp.path().join("real-obs-cache");
            copy_dir_recursive(&export_dir, &real_cache);
            let real_consumer = tmp.path().join("real-provider-consumer");
            init_consumer_repo(&real_consumer, &["_cross_target", "rust-runtime"]);
            write_file(
                &real_consumer.join("runtime/Cargo.toml"),
                "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n",
            );
            let git_url = format!("file://{}", export_dir.display());
            let (ok_ri, out_ri, err_ri) = run_hachi(
                &real_consumer,
                &[
                    "blocks",
                    "install",
                    "rust-observability",
                    "--target",
                    "rust-runtime",
                    "--mode",
                    "reference",
                    "--feature",
                    "json",
                    "--reference-git-url",
                    &git_url,
                    "--cache-dir",
                    &real_cache.display().to_string(),
                    "--approve",
                    "--format",
                    "json",
                ],
            );
            assert!(ok_ri, "real provider install failed:\n{out_ri}\n{err_ri}");
            write_file(
                &real_consumer.join("runtime/crates/smoke/infrastructure/Cargo.toml"),
                "[package]\nname = \"smoke-infrastructure\"\nversion.workspace = true\nedition.workspace = true\nrust-version.workspace = true\n\n[dependencies]\nshared-observability-domain = { workspace = true }\nshared-observability-infrastructure = { workspace = true }\n",
            );
            write_file(
                &real_consumer.join("runtime/crates/smoke/infrastructure/src/lib.rs"),
                "pub fn marker() {}\n",
            );
            write_file(
                &real_consumer.join("runtime/crates/smoke/infrastructure/tests/real_provider.rs"),
                r#"
use shared_observability_domain::{
    ObservabilityError, SpanContext, TelemetryEvent, TelemetryLevel, TelemetryLimits, TelemetryPort,
};
use shared_observability_infrastructure::{
    SubscriberOptions, TelemetryFormat, TracingTelemetry, init_global_tracing,
    with_captured_tracing,
};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

struct CountingAlloc;
static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);
static ALLOC_BYTES: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(new_size, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[test]
fn real_provider_scoped_then_global_utf8_cap_1025_drops_zero_alloc_and_omissions() {
    let tel = TracingTelemetry::new();

    // 1. Exact 1,025 dropped attributes on both event & span via real installed provider (no 1024 cap).
    let one_lim = TelemetryLimits::default_limits()
        .with_max_attributes_per_record(1)
        .unwrap();
    let mut ev_drop = TelemetryEvent::with_limits(TelemetryLevel::Info, "svc", "drop", one_lim)
        .unwrap()
        .with_bool_attr("kept", true)
        .unwrap();
    let mut sp_drop = SpanContext::with_limits(TelemetryLevel::Info, "drop-span", one_lim)
        .unwrap()
        .with_bool_attr("kept", true)
        .unwrap();
    for _ in 0..1_025 {
        ev_drop = ev_drop.with_bool_attr("extra", true).unwrap();
        sp_drop = sp_drop.with_bool_attr("extra", true).unwrap();
    }
    let out_drop = with_captured_tracing(
        &SubscriberOptions::new().with_default_level(TelemetryLevel::Info).with_target(false),
        || tel.with_span(&sp_drop, &mut || tel.emit(&ev_drop)),
    )
    .unwrap();
    assert!(out_drop.contains("dropped_attributes=1025"), "{out_drop}");
    assert!(!out_drop.contains("dropped_attributes=1024"), "{out_drop}");

    // 2. Depth=1 skipped heavy nested span (128 x 4096-byte attrs): 0 allocations installed!
    let heavy_lim = TelemetryLimits::default_limits()
        .with_max_attributes_per_record(128)
        .unwrap()
        .with_max_value_bytes(4_096)
        .unwrap()
        .with_max_span_depth(1)
        .unwrap();
    let big = "v".repeat(4_096);
    let mut heavy_inner = SpanContext::with_limits(TelemetryLevel::Info, "heavy", heavy_lim).unwrap();
    for i in 0..128 {
        heavy_inner = heavy_inner.with_text_attr(&format!("k{i:03}"), &big).unwrap();
    }
    let heavy_outer = SpanContext::with_limits(TelemetryLevel::Info, "outer", heavy_lim).unwrap();
    let d1_tel = TracingTelemetry::with_limits(heavy_lim);
    let mut ran = 0usize;
    let _ = with_captured_tracing(&SubscriberOptions::new().with_default_level(TelemetryLevel::Info), || {
        d1_tel.with_span(&heavy_outer, &mut || {
            ALLOC_CALLS.store(0, Ordering::SeqCst);
            ALLOC_BYTES.store(0, Ordering::SeqCst);
            d1_tel.with_span(&heavy_inner, &mut || ran += 1);
            assert_eq!(ALLOC_CALLS.load(Ordering::SeqCst), 0);
            assert_eq!(ALLOC_BYTES.load(Ordering::SeqCst), 0);
        });
    })
    .unwrap();
    assert_eq!(ran, 1);

    // 3. Formatter truncation honesty (32x256 and 1x4096) via real installed provider.
    let fmt_lim = TelemetryLimits::default_limits()
        .with_max_attributes_per_record(32)
        .unwrap()
        .with_max_value_bytes(4_096)
        .unwrap();
    let v256 = "x".repeat(256);
    let mut ev32 = TelemetryEvent::with_limits(TelemetryLevel::Info, "svc", "e32", fmt_lim).unwrap();
    for i in 0..32 {
        ev32 = ev32.with_text_attr(&format!("k{i:02}"), &v256).unwrap();
    }
    let ev1 = TelemetryEvent::with_limits(TelemetryLevel::Info, "svc", "e1", fmt_lim)
        .unwrap()
        .with_text_attr("big", &"y".repeat(4_096))
        .unwrap();
    let out_fmt = with_captured_tracing(
        &SubscriberOptions::new().with_default_level(TelemetryLevel::Info).with_target(false),
        || {
            tel.emit(&ev32);
            tel.emit(&ev1);
        },
    )
    .unwrap();
    assert!(out_fmt.contains("formatted_omitted_attributes=17") && out_fmt.contains("dropped_attributes=17"), "{out_fmt}");
    assert!(out_fmt.contains("formatted_omitted_attributes=1") && out_fmt.contains("dropped_attributes=1"), "{out_fmt}");

    // 4. 64 KiB UTF-8 multi-byte capture cap across Compact, Full, and Json.
    let msg_limits = TelemetryLimits::default_limits()
        .with_max_message_bytes(8_192)
        .unwrap();
    let emoji_ev = TelemetryEvent::with_limits(
        TelemetryLevel::Info,
        "svc",
        &"🙂".repeat(2_048),
        msg_limits,
    )
    .unwrap();
    for fmt in [TelemetryFormat::Compact, TelemetryFormat::Full, TelemetryFormat::Json] {
        for pad in 0..4usize {
            let p_ev = TelemetryEvent::with_limits(
                TelemetryLevel::Info,
                "svc",
                &format!("start{}", "a".repeat(pad)),
                msg_limits,
            )
            .unwrap();
            let out = with_captured_tracing(
                &SubscriberOptions::new()
                    .with_default_level(TelemetryLevel::Info)
                    .with_format(fmt)
                    .with_ansi(false)
                    .with_target(false),
                || {
                    tel.emit(&p_ev);
                    for _ in 0..9 {
                        tel.emit(&emoji_ev);
                    }
                },
            )
            .unwrap();
            assert!(out.len() <= 65_536, "{fmt:?} pad={pad} len={}", out.len());
            assert!(!out.contains('\u{FFFD}'));
        }
    }
    // 5. Scoped capture above MUST NOT block the first global subscriber registration!
    assert_eq!(init_global_tracing(&SubscriberOptions::new()), Ok(()));
    assert_eq!(
        init_global_tracing(&SubscriberOptions::new()),
        Err(ObservabilityError::SubscriberAlreadyInitialized)
    );
}
"#,
            );
            let r_ws = fs::read_to_string(real_consumer.join("runtime/Cargo.toml")).unwrap();
            write_file(
                &real_consumer.join("runtime/Cargo.toml"),
                &r_ws.replacen(
                    "\"crates/shared/observability/infrastructure\"",
                    "\"crates/shared/observability/infrastructure\", \"crates/smoke/infrastructure\"",
                    1,
                ),
            );
            let real_out = Command::new("cargo")
                .current_dir(real_consumer.join("runtime"))
                .args(["test", "-p", "smoke-infrastructure"])
                .output()
                .expect("cargo test real provider consumer");
            assert!(
                real_out.status.success(),
                "real provider consumer test failed:\n{}\n{}",
                String::from_utf8_lossy(&real_out.stdout),
                String::from_utf8_lossy(&real_out.stderr)
            );
        }
    }
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let ty = entry.file_type().unwrap();
        let target = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn laika_round2_source_selectors_glob_implicit_members_owners_msrv_alias_and_custom_ws_root() {
    let tmp = TempDir::new("laika-r2-gates");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let git_url = format!("file://{}", dist_repo.display());
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    // =========================================================================
    // Item 2: Pre-existing `[workspace.dependencies]` source selector conflicts
    // (`tag`, `branch`, `registry`, `registry-index`, `version`, missing `default-features = false`)
    // MUST fail BOTH `preview` (zero disk mutations) AND `verify`!
    // =========================================================================
    for (label, dep_entry) in [
        (
            "tag-selector",
            format!(
                "hachi-observability = {{ git = \"{git_url}\", tag = \"v0.1.0\", default-features = false }}"
            ),
        ),
        (
            "branch-selector",
            format!(
                "hachi-observability = {{ git = \"{git_url}\", branch = \"main\", default-features = false }}"
            ),
        ),
        (
            "registry-selector",
            format!(
                "hachi-observability = {{ git = \"{git_url}\", rev = \"{rev}\", registry = \"corp\", default-features = false }}"
            ),
        ),
        (
            "registry-index-selector",
            format!(
                "hachi-observability = {{ git = \"{git_url}\", rev = \"{rev}\", registry-index = \"https://example.invalid/index\", default-features = false }}"
            ),
        ),
        (
            "missing-default-features-false",
            format!("hachi-observability = {{ git = \"{git_url}\", rev = \"{rev}\" }}"),
        ),
        (
            "version-under-git-mode",
            "hachi-observability = { version = \"=0.1.0\", default-features = false }".to_string(),
        ),
    ] {
        let repo = tmp.path().join(format!("item2-preview-{label}"));
        init_consumer_repo(&repo, &["rust-runtime"]);
        write_file(
            &repo.join("runtime/Cargo.toml"),
            &format!(
                "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\n{dep_entry}\n"
            ),
        );
        let before = snapshot_tree_digests(&repo);
        let (ok_prev, out_prev, err_prev) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-runtime",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_prev,
            "Item 2 ({label}) MUST fail preview:\n{out_prev}\n{err_prev}"
        );
        let pj: Value = serde_json::from_str(&out_prev).unwrap();
        assert_eq!(
            pj["conflicts"][0]["code"], "workspace_dep_conflict",
            "Item 2 ({label}) conflict JSON: {pj}"
        );
        assert_eq!(
            snapshot_tree_digests(&repo),
            before,
            "Item 2 ({label}) preview MUST make zero disk mutations"
        );
    }

    // Also verify post-install tampering with `tag = "v0.1.0"` or `branch = "main"` alongside
    // `git` + `rev` fails `verify`!
    let verify_sel_repo = tmp.path().join("item2-verify-selectors");
    init_consumer_repo(&verify_sel_repo, &["rust-runtime"]);
    write_file(
        &verify_sel_repo.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_clean, out_clean, err_clean) = run_hachi(
        &verify_sel_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(ok_clean, "clean install failed:\n{out_clean}\n{err_clean}");
    let clean_ws = fs::read_to_string(verify_sel_repo.join("runtime/Cargo.toml")).unwrap();
    for (label, extra_kv) in [
        ("tag", "tag = \"v0.1.0\""),
        ("branch", "branch = \"main\""),
        ("registry", "registry = \"corp\""),
    ] {
        let tampered = clean_ws.replace(
            "default-features = false",
            &format!("default-features = false, {extra_kv}"),
        );
        assert_ne!(tampered, clean_ws);
        write_file(&verify_sel_repo.join("runtime/Cargo.toml"), &tampered);
        let (ok_v, out_v, _) = run_hachi(
            &verify_sel_repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_v,
            "Item 2 verify MUST reject post-install {label}:\n{out_v}"
        );
        assert!(
            out_v.contains(label),
            "expected {label} diagnostic: {out_v}"
        );
    }
    write_file(&verify_sel_repo.join("runtime/Cargo.toml"), &clean_ws);

    // =========================================================================
    // Item 3: Shared reference-edge validation across `preview` AND `verify`
    // (3a) explicit non-owner dev-dep, (3b) glob members + exclude, (3c) implicit path-dep member,
    // (3d) malformed glob fails closed!
    // =========================================================================

    // 3a. Pre-existing non-owner `crates/demo/application` dev-dep fails `preview` BEFORE writing AND fails `verify`!
    let r3a = tmp.path().join("item3a-preexisting-dev-dep");
    init_consumer_repo(&r3a, &["rust-runtime"]);
    write_file(
        &r3a.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/demo/application\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r3a.join("runtime/crates/demo/application/Cargo.toml"),
        "[package]\nname = \"demo-application\"\nversion.workspace = true\nedition.workspace = true\n\n[dev-dependencies]\nhachi-observability = { workspace = true, features = [\"json\"] }\n",
    );
    write_file(&r3a.join("runtime/crates/demo/application/src/lib.rs"), "");
    let before_3a = snapshot_tree_digests(&r3a);
    let (ok_3a_prev, out_3a_prev, _) = run_hachi(
        &r3a,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_3a_prev,
        "Item 3a pre-existing non-owner dev-dep MUST fail preview:\n{out_3a_prev}"
    );
    let v3a: Value = serde_json::from_str(&out_3a_prev).unwrap();
    assert_eq!(
        v3a["conflicts"][0]["code"], "reference_edge_conflict",
        "{v3a}"
    );
    assert_eq!(snapshot_tree_digests(&r3a), before_3a);

    // 3b. `members = ["crates/*/application"]` glob workspace catches non-owner dev-dep in BOTH `preview` AND `verify`
    //     while honoring `exclude = ["crates/excluded/application"]`!
    let r3b = tmp.path().join("item3b-glob-members");
    init_consumer_repo(&r3b, &["rust-runtime"]);
    write_file(
        &r3b.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*/application\"]\nexclude = [\"crates/excluded/application\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    // Excluded crate with hachi-observability dev-dep MUST be ignored when it's in `workspace.exclude`.
    write_file(
        &r3b.join("runtime/crates/excluded/application/Cargo.toml"),
        "[package]\nname = \"excluded-application\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dev-dependencies]\nhachi-observability = { workspace = true, features = [\"json\"] }\n",
    );
    write_file(
        &r3b.join("runtime/crates/excluded/application/src/lib.rs"),
        "",
    );
    write_file(
        &r3b.join("runtime/crates/demo/application/Cargo.toml"),
        "[package]\nname = \"demo-application\"\nversion.workspace = true\nedition.workspace = true\n\n[dev-dependencies]\nhachi-observability = { workspace = true, features = [\"json\"] }\n",
    );
    write_file(&r3b.join("runtime/crates/demo/application/src/lib.rs"), "");
    let before_3b = snapshot_tree_digests(&r3b);
    let (ok_3b_prev, out_3b_prev, _) = run_hachi(
        &r3b,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_3b_prev,
        "Item 3b glob member non-owner dev-dep MUST fail preview:\n{out_3b_prev}"
    );
    let v3b: Value = serde_json::from_str(&out_3b_prev).unwrap();
    assert_eq!(
        v3b["conflicts"][0]["code"], "reference_edge_conflict",
        "{v3b}"
    );
    assert_eq!(snapshot_tree_digests(&r3b), before_3b);

    // Remove the dev-dep from `demo/application` -> install succeeds cleanly (even though `excluded/application` has one)!
    write_file(
        &r3b.join("runtime/crates/demo/application/Cargo.toml"),
        "[package]\nname = \"demo-application\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    let (ok_3b_inst, out_3b_inst, err_3b_inst) = run_hachi(
        &r3b,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_3b_inst,
        "Item 3b clean glob workspace install failed:\n{out_3b_inst}\n{err_3b_inst}"
    );
    let (ok_3b_ver_clean, out_3b_ver_clean, _) = run_hachi(
        &r3b,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_3b_ver_clean,
        "Item 3b clean verify failed:\n{out_3b_ver_clean}"
    );
    // Re-add dev-dep to glob-matched `crates/demo/application` -> `verify` MUST catch it!
    write_file(
        &r3b.join("runtime/crates/demo/application/Cargo.toml"),
        "[package]\nname = \"demo-application\"\nversion.workspace = true\nedition.workspace = true\n\n[dev-dependencies]\nhachi-observability = { workspace = true, features = [\"json\"] }\n",
    );
    let (ok_3b_ver_fail, out_3b_ver_fail, _) = run_hachi(
        &r3b,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_3b_ver_fail,
        "Item 3b glob member dev-dep MUST fail verify:\n{out_3b_ver_fail}"
    );
    assert!(
        out_3b_ver_fail.contains("non-owner crate")
            && out_3b_ver_fail.contains("crates/demo/application/Cargo.toml"),
        "{out_3b_ver_fail}"
    );

    // 3c. Implicit workspace member reachable ONLY via a listed member's local `path = "..."` dep
    //     MUST be discovered and fail BOTH `preview` AND `verify`!
    let r3c = tmp.path().join("item3c-implicit-path-member");
    init_consumer_repo(&r3c, &["rust-runtime"]);
    write_file(
        &r3c.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/listed/application\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r3c.join("runtime/crates/listed/application/Cargo.toml"),
        "[package]\nname = \"listed-application\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nimplicit-helper = { path = \"../../implicit/helper\" }\n",
    );
    write_file(
        &r3c.join("runtime/crates/listed/application/src/lib.rs"),
        "",
    );
    write_file(
        &r3c.join("runtime/crates/implicit/helper/Cargo.toml"),
        "[package]\nname = \"implicit-helper\"\nversion.workspace = true\nedition.workspace = true\n\n[dev-dependencies]\nhachi-observability = { workspace = true, features = [\"json\"] }\n",
    );
    write_file(&r3c.join("runtime/crates/implicit/helper/src/lib.rs"), "");
    let before_3c = snapshot_tree_digests(&r3c);
    let (ok_3c_prev, out_3c_prev, _) = run_hachi(
        &r3c,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_3c_prev,
        "Item 3c implicit path-dep member dev-dep MUST fail preview:\n{out_3c_prev}"
    );
    let v3c: Value = serde_json::from_str(&out_3c_prev).unwrap();
    assert_eq!(
        v3c["conflicts"][0]["code"], "reference_edge_conflict",
        "{v3c}"
    );
    assert_eq!(snapshot_tree_digests(&r3c), before_3c);

    // Clean implicit helper -> install succeeds; re-adding dev-dep to implicit helper MUST fail `verify`!
    write_file(
        &r3c.join("runtime/crates/implicit/helper/Cargo.toml"),
        "[package]\nname = \"implicit-helper\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    let (ok_3c_inst, out_3c_inst, err_3c_inst) = run_hachi(
        &r3c,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_3c_inst,
        "Item 3c clean install failed:\n{out_3c_inst}\n{err_3c_inst}"
    );
    write_file(
        &r3c.join("runtime/crates/implicit/helper/Cargo.toml"),
        "[package]\nname = \"implicit-helper\"\nversion.workspace = true\nedition.workspace = true\n\n[dev-dependencies]\nhachi-observability = { workspace = true, features = [\"json\"] }\n",
    );
    let (ok_3c_ver, out_3c_ver, _) = run_hachi(
        &r3c,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_3c_ver,
        "Item 3c implicit path-dep member dev-dep MUST fail verify:\n{out_3c_ver}"
    );
    assert!(
        out_3c_ver.contains("non-owner crate")
            && out_3c_ver.contains("crates/implicit/helper/Cargo.toml"),
        "{out_3c_ver}"
    );

    // 3d. Malformed member glob MUST fail closed in `preview`!
    let r3d = tmp.path().join("item3d-malformed-glob");
    init_consumer_repo(&r3d, &["rust-runtime"]);
    write_file(
        &r3d.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/[unclosed\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_3d, out_3d, _) = run_hachi(
        &r3d,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(!ok_3d, "malformed glob MUST fail closed:\n{out_3d}");
    let v3d: Value = serde_json::from_str(&out_3d).unwrap();
    assert_eq!(v3d["conflicts"][0]["code"], "malformed_manifest", "{v3d}");

    // =========================================================================
    // Item 4.1: `[owners.observability-infrastructure] external = ["tracing"]`
    // MUST fail `preview` (zero disk writes) AND fail `verify` if added post-install!
    // =========================================================================
    let r4_1 = tmp.path().join("item4-1-legacy-external");
    init_consumer_repo(&r4_1, &["rust-runtime"]);
    write_file(
        &r4_1.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r4_1.join("runtime/dependency-owners.toml"),
        "[owners.observability-infrastructure]\nexternal = [\"tracing\"]\n",
    );
    let before_4_1 = snapshot_tree_digests(&r4_1);
    let (ok_4_1_prev, out_4_1_prev, _) = run_hachi(
        &r4_1,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_4_1_prev,
        "Item 4.1 legacy external on target owner MUST fail preview:\n{out_4_1_prev}"
    );
    let v4_1: Value = serde_json::from_str(&out_4_1_prev).unwrap();
    assert_eq!(
        v4_1["conflicts"][0]["code"], "owner_registry_conflict",
        "{v4_1}"
    );
    assert_eq!(snapshot_tree_digests(&r4_1), before_4_1);

    // Clean install, then inject legacy `external = ["tracing"]` post-install -> `verify` MUST fail!
    fs::remove_file(r4_1.join("runtime/dependency-owners.toml")).unwrap();
    let (ok_4_1_inst, out_4_1_inst, err_4_1_inst) = run_hachi(
        &r4_1,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_4_1_inst,
        "Item 4.1 clean install failed:\n{out_4_1_inst}\n{err_4_1_inst}"
    );
    let owners_4_1 = fs::read_to_string(r4_1.join("runtime/dependency-owners.toml")).unwrap();
    write_file(
        &r4_1.join("runtime/dependency-owners.toml"),
        &format!("{owners_4_1}external = [\"tracing\"]\n"),
    );
    let (ok_4_1_ver, out_4_1_ver, _) = run_hachi(
        &r4_1,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_4_1_ver,
        "Item 4.1 post-install legacy external MUST fail verify:\n{out_4_1_ver}"
    );
    assert!(out_4_1_ver.contains("legacy 'external'"), "{out_4_1_ver}");

    // =========================================================================
    // Item 4.2: Root `[package] rust-version = "1.85"` under `[workspace.package] rust-version = "1.89"`
    // MUST fail BOTH `preview` AND `verify` (while `rust-version.workspace = true` passes both)!
    // =========================================================================
    let r4_2 = tmp.path().join("item4-2-root-pkg-msrv");
    init_consumer_repo(&r4_2, &["rust-runtime"]);
    write_file(
        &r4_2.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[package]\nname = \"root-app\"\nversion.workspace = true\nedition.workspace = true\nrust-version = \"1.85\"\n",
    );
    write_file(&r4_2.join("runtime/src/lib.rs"), "");
    let (ok_4_2_prev, out_4_2_prev, err_4_2_prev) = run_hachi(
        &r4_2,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
        ],
    );
    assert!(
        !ok_4_2_prev,
        "Item 4.2 root [package] rust-version 1.85 MUST fail preview:\n{out_4_2_prev}\n{err_4_2_prev}"
    );
    assert!(
        err_4_2_prev.contains("1.85") && err_4_2_prev.contains("1.89"),
        "{err_4_2_prev}"
    );

    // Inheriting `rust-version.workspace = true` passes install AND verify!
    write_file(
        &r4_2.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[package]\nname = \"root-app\"\nversion.workspace = true\nedition.workspace = true\nrust-version.workspace = true\n",
    );
    let (ok_4_2_inst, out_4_2_inst, err_4_2_inst) = run_hachi(
        &r4_2,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_4_2_inst,
        "Item 4.2 inherited workspace MSRV install failed:\n{out_4_2_inst}\n{err_4_2_inst}"
    );
    let (ok_4_2_v_ok, out_4_2_v_ok, _) = run_hachi(
        &r4_2,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(ok_4_2_v_ok, "Item 4.2 clean verify failed:\n{out_4_2_v_ok}");

    // Downgrade ONLY root `[package] rust-version = "1.85"` while `[workspace.package]` stays "1.89" -> `verify` MUST fail!
    let ws_4_2 = fs::read_to_string(r4_2.join("runtime/Cargo.toml")).unwrap();
    write_file(
        &r4_2.join("runtime/Cargo.toml"),
        &ws_4_2.replace("rust-version.workspace = true", "rust-version = \"1.85\""),
    );
    let (ok_4_2_v_fail, out_4_2_v_fail, _) = run_hachi(
        &r4_2,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_4_2_v_fail,
        "Item 4.2 root [package] rust-version 1.85 MUST fail verify:\n{out_4_2_v_fail}"
    );
    assert!(
        out_4_2_v_fail.contains("[package].rust-version '1.85'"),
        "{out_4_2_v_fail}"
    );

    // =========================================================================
    // Item 4.3: `[workspace.dependencies] log = { package = "tracing", version = "0.1" }`
    // MUST NOT make a shared crate's direct `log = "0.4"` (NO `workspace = true`) resolve as `tracing`!
    // =========================================================================
    let r4_3 = tmp.path().join("item4-3-direct-vs-ws-alias");
    init_consumer_repo(&r4_3, &["rust-runtime"]);
    write_file(
        &r4_3.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/shared/audit/infrastructure\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nlog = { package = \"tracing\", version = \"0.1\" }\n",
    );
    write_file(
        &r4_3.join("runtime/crates/shared/audit/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-audit-infrastructure\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nlog = \"0.4\"\n",
    );
    write_file(
        &r4_3.join("runtime/crates/shared/audit/infrastructure/src/lib.rs"),
        "",
    );
    let (ok_4_3_inst, out_4_3_inst, err_4_3_inst) = run_hachi(
        &r4_3,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_4_3_inst,
        "Item 4.3 direct `log = \"0.4\"` MUST NOT falsely resolve as workspace alias `tracing`:\n{out_4_3_inst}\n{err_4_3_inst}"
    );
    let (ok_4_3_ver, out_4_3_ver, _) = run_hachi(
        &r4_3,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_4_3_ver,
        "Item 4.3 verify with direct `log = \"0.4\"` MUST pass:\n{out_4_3_ver}"
    );
    // Changing to `log = { workspace = true }` DOES inherit the alias -> MUST fail verify!
    write_file(
        &r4_3.join("runtime/crates/shared/audit/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-audit-infrastructure\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nlog = { workspace = true }\n",
    );
    let (ok_4_3_ver_alias, out_4_3_ver_alias, _) = run_hachi(
        &r4_3,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_4_3_ver_alias,
        "Item 4.3 `log = {{ workspace = true }}` inheriting tracing alias MUST fail verify:\n{out_4_3_ver_alias}"
    );

    // =========================================================================
    // Item 4.4: `--workspace-root custom_sdk` MUST read/write ONLY `custom_sdk/dependency-owners.toml`
    // and NEVER touch or conflict with an unrelated `sdk/dependency-owners.toml`!
    // =========================================================================
    let r4_4 = tmp.path().join("item4-4-custom-ws-root");
    init_consumer_repo(&r4_4, &["rust-sdk"]);
    // Populate unrelated conflicting `sdk/` sibling with tracing owner & legacy external.
    let unrelated_sdk_owners = "[owners.shared-logging-infrastructure]\nexternal = [\"tracing\"]\n";
    write_file(
        &r4_4.join("sdk/dependency-owners.toml"),
        unrelated_sdk_owners,
    );
    write_file(
        &r4_4.join("sdk/crates/shared/logging/infrastructure/Cargo.toml"),
        "[package]\nname = \"shared-logging-infrastructure\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    write_file(
        &r4_4.join("sdk/crates/shared/logging/infrastructure/src/lib.rs"),
        "",
    );
    // Clean `custom_sdk/` workspace root.
    write_file(
        &r4_4.join("custom_sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_4_4_inst, out_4_4_inst, err_4_4_inst) = run_hachi(
        &r4_4,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--workspace-root",
            "custom_sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_4_4_inst,
        "Item 4.4 `--workspace-root custom_sdk` MUST succeed despite unrelated `sdk/` conflicts:\n{out_4_4_inst}\n{err_4_4_inst}"
    );
    assert_eq!(
        fs::read_to_string(r4_4.join("sdk/dependency-owners.toml")).unwrap(),
        unrelated_sdk_owners,
        "unrelated sdk/dependency-owners.toml must remain untouched"
    );
    assert!(
        r4_4.join("custom_sdk/dependency-owners.toml").is_file(),
        "custom_sdk/dependency-owners.toml must be written"
    );
    let (ok_4_4_ver, out_4_4_ver, _) = run_hachi(
        &r4_4,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_4_4_ver,
        "Item 4.4 verify for custom_sdk MUST pass despite unrelated sdk/ conflicts:\n{out_4_4_ver}"
    );
}

#[test]
fn laika_round3_glob_collisions_managed_deps_ws_root_edition2021_and_path_cycles() {
    let tmp = TempDir::new("laika-r3-gates");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let git_url = format!("file://{}", dist_repo.display());
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    // =========================================================================
    // Item 1: Workspace glob planned-path collisions & non-matching prefix pruning
    // =========================================================================

    // 1a. Negative: `members = ["crates/*"]` with existing `crates/app` -> installing
    //     `rust-observability` would create `crates/shared` without `crates/shared/Cargo.toml`,
    //     matching `crates/*` and breaking Cargo! Preview & approve MUST fail closed with ZERO writes!
    let r1a = tmp.path().join("item1a-planned-glob-collision");
    init_consumer_repo(&r1a, &["rust-runtime"]);
    write_file(
        &r1a.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r1a.join("runtime/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r1a.join("runtime/crates/app/src/lib.rs"), "");
    let before_1a = snapshot_tree_digests(&r1a);
    let (ok_1a_prev, out_1a_prev, _) = run_hachi(
        &r1a,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_1a_prev,
        "Item 1a `members = [\"crates/*\"]` MUST refuse planned intermediate dir `crates/shared`:\n{out_1a_prev}"
    );
    let v1a: Value = serde_json::from_str(&out_1a_prev).unwrap();
    assert_eq!(
        v1a["conflicts"][0]["code"], "workspace_glob_conflict",
        "{v1a}"
    );
    assert!(
        v1a["conflicts"][0]["message"]
            .as_str()
            .unwrap()
            .contains("crates/shared"),
        "{v1a}"
    );
    assert_eq!(
        snapshot_tree_digests(&r1a),
        before_1a,
        "Item 1a preview MUST make zero disk writes"
    );

    // Even with `--approve`, it MUST refuse with zero disk writes!
    let (ok_1a_app, out_1a_app, _) = run_hachi(
        &r1a,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_1a_app,
        "Item 1a `--approve` MUST refuse glob conflict:\n{out_1a_app}"
    );
    assert_eq!(
        snapshot_tree_digests(&r1a),
        before_1a,
        "Item 1a `--approve` MUST make zero disk writes"
    );

    // 1b. Positive: `members = ["crates/*/application"]` with unrelated 35-level-deep
    //     `docs/d1/d2/.../d35` -> preview, apply, and verify ALL SUCCEED (non-matching prefix pruned)!
    let r1b = tmp.path().join("item1b-glob-prefix-pruning");
    init_consumer_repo(&r1b, &["rust-runtime"]);
    write_file(
        &r1b.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*/application\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r1b.join("runtime/crates/demo/application/Cargo.toml"),
        "[package]\nname = \"demo-application\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r1b.join("runtime/crates/demo/application/src/lib.rs"), "");
    let mut deep_docs = r1b.join("runtime/docs");
    for i in 1..=35 {
        deep_docs = deep_docs.join(format!("d{i}"));
    }
    fs::create_dir_all(&deep_docs).unwrap();
    write_file(&deep_docs.join("README.md"), "# deep docs\n");

    let (ok_1b_prev, out_1b_prev, err_1b_prev) = run_hachi(
        &r1b,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_1b_prev,
        "Item 1b preview MUST prune unrelated 35-level docs/ and succeed:\n{out_1b_prev}\n{err_1b_prev}"
    );
    let (ok_1b_app, out_1b_app, err_1b_app) = run_hachi(
        &r1b,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_1b_app,
        "Item 1b apply MUST succeed:\n{out_1b_app}\n{err_1b_app}"
    );
    let (ok_1b_ver, out_1b_ver, _) = run_hachi(
        &r1b,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(ok_1b_ver, "Item 1b verify MUST succeed:\n{out_1b_ver}");

    // 1c. Negative: Post-install directory matching `crates/*/application` WITHOUT Cargo.toml
    //     MUST fail `verify` (no silent ignore of invalid glob matches)!
    fs::create_dir_all(r1b.join("runtime/crates/broken/application")).unwrap();
    let (ok_1c_ver, out_1c_ver, _) = run_hachi(
        &r1b,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_1c_ver,
        "Item 1c existing glob-matched dir lacking Cargo.toml MUST fail verify:\n{out_1c_ver}"
    );
    assert!(
        out_1c_ver.contains("crates/broken/application")
            && out_1c_ver.contains("has no Cargo.toml"),
        "{out_1c_ver}"
    );

    // 1d. Positive: `members = ["crates/shared/*/*"]` where planned directories
    //     `crates/shared/observability/{domain,infrastructure}` DO receive Cargo.toml (while
    //     intermediate `crates/shared` and `crates/shared/observability` do not match) succeeds!
    let r1d = tmp.path().join("item1d-glob-matching-planned-crates");
    init_consumer_repo(&r1d, &["rust-runtime"]);
    write_file(
        &r1d.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/shared/*/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_1d_app, out_1d_app, err_1d_app) = run_hachi(
        &r1d,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_1d_app,
        "Item 1d `members = [\"crates/shared/*/*\"]` MUST succeed:\n{out_1d_app}\n{err_1d_app}"
    );
    let (ok_1d_ver, out_1d_ver, _) = run_hachi(
        &r1d,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(ok_1d_ver, "Item 1d verify MUST succeed:\n{out_1d_ver}");

    // =========================================================================
    // Item 2: Managed `[workspace.dependencies]` preflight & duplicate package-name preflight
    // =========================================================================
    for (label, ws_dep_line) in [
        (
            "domain-wrong-path",
            "shared-observability-domain = { path = \"extra/old\" }",
        ),
        (
            "infra-wrong-path",
            "shared-observability-infrastructure = { path = \"extra/old_infra\" }",
        ),
        (
            "domain-string-version",
            "shared-observability-domain = \"0.1.0\"",
        ),
        (
            "domain-version-and-features",
            "shared-observability-domain = { path = \"crates/shared/observability/domain\", version = \"0.1.0\", features = [\"foo\"] }",
        ),
        (
            "infra-optional-true",
            "shared-observability-infrastructure = { path = \"crates/shared/observability/infrastructure\", optional = true }",
        ),
    ] {
        let r2 = tmp.path().join(format!("item2-ws-dep-{label}"));
        init_consumer_repo(&r2, &["rust-runtime"]);
        write_file(
            &r2.join("runtime/Cargo.toml"),
            &format!(
                "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\n{ws_dep_line}\n"
            ),
        );
        let before = snapshot_tree_digests(&r2);
        let (ok_p, out_p, _) = run_hachi(
            &r2,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-runtime",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_p,
            "Item 2 ({label}) MUST fail preview before writes:\n{out_p}"
        );
        let pj: Value = serde_json::from_str(&out_p).unwrap();
        assert_eq!(
            pj["conflicts"][0]["code"], "workspace_dep_conflict",
            "Item 2 ({label}): {pj}"
        );
        assert_eq!(
            snapshot_tree_digests(&r2),
            before,
            "Item 2 ({label}) MUST make zero disk writes"
        );
    }

    // Item 2b: Duplicate managed package name in unrelated workspace member fails BOTH preview AND verify!
    for (label, dup_pkg_name) in [
        ("dup-domain", "shared-observability-domain"),
        ("dup-infra", "shared-observability-infrastructure"),
    ] {
        let r2dup = tmp.path().join(format!("item2-dup-pkg-{label}"));
        init_consumer_repo(&r2dup, &["rust-runtime"]);
        write_file(
            &r2dup.join("runtime/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"extra/dup\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &r2dup.join("runtime/extra/dup/Cargo.toml"),
            &format!(
                "[package]\nname = \"{dup_pkg_name}\"\nversion.workspace = true\nedition.workspace = true\n"
            ),
        );
        write_file(&r2dup.join("runtime/extra/dup/src/lib.rs"), "");
        let before_dup = snapshot_tree_digests(&r2dup);
        let (ok_dp, out_dp, _) = run_hachi(
            &r2dup,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-runtime",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_dp,
            "Item 2b ({label}) duplicate package name MUST fail preview:\n{out_dp}"
        );
        let dpj: Value = serde_json::from_str(&out_dp).unwrap();
        assert_eq!(
            dpj["conflicts"][0]["code"], "duplicate_package_name",
            "Item 2b ({label}): {dpj}"
        );
        assert_eq!(snapshot_tree_digests(&r2dup), before_dup);

        // Clean install with benign name, then rename `extra/dup` to colliding managed name -> `verify` MUST fail!
        write_file(
            &r2dup.join("runtime/extra/dup/Cargo.toml"),
            "[package]\nname = \"extra-dup\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        let (ok_clean, out_clean, err_clean) = run_hachi(
            &r2dup,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-runtime",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            ok_clean,
            "Item 2b ({label}) clean install failed:\n{out_clean}\n{err_clean}"
        );
        write_file(
            &r2dup.join("runtime/extra/dup/Cargo.toml"),
            &format!(
                "[package]\nname = \"{dup_pkg_name}\"\nversion.workspace = true\nedition.workspace = true\n"
            ),
        );
        let (ok_dv, out_dv, _) = run_hachi(
            &r2dup,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_dv,
            "Item 2b ({label}) post-install duplicate package name MUST fail verify:\n{out_dv}"
        );
        assert!(
            out_dv.contains("duplicate workspace package name"),
            "{out_dv}"
        );

        // Also test post-install tampering of managed `[workspace.dependencies]` fails `verify`!
        write_file(
            &r2dup.join("runtime/extra/dup/Cargo.toml"),
            "[package]\nname = \"extra-dup\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        let ws_clean = fs::read_to_string(r2dup.join("runtime/Cargo.toml")).unwrap();
        let tampered_ws = ws_clean.replace(
            "shared-observability-domain = { path = \"crates/shared/observability/domain\" }",
            "shared-observability-domain = { path = \"crates/shared/observability/domain\", version = \"0.1.0\", features = [\"foo\"] }",
        );
        assert_ne!(tampered_ws, ws_clean);
        write_file(&r2dup.join("runtime/Cargo.toml"), &tampered_ws);
        let (ok_tv, out_tv, _) = run_hachi(
            &r2dup,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_tv,
            "Item 2 ({label}) post-install version/features on managed local dep MUST fail verify:\n{out_tv}"
        );
    }

    // =========================================================================
    // Item 3: Refuse `--workspace-root` reassignment for an already-locked `(target, block_id)`
    // =========================================================================
    let r3 = tmp.path().join("item3-workspace-root-reassignment");
    init_consumer_repo(&r3, &["rust-sdk"]);
    write_file(
        &r3.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r3.join("custom_sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_r3_init, out_r3_init, err_r3_init) = run_hachi(
        &r3,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_r3_init,
        "Item 3 initial install into sdk/ failed:\n{out_r3_init}\n{err_r3_init}"
    );
    let before_reassign = snapshot_tree_digests(&r3);

    // Attempt `--workspace-root custom_sdk` for same `(rust-sdk, rust-observability)` -> MUST fail closed!
    let (ok_r3_re, out_r3_re, _) = run_hachi(
        &r3,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--workspace-root",
            "custom_sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_r3_re,
        "Item 3 reassigning workspace_root MUST fail preview:\n{out_r3_re}"
    );
    let v3_re: Value = serde_json::from_str(&out_r3_re).unwrap();
    assert_eq!(
        v3_re["conflicts"][0]["code"], "workspace_root_conflict",
        "{v3_re}"
    );
    assert_eq!(
        snapshot_tree_digests(&r3),
        before_reassign,
        "Item 3 failed reassignment MUST leave sdk/, custom_sdk/, and blocks.lock.toml untouched"
    );

    // Same workspace_root (`sdk`) additive upgrade (`--feature json`) MUST STILL SUCCEED!
    let (ok_r3_same, out_r3_same, err_r3_same) = run_hachi(
        &r3,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--workspace-root",
            "sdk",
            "--mode",
            "reference",
            "--feature",
            "json",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_r3_same,
        "Item 3 same workspace_root additive upgrade MUST succeed:\n{out_r3_same}\n{err_r3_same}"
    );

    // Verify `sdk/` stays locked and verified: editing `sdk`'s `lib.rs` MUST still fail `verify`!
    let sdk_lib_path = r3.join("sdk/crates/shared/observability/infrastructure/src/lib.rs");
    let orig_sdk_lib = fs::read_to_string(&sdk_lib_path).unwrap();
    write_file(&sdk_lib_path, &format!("{orig_sdk_lib}\n// local edit\n"));
    let (ok_r3_ed, out_r3_ed, _) = run_hachi(
        &r3,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_r3_ed,
        "verify returns ok=true with modified_files=1 on local edit (checked below): {out_r3_ed}"
    );
    let v3_ed: Value = serde_json::from_str(&out_r3_ed).unwrap();
    assert_eq!(
        v3_ed["modified_files"], 1,
        "sdk/ lib.rs edit MUST remain detected by verify: {v3_ed}"
    );
    // And deleting sdk/'s lib.rs MUST fail verify with ok=false!
    fs::remove_file(&sdk_lib_path).unwrap();
    let (ok_r3_del, out_r3_del, _) = run_hachi(
        &r3,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_r3_del,
        "deleting locked sdk/ lib.rs MUST fail verify:\n{out_r3_del}"
    );

    // =========================================================================
    // Item 4: Rust 2021 edition compatibility + legacy `default_features` + `optional = true`
    // =========================================================================

    // 4a. Consumer workspace with `resolver = "2"`, `[workspace.package] edition = "2021"`,
    //     `rust-version = "1.89"` compiles & runs tests cleanly across ALL THREE targets!
    for (target, ws_root) in [
        ("rust-runtime", "runtime"),
        ("rust-sdk", "sdk"),
        ("rust-backend", "backend"),
    ] {
        let r4_2021 = tmp.path().join(format!("item4-edition2021-{target}"));
        init_consumer_repo(&r4_2021, &[target]);
        write_file(
            &r4_2021.join(format!("{ws_root}/Cargo.toml")),
            "[workspace]\nresolver = \"2\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2021\"\nrust-version = \"1.89\"\nlicense = \"Apache-2.0\"\n",
        );
        let (ok_i, out_i, err_i) = run_hachi(
            &r4_2021,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                target,
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            ok_i,
            "Item 4a edition=2021 install on {target} failed:\n{out_i}\n{err_i}"
        );
        let (ok_v, out_v, _) = run_hachi(
            &r4_2021,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            ok_v,
            "Item 4a edition=2021 verify on {target} failed:\n{out_v}"
        );
        // Add an edition-2021 smoke test crate exercising RecordingTelemetry cross-ring eviction
        // (the two loops updated for edition-2021 compatibility), TracingTelemetry, and NoopTelemetry.
        write_file(
            &r4_2021.join(format!("{ws_root}/crates/smoke/infrastructure/Cargo.toml")),
            "[package]\nname = \"smoke-ed2021-infrastructure\"\nversion.workspace = true\nedition.workspace = true\nrust-version.workspace = true\n\n[dependencies]\nshared-observability-domain = { workspace = true }\nshared-observability-infrastructure = { workspace = true }\n",
        );
        write_file(
            &r4_2021.join(format!("{ws_root}/crates/smoke/infrastructure/src/lib.rs")),
            r#"
#[cfg(test)]
mod tests {
    use shared_observability_domain::{
        SpanContext, TelemetryEvent, TelemetryLevel, TelemetryLimits, TelemetryPort,
    };
    use shared_observability_infrastructure::{
        NoopTelemetry, RecordingTelemetry, SubscriberOptions, TracingTelemetry,
        with_captured_tracing,
    };

    #[test]
    fn edition_2021_facade_recording_eviction_and_tracing_work() {
        let sp = SpanContext::new(TelemetryLevel::Info, "ed2021-span-name-long").unwrap();
        let ev = TelemetryEvent::new(TelemetryLevel::Info, "svc", "edition-2021-msg").unwrap();
        let budget = ev.estimated_bytes() + std::mem::size_of::<String>() + sp.name().len();
        let lim = TelemetryLimits::default_limits()
            .with_max_recorded_bytes(budget)
            .unwrap();
        let rec = RecordingTelemetry::with_limits(TelemetryLevel::Info, lim);
        rec.with_span(&sp, &mut || {
            rec.emit(&ev);
            rec.emit(&ev);
        });
        assert!(rec.retained_bytes() <= budget);
        assert!(rec.evicted_events_count() + rec.evicted_spans_count() >= 1);

        let noop = NoopTelemetry::new();
        noop.emit(&ev);
        let tel = TracingTelemetry::new();
        let captured = with_captured_tracing(
            &SubscriberOptions::new().with_default_level(TelemetryLevel::Info),
            || tel.with_span(&sp, &mut || tel.emit(&ev)),
        )
        .unwrap();
        assert!(captured.contains("edition-2021-msg"), "{captured}");
    }
}
"#,
        );
        let ws_ed = fs::read_to_string(r4_2021.join(format!("{ws_root}/Cargo.toml"))).unwrap();
        write_file(
            &r4_2021.join(format!("{ws_root}/Cargo.toml")),
            &ws_ed.replacen(
                "\"crates/shared/observability/infrastructure\"",
                "\"crates/shared/observability/infrastructure\", \"crates/smoke/infrastructure\"",
                1,
            ),
        );
        let cargo_out = Command::new("cargo")
            .current_dir(r4_2021.join(ws_root))
            .args(["test", "--workspace"])
            .output()
            .expect("cargo test edition 2021 workspace");
        assert!(
            cargo_out.status.success(),
            "Item 4a edition=2021 `cargo test --workspace` failed on {target}:\n{}\n{}",
            String::from_utf8_lossy(&cargo_out.stdout),
            String::from_utf8_lossy(&cargo_out.stderr)
        );
    }

    // 4b. Legacy `default_features = false` (underscore spelling) normalizes cleanly without
    //     emitting duplicate keys; installs & verifies cleanly!
    let r4_leg = tmp.path().join("item4-legacy-default-features");
    init_consumer_repo(&r4_leg, &["rust-runtime"]);
    write_file(
        &r4_leg.join("runtime/Cargo.toml"),
        &format!(
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nhachi-observability = {{ git = \"{git_url}\", rev = \"{rev}\", default_features = false }}\n"
        ),
    );
    let (ok_leg_i, out_leg_i, err_leg_i) = run_hachi(
        &r4_leg,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_leg_i,
        "Item 4b legacy default_features=false install MUST succeed:\n{out_leg_i}\n{err_leg_i}"
    );
    let patched_leg = fs::read_to_string(r4_leg.join("runtime/Cargo.toml")).unwrap();
    assert!(
        patched_leg.contains("default-features = false")
            && !patched_leg.contains("default_features"),
        "Item 4b must replace default_features with default-features without duplicates:\n{patched_leg}"
    );
    let (ok_leg_v, out_leg_v, _) = run_hachi(
        &r4_leg,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_leg_v,
        "Item 4b immediate verify after legacy default_features normalization MUST pass:\n{out_leg_v}"
    );

    // 4c. Both spellings (`default-features = false` AND `default_features = false`) simultaneously
    //     MUST fail BOTH `preview` and `verify`!
    let r4_both = tmp.path().join("item4-both-default-features");
    init_consumer_repo(&r4_both, &["rust-runtime"]);
    write_file(
        &r4_both.join("runtime/Cargo.toml"),
        &format!(
            "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nhachi-observability = {{ git = \"{git_url}\", rev = \"{rev}\", default-features = false, default_features = false }}\n"
        ),
    );
    let (ok_both_p, out_both_p, _) = run_hachi(
        &r4_both,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_both_p,
        "Item 4c simultaneous default-features + default_features MUST fail preview:\n{out_both_p}"
    );

    // 4d. `optional = true` (and `optional = false`) on `[workspace.dependencies]` pin fails BOTH preview AND verify!
    for opt_val in ["true", "false"] {
        let r4_opt = tmp.path().join(format!("item4-optional-{opt_val}"));
        init_consumer_repo(&r4_opt, &["rust-runtime"]);
        write_file(
            &r4_opt.join("runtime/Cargo.toml"),
            &format!(
                "[workspace]\nresolver = \"3\"\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nhachi-observability = {{ git = \"{git_url}\", rev = \"{rev}\", default-features = false, optional = {opt_val} }}\n"
            ),
        );
        let before_opt = snapshot_tree_digests(&r4_opt);
        let (ok_opt_p, out_opt_p, _) = run_hachi(
            &r4_opt,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-runtime",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_opt_p,
            "Item 4d optional={opt_val} MUST fail preview:\n{out_opt_p}"
        );
        let opj: Value = serde_json::from_str(&out_opt_p).unwrap();
        assert_eq!(
            opj["conflicts"][0]["code"], "workspace_dep_conflict",
            "{opj}"
        );
        assert_eq!(snapshot_tree_digests(&r4_opt), before_opt);
    }
    // Post-install tampering with `optional = true` MUST fail `verify`!
    let tampered_opt = patched_leg.replace(
        "default-features = false",
        "default-features = false, optional = true",
    );
    write_file(&r4_leg.join("runtime/Cargo.toml"), &tampered_opt);
    let (ok_opt_v, out_opt_v, _) = run_hachi(
        &r4_leg,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_opt_v,
        "Item 4d post-install optional=true MUST fail verify:\n{out_opt_v}"
    );
    assert!(out_opt_v.contains("optional"), "{out_opt_v}");

    // =========================================================================
    // Item 5: Inherited `[workspace.dependencies]` path pins only on actual member edges +
    //         path-based cycle identity
    // =========================================================================

    // 5a. Positive: Unused `helper = { path = "extra/helper" }` (containing `tracing = "0.1"`)
    //     in `[workspace.dependencies]` does NOT block a clean app -> preview, apply, verify ALL PASS!
    let r5a = tmp.path().join("item5a-unused-ws-path-dep");
    init_consumer_repo(&r5a, &["rust-runtime"]);
    write_file(
        &r5a.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nhelper = { path = \"extra/helper\" }\n",
    );
    write_file(
        &r5a.join("runtime/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r5a.join("runtime/crates/app/src/lib.rs"), "");
    write_file(
        &r5a.join("runtime/extra/helper/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    write_file(&r5a.join("runtime/extra/helper/src/lib.rs"), "");

    let (ok_5a_i, out_5a_i, err_5a_i) = run_hachi(
        &r5a,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_5a_i,
        "Item 5a unused workspace path dep MUST NOT block clean app:\n{out_5a_i}\n{err_5a_i}"
    );
    let (ok_5a_v, out_5a_v, _) = run_hachi(
        &r5a,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_5a_v,
        "Item 5a verify with unused workspace path dep MUST pass:\n{out_5a_v}"
    );

    // 5b. Negative: Missing `helper = { path = "extra/missing" }` inherited via `helper = { workspace = true }`
    //     by an app member FAILS both `preview` (zero writes) AND post-install `verify`!
    let r5b = tmp.path().join("item5b-missing-inherited-path-dep");
    init_consumer_repo(&r5b, &["rust-runtime"]);
    write_file(
        &r5b.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nhelper = { path = \"extra/missing\" }\n",
    );
    write_file(
        &r5b.join("runtime/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nhelper = { workspace = true }\n",
    );
    write_file(&r5b.join("runtime/crates/app/src/lib.rs"), "");
    let before_5b = snapshot_tree_digests(&r5b);
    let (ok_5b_p, out_5b_p, _) = run_hachi(
        &r5b,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_5b_p,
        "Item 5b missing inherited workspace path dep MUST fail preview:\n{out_5b_p}"
    );
    let v5b: Value = serde_json::from_str(&out_5b_p).unwrap();
    assert_eq!(v5b["conflicts"][0]["code"], "malformed_manifest", "{v5b}");
    assert_eq!(snapshot_tree_digests(&r5b), before_5b);

    // Also create `extra/missing`, install cleanly, then delete `extra/missing/Cargo.toml` -> `verify` MUST fail!
    write_file(
        &r5b.join("runtime/extra/missing/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r5b.join("runtime/extra/missing/src/lib.rs"), "");
    let (ok_5b_i, out_5b_i, err_5b_i) = run_hachi(
        &r5b,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_5b_i,
        "Item 5b clean install with present inherited path dep failed:\n{out_5b_i}\n{err_5b_i}"
    );
    fs::remove_file(r5b.join("runtime/extra/missing/Cargo.toml")).unwrap();
    let (ok_5b_v, out_5b_v, _) = run_hachi(
        &r5b,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_5b_v,
        "Item 5b deleted inherited path dep Cargo.toml MUST fail verify:\n{out_5b_v}"
    );
    assert!(out_5b_v.contains("extra/missing/Cargo.toml"), "{out_5b_v}");

    // 5c. Positive: Local package named `log` depending on registry
    //     `real-log = { package = "log", version = "0.4" }` PASSES preview, apply, and verify
    //     with ZERO false self-cycle!
    let r5c = tmp.path().join("item5c-local-log-registry-dep");
    init_consumer_repo(&r5c, &["rust-runtime"]);
    write_file(
        &r5c.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/log\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r5c.join("runtime/crates/log/Cargo.toml"),
        "[package]\nname = \"log\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nreal-log = { package = \"log\", version = \"0.4\" }\n",
    );
    write_file(
        &r5c.join("runtime/crates/log/src/lib.rs"),
        "pub fn max_level_name() -> &'static str { real_log::LevelFilter::Info.as_str() }\n",
    );
    let (ok_5c_i, out_5c_i, err_5c_i) = run_hachi(
        &r5c,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_5c_i,
        "Item 5c local `log` crate with registry `real-log` install failed:\n{out_5c_i}\n{err_5c_i}"
    );
    let (ok_5c_v, out_5c_v, _) = run_hachi(
        &r5c,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_5c_v,
        "Item 5c local `log` crate with registry `real-log` MUST pass verify without false self-cycle:\n{out_5c_v}"
    );
    // Validate Cargo workspace metadata (no-deps works strictly offline regardless of cache)
    let meta_out = Command::new("cargo")
        .current_dir(r5c.join("runtime"))
        .args(["metadata", "--format-version", "1", "--no-deps"])
        .output()
        .expect("cargo metadata local log crate");
    assert!(
        meta_out.status.success(),
        "Item 5c cargo metadata failed:\n{}",
        String::from_utf8_lossy(&meta_out.stderr)
    );
}

#[test]
fn cargo_parity_member_promotion_reinstall_owner_wsdot_and_inline_deps() {
    let tmp = TempDir::new("laika-r4-gates");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    let run_cargo_metadata = |ws_dir: &Path| -> (bool, String, String) {
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .output()
            .expect("cargo metadata execution");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    let run_install_prev = |repo: &Path, target: &str, extra: &[&str]| -> (bool, String, String) {
        let mut args = vec![
            "blocks",
            "install",
            "rust-observability",
            "--target",
            target,
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ];
        args.extend_from_slice(extra);
        run_hachi(repo, &args)
    };

    let run_install_apply = |repo: &Path, target: &str, extra: &[&str]| -> (bool, String, String) {
        let mut args = vec![
            "blocks",
            "install",
            "rust-observability",
            "--target",
            target,
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ];
        args.extend_from_slice(extra);
        run_hachi(repo, &args)
    };

    let run_verify = |repo: &Path| -> (bool, String, String) {
        run_hachi(
            repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
    };

    // =========================================================================
    // 1. Nested `crates/target/application` directly using `tracing` is caught
    //    in preview, apply, AND verify (matching `cargo metadata`).
    // =========================================================================
    let r1 = tmp.path().join("r4-1-nested-target-member");
    init_consumer_repo(&r1, &["rust-sdk"]);
    write_file(
        &r1.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*/application\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r1.join("sdk/crates/app/application/Cargo.toml"),
        "[package]\nname = \"app-application\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r1.join("sdk/crates/app/application/src/lib.rs"), "");
    write_file(
        &r1.join("sdk/crates/target/application/Cargo.toml"),
        "[package]\nname = \"target-application\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    write_file(&r1.join("sdk/crates/target/application/src/lib.rs"), "");
    // Root `sdk/target/` build artifacts directory MUST still be ignored.
    fs::create_dir_all(r1.join("sdk/target/debug")).unwrap();

    let (cm1_ok, cm1_out, cm1_err) = run_cargo_metadata(&r1.join("sdk"));
    assert!(cm1_ok, "Cargo metadata failed:\n{cm1_err}");
    assert!(
        cm1_out.contains("\"name\":\"target-application\""),
        "Cargo includes crates/target/application"
    );

    let before_r1 = snapshot_tree_digests(&r1);
    let (ok_1p, out_1p, _) = run_install_prev(&r1, "rust-sdk", &[]);
    assert!(
        !ok_1p,
        "1. crates/target/application using tracing MUST fail preview:\n{out_1p}"
    );
    let v1p: Value = serde_json::from_str(&out_1p).unwrap();
    assert_eq!(v1p["conflicts"][0]["code"], "incompatible_owner", "{v1p}");
    assert!(
        v1p["conflicts"][0]["path"]
            .as_str()
            .unwrap()
            .contains("crates/target/application"),
        "{v1p}"
    );
    let (ok_1a, out_1a, err_1a) = run_install_apply(&r1, "rust-sdk", &[]);
    assert!(
        !ok_1a,
        "1. crates/target/application using tracing MUST fail apply:\n{out_1a}\n{err_1a}"
    );
    assert_eq!(snapshot_tree_digests(&r1), before_r1);

    // Clean install without tracing in crates/target/application, then add tracing -> verify MUST fail!
    write_file(
        &r1.join("sdk/crates/target/application/Cargo.toml"),
        "[package]\nname = \"target-application\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    let (ok_1_clean, out_1_clean, err_1_clean) = run_install_apply(&r1, "rust-sdk", &[]);
    assert!(
        ok_1_clean,
        "1. clean crates/target/application install failed:\n{out_1_clean}\n{err_1_clean}"
    );
    let (ok_1v_clean, out_1v_clean, _) = run_verify(&r1);
    assert!(ok_1v_clean, "1. clean verify failed:\n{out_1v_clean}");

    write_file(
        &r1.join("sdk/crates/target/application/Cargo.toml"),
        "[package]\nname = \"target-application\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    let (ok_1v_bad, out_1v_bad, _) = run_verify(&r1);
    assert!(
        !ok_1v_bad,
        "1. verify MUST catch tracing in crates/target/application:\n{out_1v_bad}"
    );
    assert!(
        out_1v_bad.contains("crates/target/application"),
        "{out_1v_bad}"
    );

    // =========================================================================
    // 2. Literal `[workspace].exclude`: `exclude = ["crates/oth*"]` does NOT
    //    hide `crates/other` (matching Cargo).
    // =========================================================================
    let r2 = tmp.path().join("r4-2-literal-exclude");
    init_consumer_repo(&r2, &["rust-sdk"]);
    write_file(
        &r2.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*/application\"]\nexclude = [\"crates/oth*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r2.join("sdk/crates/other/application/Cargo.toml"),
        "[package]\nname = \"other-application\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    write_file(&r2.join("sdk/crates/other/application/src/lib.rs"), "");

    let (cm2_ok, cm2_out, cm2_err) = run_cargo_metadata(&r2.join("sdk"));
    assert!(cm2_ok, "Cargo metadata failed:\n{cm2_err}");
    assert!(
        cm2_out.contains("\"name\":\"other-application\""),
        "Cargo does NOT expand globs in exclude"
    );

    let before_r2 = snapshot_tree_digests(&r2);
    let (ok_2p, out_2p, _) = run_install_prev(&r2, "rust-sdk", &[]);
    assert!(
        !ok_2p,
        "2. exclude=['crates/oth*'] MUST NOT hide crates/other/application:\n{out_2p}"
    );
    let v2p: Value = serde_json::from_str(&out_2p).unwrap();
    assert_eq!(v2p["conflicts"][0]["code"], "incompatible_owner", "{v2p}");
    assert_eq!(snapshot_tree_digests(&r2), before_r2);

    // Literal `exclude = ["crates/other"]` DOES exclude `crates/other/application` cleanly.
    write_file(
        &r2.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*/application\"]\nexclude = [\"crates/other\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r2.join("sdk/crates/keep/application/Cargo.toml"),
        "[package]\nname = \"keep-application\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r2.join("sdk/crates/keep/application/src/lib.rs"), "");
    let (cm2b_ok, cm2b_out, cm2b_err) = run_cargo_metadata(&r2.join("sdk"));
    assert!(
        cm2b_ok,
        "Cargo metadata literal exclude failed:\n{cm2b_err}"
    );
    assert!(!cm2b_out.contains("\"name\":\"other-application\""));
    assert!(cm2b_out.contains("\"name\":\"keep-application\""));

    let (ok_2b_a, out_2b_a, err_2b_a) = run_install_apply(&r2, "rust-sdk", &[]);
    assert!(
        ok_2b_a,
        "2. literal exclude=['crates/other'] install failed:\n{out_2b_a}\n{err_2b_a}"
    );
    let (ok_2b_v, out_2b_v, _) = run_verify(&r2);
    assert!(ok_2b_v, "2. literal exclude verify failed:\n{out_2b_v}");

    // =========================================================================
    // 3. Character-class negation: `[^x]` includes `x` (literal `^` or `x`),
    //    while `[!x]` excludes `x` (matching Cargo's `glob` crate).
    // =========================================================================
    let r3 = tmp.path().join("r4-3-glob-char-class");
    init_consumer_repo(&r3, &["rust-sdk"]);
    write_file(
        &r3.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/[^x]*/application\", \"crates/app/application\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r3.join("sdk/crates/app/application/Cargo.toml"),
        "[package]\nname = \"app-application\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r3.join("sdk/crates/app/application/src/lib.rs"), "");
    write_file(
        &r3.join("sdk/crates/x/application/Cargo.toml"),
        "[package]\nname = \"x-application\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    write_file(&r3.join("sdk/crates/x/application/src/lib.rs"), "");

    let (cm3a_ok, cm3a_out, cm3a_err) = run_cargo_metadata(&r3.join("sdk"));
    assert!(cm3a_ok, "Cargo metadata [^x] failed:\n{cm3a_err}");
    assert!(
        cm3a_out.contains("\"name\":\"x-application\""),
        "Cargo [^x]* MUST include x"
    );

    let before_r3 = snapshot_tree_digests(&r3);
    let (ok_3a_p, out_3a_p, _) = run_install_prev(&r3, "rust-sdk", &[]);
    assert!(
        !ok_3a_p,
        "3. [^x]* MUST include crates/x/application and catch tracing:\n{out_3a_p}"
    );
    let v3a: Value = serde_json::from_str(&out_3a_p).unwrap();
    assert_eq!(v3a["conflicts"][0]["code"], "incompatible_owner", "{v3a}");
    assert_eq!(snapshot_tree_digests(&r3), before_r3);

    // Switching to `[!x]*` excludes `x`, matching Cargo, so install & verify succeed!
    write_file(
        &r3.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/[!x]*/application\", \"crates/app/application\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (cm3b_ok, cm3b_out, cm3b_err) = run_cargo_metadata(&r3.join("sdk"));
    assert!(cm3b_ok, "Cargo metadata [!x] failed:\n{cm3b_err}");
    assert!(
        !cm3b_out.contains("\"name\":\"x-application\""),
        "Cargo [!x]* MUST exclude x"
    );
    let (ok_3b_a, out_3b_a, err_3b_a) = run_install_apply(&r3, "rust-sdk", &[]);
    assert!(
        ok_3b_a,
        "3. [!x]* install MUST succeed:\n{out_3b_a}\n{err_3b_a}"
    );
    let (ok_3b_v, out_3b_v, _) = run_verify(&r3);
    assert!(ok_3b_v, "3. [!x]* verify MUST succeed:\n{out_3b_v}");

    // =========================================================================
    // 4. Unmatched glob `extras/*` fails closed in preview AND verify, while
    //    a glob matching planned newly-installed members succeeds!
    // =========================================================================
    let r4_unmatched = tmp.path().join("r4-4-unmatched-glob");
    init_consumer_repo(&r4_unmatched, &["rust-sdk"]);
    write_file(
        &r4_unmatched.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\", \"extras/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r4_unmatched.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r4_unmatched.join("sdk/crates/app/src/lib.rs"), "");

    let (cm4_ok, _, _) = run_cargo_metadata(&r4_unmatched.join("sdk"));
    assert!(!cm4_ok, "Cargo rejects unmatched glob extras/*");

    let before_r4u = snapshot_tree_digests(&r4_unmatched);
    let (ok_4u_p, out_4u_p, _) = run_install_prev(&r4_unmatched, "rust-sdk", &[]);
    assert!(
        !ok_4u_p,
        "4. unmatched glob extras/* MUST fail preview:\n{out_4u_p}"
    );
    let v4u: Value = serde_json::from_str(&out_4u_p).unwrap();
    assert_eq!(
        v4u["conflicts"][0]["code"], "workspace_glob_conflict",
        "{v4u}"
    );
    assert!(out_4u_p.contains("extras/*"), "{out_4u_p}");
    assert_eq!(snapshot_tree_digests(&r4_unmatched), before_r4u);

    // Install cleanly without `extras/*`, then add `extras/*` -> verify MUST fail!
    write_file(
        &r4_unmatched.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_4u_a, out_4u_a, err_4u_a) = run_install_apply(&r4_unmatched, "rust-sdk", &[]);
    assert!(ok_4u_a, "4. clean install failed:\n{out_4u_a}\n{err_4u_a}");
    let ws4 = fs::read_to_string(r4_unmatched.join("sdk/Cargo.toml")).unwrap();
    write_file(
        &r4_unmatched.join("sdk/Cargo.toml"),
        &ws4.replacen("\"crates/app\"", "\"crates/app\", \"extras/*\"", 1),
    );
    let (ok_4u_v, out_4u_v, _) = run_verify(&r4_unmatched);
    assert!(
        !ok_4u_v,
        "4. unmatched glob extras/* MUST fail verify:\n{out_4u_v}"
    );
    assert!(out_4u_v.contains("extras/*"), "{out_4u_v}");

    // Positive: glob matching planned newly-installed members (`crates/shared/observability/*`) SUCCEEDS!
    let r4_planned = tmp.path().join("r4-4-planned-glob-match");
    init_consumer_repo(&r4_planned, &["rust-sdk"]);
    write_file(
        &r4_planned.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\", \"crates/shared/observability/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r4_planned.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r4_planned.join("sdk/crates/app/src/lib.rs"), "");
    let (ok_4p_a, out_4p_a, err_4p_a) = run_install_apply(&r4_planned, "rust-sdk", &[]);
    assert!(
        ok_4p_a,
        "4. glob matching planned members MUST succeed:\n{out_4p_a}\n{err_4p_a}"
    );
    let (ok_4p_v, out_4p_v, _) = run_verify(&r4_planned);
    assert!(
        ok_4p_v,
        "4. verify after planned-glob install MUST pass:\n{out_4p_v}"
    );
    let (cm4p_ok, _, cm4p_err) = run_cargo_metadata(&r4_planned.join("sdk"));
    assert!(cm4p_ok, "4. Cargo metadata failed:\n{cm4p_err}");

    // =========================================================================
    // 5. Order-dependent implicit member promotion (`a-ext`/`z-local` AND
    //    `z-ext`/`a-local`) promotes `sdk/hidden` and catches direct `tracing`.
    // =========================================================================
    for (label, ext_dep, local_dep) in [
        ("ext-first", "a-ext", "z-local"),
        ("local-first", "z-ext", "a-local"),
    ] {
        let r5 = tmp.path().join(format!("r4-5-promote-{label}"));
        init_consumer_repo(&r5, &["rust-sdk"]);
        write_file(
            &r5.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &r5.join("sdk/crates/app/Cargo.toml"),
            &format!(
                "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\n{ext_dep} = {{ path = \"../../../vendor/a-ext\" }}\n{local_dep} = {{ path = \"../z-local\" }}\n"
            ),
        );
        write_file(&r5.join("sdk/crates/app/src/lib.rs"), "");
        write_file(
            &r5.join("vendor/a-ext/Cargo.toml"),
            "[package]\nname = \"a-ext\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nhidden = { path = \"../../sdk/hidden\" }\n",
        );
        write_file(&r5.join("vendor/a-ext/src/lib.rs"), "");
        write_file(
            &r5.join("sdk/crates/z-local/Cargo.toml"),
            "[package]\nname = \"z-local\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nhidden = { path = \"../../hidden\" }\n",
        );
        write_file(&r5.join("sdk/crates/z-local/src/lib.rs"), "");
        write_file(
            &r5.join("sdk/hidden/Cargo.toml"),
            "[package]\nname = \"hidden\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ntracing = \"0.1\"\n",
        );
        write_file(&r5.join("sdk/hidden/src/lib.rs"), "");

        let (cm5_ok, cm5_out, cm5_err) = run_cargo_metadata(&r5.join("sdk"));
        assert!(cm5_ok, "5. ({label}) cargo metadata failed:\n{cm5_err}");
        let cm5_json: Value = serde_json::from_str(&cm5_out).unwrap();
        assert!(
            cm5_json["workspace_members"]
                .as_array()
                .unwrap()
                .iter()
                .any(|m| m.as_str().unwrap_or("").contains("hidden")),
            "5. ({label}) Cargo includes sdk/hidden in workspace_members"
        );

        let before_r5 = snapshot_tree_digests(&r5);
        let (ok_5p, out_5p, _) = run_install_prev(&r5, "rust-sdk", &[]);
        assert!(
            !ok_5p,
            "5. ({label}) promoted sdk/hidden tracing MUST fail preview:\n{out_5p}"
        );
        let v5p: Value = serde_json::from_str(&out_5p).unwrap();
        assert_eq!(v5p["conflicts"][0]["code"], "incompatible_owner", "{v5p}");
        assert!(out_5p.contains("sdk/hidden/Cargo.toml"), "{out_5p}");
        assert_eq!(snapshot_tree_digests(&r5), before_r5);

        // Clean install without tracing in sdk/hidden, then add tracing -> verify MUST catch it!
        write_file(
            &r5.join("sdk/hidden/Cargo.toml"),
            "[package]\nname = \"hidden\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        let (ok_5a, out_5a, err_5a) = run_install_apply(&r5, "rust-sdk", &[]);
        assert!(
            ok_5a,
            "5. ({label}) clean install failed:\n{out_5a}\n{err_5a}"
        );
        write_file(
            &r5.join("sdk/hidden/Cargo.toml"),
            "[package]\nname = \"hidden\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ntracing = \"0.1\"\n",
        );
        let (ok_5v, out_5v, _) = run_verify(&r5);
        assert!(
            !ok_5v,
            "5. ({label}) verify MUST catch tracing in promoted sdk/hidden:\n{out_5v}"
        );
        assert!(out_5v.contains("sdk/hidden/Cargo.toml"), "{out_5v}");
    }

    // =========================================================================
    // 6. External non-member `vendor/helper` with missing `[dev-dependencies]`
    //    and `[target.*.dev-dependencies]` succeeds, while missing normal dep on
    //    non-member OR missing dev-dep on real member still fails closed!
    // =========================================================================
    let r6 = tmp.path().join("r4-6-external-dev-dep");
    init_consumer_repo(&r6, &["rust-sdk"]);
    write_file(
        &r6.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r6.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nhelper = { path = \"../../../vendor/helper\" }\n",
    );
    write_file(&r6.join("sdk/crates/app/src/lib.rs"), "");
    write_file(
        &r6.join("vendor/helper/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dev-dependencies]\ntest-data = { path = \"../test-data\" }\n\n[target.\"cfg(unix)\".dev-dependencies]\nunix-data = { path = \"../unix-data\" }\n",
    );
    write_file(&r6.join("vendor/helper/src/lib.rs"), "");

    let (cm6_ok, _, cm6_err) = run_cargo_metadata(&r6.join("sdk"));
    assert!(
        cm6_ok,
        "6. Cargo tolerates missing dev-deps on external non-member:\n{cm6_err}"
    );

    let (ok_6a, out_6a, err_6a) = run_install_apply(&r6, "rust-sdk", &[]);
    assert!(
        ok_6a,
        "6. install with external non-member missing dev-dep MUST succeed:\n{out_6a}\n{err_6a}"
    );
    let (ok_6v, out_6v, _) = run_verify(&r6);
    assert!(
        ok_6v,
        "6. verify with external non-member missing dev-dep MUST succeed:\n{out_6v}"
    );

    // 6b. Missing normal `[dependencies]` on external non-member STILL fails closed!
    write_file(
        &r6.join("vendor/helper/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nmissing-norm = { path = \"../missing-norm\" }\n",
    );
    let (ok_6b_v, out_6b_v, _) = run_verify(&r6);
    assert!(
        !ok_6b_v,
        "6b. missing normal dep on external non-member MUST fail verify:\n{out_6b_v}"
    );

    // 6c. Missing `[dev-dependencies]` on REAL workspace member STILL fails closed!
    write_file(
        &r6.join("vendor/helper/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &r6.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nhelper = { path = \"../../../vendor/helper\" }\n\n[dev-dependencies]\nmissing-dev = { path = \"../missing-dev\" }\n",
    );
    let (ok_6c_v, out_6c_v, _) = run_verify(&r6);
    assert!(
        !ok_6c_v,
        "6c. missing dev-dep on real member MUST fail verify:\n{out_6c_v}"
    );

    // =========================================================================
    // 7. Edited managed `Cargo.toml` (`# local notes`) records edit on verify
    //    AND refuses reapply (`install` preview + apply) with ZERO writes!
    // =========================================================================
    let r7 = tmp.path().join("r4-7-edited-cargo-toml");
    init_consumer_repo(&r7, &["rust-sdk"]);
    write_file(
        &r7.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r7.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r7.join("sdk/crates/app/src/lib.rs"), "");

    let (ok_7_init, out_7_init, err_7_init) = run_install_apply(&r7, "rust-sdk", &[]);
    assert!(
        ok_7_init,
        "7. initial install failed:\n{out_7_init}\n{err_7_init}"
    );
    let dom_cargo_path = r7.join("sdk/crates/shared/observability/domain/Cargo.toml");
    let lock_path = r7.join(".hachi/blocks.lock.toml");
    let lock_before = fs::read_to_string(&lock_path).unwrap();
    let edited_dom = format!(
        "{}\n# local notes\n",
        fs::read_to_string(&dom_cargo_path).unwrap()
    );
    write_file(&dom_cargo_path, &edited_dom);

    let (ok_7v, out_7v, _) = run_verify(&r7);
    let v7: Value = serde_json::from_str(&out_7v).unwrap();
    assert!(ok_7v, "7. verify should stay ok with local edit:\n{out_7v}");
    assert_eq!(v7["modified_files"], 1, "{v7}");
    assert_eq!(v7["wiring_drift_count"], 0, "{v7}");

    let snap_before_reinstall = snapshot_tree_digests(&r7);
    let (ok_7_rp, out_7_rp, _) = run_install_prev(&r7, "rust-sdk", &[]);
    assert!(
        !ok_7_rp,
        "7. reinstall preview MUST refuse edited managed Cargo.toml:\n{out_7_rp}"
    );
    let v7_rp: Value = serde_json::from_str(&out_7_rp).unwrap();
    assert_eq!(v7_rp["conflicts"][0]["code"], "locally_modified", "{v7_rp}");
    let (ok_7_ra, out_7_ra, err_7_ra) = run_install_apply(&r7, "rust-sdk", &[]);
    assert!(
        !ok_7_ra,
        "7. reinstall apply MUST refuse edited managed Cargo.toml:\n{out_7_ra}\n{err_7_ra}"
    );
    assert_eq!(
        snapshot_tree_digests(&r7),
        snap_before_reinstall,
        "7. refused reinstall MUST perform zero writes"
    );
    assert_eq!(
        fs::read_to_string(&lock_path).unwrap(),
        lock_before,
        "7. lockfile MUST remain unchanged"
    );
    // Subsequent verify still passes with exact edit recorded!
    let (ok_7v2, out_7v2, _) = run_verify(&r7);
    assert!(
        ok_7v2,
        "7. verify after refused reinstall failed:\n{out_7v2}"
    );

    // =========================================================================
    // 8. Pristine managed `Cargo.toml` + adding `license = "MIT"` to
    //    `[workspace.package]` fails verify, then reapply regenerates both
    //    pristine Cargo.toml files and updates lock hashes so verify passes!
    // =========================================================================
    let r8 = tmp.path().join("r4-8-workspace-license-regen");
    init_consumer_repo(&r8, &["rust-sdk"]);
    write_file(
        &r8.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r8.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r8.join("sdk/crates/app/src/lib.rs"), "");

    let (ok_8_init, out_8_init, err_8_init) = run_install_apply(&r8, "rust-sdk", &[]);
    assert!(
        ok_8_init,
        "8. initial install failed:\n{out_8_init}\n{err_8_init}"
    );
    let ws8 = fs::read_to_string(r8.join("sdk/Cargo.toml")).unwrap();
    write_file(
        &r8.join("sdk/Cargo.toml"),
        &ws8.replacen(
            "rust-version = \"1.89\"\n",
            "rust-version = \"1.89\"\nlicense = \"MIT\"\n",
            1,
        ),
    );
    let (ok_8v_drift, out_8v_drift, _) = run_verify(&r8);
    assert!(
        !ok_8v_drift,
        "8. verify MUST fail after adding [workspace.package].license:\n{out_8v_drift}"
    );

    let (ok_8_regen, out_8_regen, err_8_regen) = run_install_apply(&r8, "rust-sdk", &[]);
    assert!(
        ok_8_regen,
        "8. reapply on pristine Cargo.toml MUST regenerate cleanly:\n{out_8_regen}\n{err_8_regen}"
    );
    let dom8 =
        fs::read_to_string(r8.join("sdk/crates/shared/observability/domain/Cargo.toml")).unwrap();
    let inf8 =
        fs::read_to_string(r8.join("sdk/crates/shared/observability/infrastructure/Cargo.toml"))
            .unwrap();
    assert!(dom8.contains("license.workspace = true"), "{dom8}");
    assert!(inf8.contains("license.workspace = true"), "{inf8}");

    let (ok_8v_clean, out_8v_clean, _) = run_verify(&r8);
    let v8_clean: Value = serde_json::from_str(&out_8v_clean).unwrap();
    assert!(
        ok_8v_clean,
        "8. immediate verify after regeneration MUST pass:\n{out_8v_clean}"
    );
    assert_eq!(v8_clean["modified_files"], 0, "{v8_clean}");
    assert_eq!(v8_clean["wiring_drift_count"], 0, "{v8_clean}");

    // =========================================================================
    // 9. `features = []` on a managed workspace path dep is rejected
    //    consistently by BOTH `verify` AND `reinstall`!
    // =========================================================================
    let ws9 = fs::read_to_string(r8.join("sdk/Cargo.toml")).unwrap();
    let tampered_ws9 = ws9.replacen(
        "{ path = \"crates/shared/observability/domain\" }",
        "{ path = \"crates/shared/observability/domain\", features = [] }",
        1,
    );
    assert_ne!(ws9, tampered_ws9, "9. failed to inject features = []");
    write_file(&r8.join("sdk/Cargo.toml"), &tampered_ws9);

    let (ok_9v, out_9v, _) = run_verify(&r8);
    assert!(
        !ok_9v,
        "9. verify MUST reject features = [] on managed workspace path dep:\n{out_9v}"
    );
    assert!(out_9v.contains("features"), "{out_9v}");

    let snap_before_9 = snapshot_tree_digests(&r8);
    let (ok_9p, out_9p, _) = run_install_prev(&r8, "rust-sdk", &[]);
    assert!(
        !ok_9p,
        "9. reinstall preview MUST reject features = [] with workspace_dep_conflict:\n{out_9p}"
    );
    let v9p: Value = serde_json::from_str(&out_9p).unwrap();
    assert_eq!(
        v9p["conflicts"][0]["code"], "workspace_dep_conflict",
        "{v9p}"
    );
    assert_eq!(snapshot_tree_digests(&r8), snap_before_9);

    // =========================================================================
    // 10. Seeded `[owners.observability-infrastructure]` with unrelated
    //     `crate_path`/`package`, `owns_external = []`, and no `block_id` is
    //     refused BEFORE any writes (`owner_registry_conflict`).
    // =========================================================================
    let r10 = tmp.path().join("r4-10-owner-collision");
    init_consumer_repo(&r10, &["rust-sdk"]);
    write_file(
        &r10.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r10.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r10.join("sdk/crates/app/src/lib.rs"), "");
    write_file(
        &r10.join("sdk/dependency-owners.toml"),
        "[owners.observability-infrastructure]\ncrate_path = \"crates/app\"\npackage = \"application\"\nowns_external = []\n",
    );

    let before_r10 = snapshot_tree_digests(&r10);
    let (ok_10p, out_10p, _) = run_install_prev(&r10, "rust-sdk", &[]);
    assert!(
        !ok_10p,
        "10. unrelated [owners.observability-infrastructure] MUST fail preview:\n{out_10p}"
    );
    let v10p: Value = serde_json::from_str(&out_10p).unwrap();
    assert_eq!(
        v10p["conflicts"][0]["code"], "owner_registry_conflict",
        "{v10p}"
    );
    let (ok_10a, out_10a, err_10a) = run_install_apply(&r10, "rust-sdk", &[]);
    assert!(
        !ok_10a,
        "10. unrelated [owners.observability-infrastructure] MUST fail apply:\n{out_10a}\n{err_10a}"
    );
    assert_eq!(snapshot_tree_digests(&r10), before_r10);

    // =========================================================================
    // 11. `--workspace-root .` works seamlessly end-to-end (preview -> apply
    //     -> verify -> `cargo metadata`) when running the compiled `hachi`
    //     binary with `current_dir` set and `--workspace-root .` for BOTH
    //     plain members and glob `crates/*` (with `exclude = ["crates/shared"]`),
    //     while bare `members = ["crates/*"]` fails closed at preview cleanly!
    // =========================================================================
    let run_hachi_cwd = |repo: &Path, args: &[&str]| -> (bool, String, String) {
        let out = Command::new(hachi_bin())
            .current_dir(repo)
            .env("HACHI_LOCAL_PATH", stack_root())
            .arg("--offline")
            .args(args)
            .output()
            .expect("hachi cwd execution");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // 11a. Plain members at `--workspace-root .`
    let r11_plain = tmp.path().join("r4-11a-wsdot-plain");
    init_consumer_repo(&r11_plain, &["rust-sdk"]);
    write_file(
        &r11_plain.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r11_plain.join("crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r11_plain.join("crates/app/src/lib.rs"), "");

    let (ok_11a_p, out_11a_p, err_11a_p) = run_hachi_cwd(
        &r11_plain,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--workspace-root",
            ".",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_11a_p,
        "11a. --workspace-root . plain preview failed:\n{out_11a_p}\n{err_11a_p}"
    );
    let plan_11a: Value = serde_json::from_str(&out_11a_p).unwrap();
    for op in plan_11a["operations"].as_array().unwrap() {
        let p = op["path"].as_str().unwrap();
        assert!(
            !p.starts_with("./"),
            "11a. op path must be canonical without leading './': {p}"
        );
    }

    let (ok_11a_a, out_11a_a, err_11a_a) = run_hachi_cwd(
        &r11_plain,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--workspace-root",
            ".",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_11a_a,
        "11a. --workspace-root . plain apply failed:\n{out_11a_a}\n{err_11a_a}"
    );
    let (ok_11a_v, out_11a_v, err_11a_v) = run_hachi_cwd(
        &r11_plain,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_11a_v,
        "11a. --workspace-root . plain verify failed:\n{out_11a_v}\n{err_11a_v}"
    );
    let (cm11a_ok, _, cm11a_err) = run_cargo_metadata(&r11_plain);
    assert!(cm11a_ok, "11a. cargo metadata failed:\n{cm11a_err}");

    // 11b. Bare `members = ["crates/*"]` at `--workspace-root .` fails closed at preview
    //      with `workspace_glob_conflict` (never false-green preview + PRECONDITION_FAILED apply).
    let r11_bare_glob = tmp.path().join("r4-11b-wsdot-bare-glob");
    init_consumer_repo(&r11_bare_glob, &["rust-sdk"]);
    write_file(
        &r11_bare_glob.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r11_bare_glob.join("crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r11_bare_glob.join("crates/app/src/lib.rs"), "");

    let before_11b = snapshot_tree_digests(&r11_bare_glob);
    let (ok_11b_p, out_11b_p, _) = run_hachi_cwd(
        &r11_bare_glob,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--workspace-root",
            ".",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_11b_p,
        "11b. bare crates/* at --workspace-root . MUST fail preview cleanly:\n{out_11b_p}"
    );
    let v11b: Value = serde_json::from_str(&out_11b_p).unwrap();
    assert_eq!(
        v11b["conflicts"][0]["code"], "workspace_glob_conflict",
        "{v11b}"
    );
    assert_eq!(snapshot_tree_digests(&r11_bare_glob), before_11b);

    // 11c. `members = ["crates/*"]` with `exclude = ["crates/shared"]` at `--workspace-root .`
    //      succeeds end-to-end: preview -> apply -> verify -> `cargo metadata`!
    write_file(
        &r11_bare_glob.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\nexclude = [\"crates/shared\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_11c_a, out_11c_a, err_11c_a) = run_hachi_cwd(
        &r11_bare_glob,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--workspace-root",
            ".",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_11c_a,
        "11c. --workspace-root . crates/* + exclude=['crates/shared'] apply failed:\n{out_11c_a}\n{err_11c_a}"
    );
    let (ok_11c_v, out_11c_v, err_11c_v) = run_hachi_cwd(
        &r11_bare_glob,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_11c_v,
        "11c. --workspace-root . crates/* verify failed:\n{out_11c_v}\n{err_11c_v}"
    );
    let (cm11c_ok, _, cm11c_err) = run_cargo_metadata(&r11_bare_glob);
    assert!(cm11c_ok, "11c. cargo metadata failed:\n{cm11c_err}");

    // =========================================================================
    // 12. Valid inline `[workspace] dependencies = {}` (empty AND non-empty)
    //     works through preview -> apply -> verify -> `cargo metadata`!
    // =========================================================================
    for (label, deps_line, expect_serde) in [
        ("empty", "dependencies = {}", false),
        ("non-empty", "dependencies = { serde = \"1\" }", true),
    ] {
        let r12 = tmp.path().join(format!("r4-12-inline-deps-{label}"));
        init_consumer_repo(&r12, &["rust-sdk"]);
        write_file(
            &r12.join("sdk/Cargo.toml"),
            &format!(
                "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n{deps_line}\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n"
            ),
        );
        write_file(
            &r12.join("sdk/crates/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&r12.join("sdk/crates/app/src/lib.rs"), "");

        let (ok_12p, out_12p, err_12p) = run_install_prev(&r12, "rust-sdk", &[]);
        assert!(
            ok_12p,
            "12. ({label}) inline dependencies preview failed:\n{out_12p}\n{err_12p}"
        );
        let (ok_12a, out_12a, err_12a) = run_install_apply(&r12, "rust-sdk", &[]);
        assert!(
            ok_12a,
            "12. ({label}) inline dependencies apply failed:\n{out_12a}\n{err_12a}"
        );
        let patched_12 = fs::read_to_string(r12.join("sdk/Cargo.toml")).unwrap();
        if expect_serde {
            assert!(
                patched_12.contains("serde = \"1\""),
                "12. ({label}) existing inline dep must be preserved:\n{patched_12}"
            );
        }
        let (ok_12v, out_12v, _) = run_verify(&r12);
        assert!(
            ok_12v,
            "12. ({label}) inline dependencies verify failed:\n{out_12v}"
        );
        let (cm12_ok, _, cm12_err) = run_cargo_metadata(&r12.join("sdk"));
        assert!(
            cm12_ok,
            "12. ({label}) cargo metadata failed on emitted inline Cargo.toml:\n{cm12_err}\n{patched_12}"
        );
    }
}

#[test]
fn overlapping_lock_keys_refused_in_preflight_and_verify_while_disjoint_roots_and_reapply_pass() {
    let tmp = TempDir::new("lock-key-overlap");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    let repo = tmp.path().join("dual-target-repo");
    init_consumer_repo(&repo, &["rust-sdk", "rust-runtime"]);
    for ws in ["sdk", "runtime"] {
        write_file(
            &repo.join(format!("{ws}/Cargo.toml")),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &repo.join(format!("{ws}/crates/app/Cargo.toml")),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&repo.join(format!("{ws}/crates/app/src/lib.rs")), "");
    }

    // 1. Install `rust-observability` for `rust-sdk` in `sdk` (default features).
    let (ok_init, out_init, err_init) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_init,
        "initial sdk install failed:\n{out_init}\n{err_init}"
    );

    // 2. Refuse installing `rust-runtime` into the SAME `--workspace-root sdk` (with `--feature json`,
    //    identical default features, or unnormalized `./sdk/`) in BOTH preview and apply with ZERO writes.
    let before_overlap = snapshot_tree_digests(&repo);
    for (label, extra_args) in [
        (
            "different-features",
            vec!["--workspace-root", "sdk", "--feature", "json"],
        ),
        ("identical-features", vec!["--workspace-root", "sdk"]),
        ("unnormalized-root", vec!["--workspace-root", "./sdk/"]),
    ] {
        let mut prev_args = vec![
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ];
        prev_args.extend_from_slice(&extra_args);
        let (ok_p, out_p, _) = run_hachi(&repo, &prev_args);
        assert!(
            !ok_p,
            "{label}: overlapping lock key preview MUST fail:\n{out_p}"
        );
        let vp: Value = serde_json::from_str(&out_p).unwrap();
        assert!(
            vp["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["code"] == "managed_path_overlap"),
            "{label}: expected managed_path_overlap conflict:\n{vp}"
        );

        let mut apply_args = prev_args.clone();
        apply_args.push("--approve");
        let (ok_a, out_a, err_a) = run_hachi(&repo, &apply_args);
        assert!(
            !ok_a,
            "{label}: overlapping lock key apply MUST fail:\n{out_a}\n{err_a}"
        );
        assert_eq!(
            snapshot_tree_digests(&repo),
            before_overlap,
            "{label}: rejected overlapping install must write zero files"
        );
    }

    // 3. Hand-crafted duplicate overlapping lock row (even with identical features/files) MUST fail `verify`!
    let lock_path = repo.join(".hachi/blocks.lock.toml");
    let original_lock = fs::read_to_string(&lock_path).unwrap();
    let cloned_row = original_lock
        .split("[blocks.\"rust-sdk::rust-observability\"]")
        .nth(1)
        .expect("rust-sdk lock section")
        .replace(
            "rust-sdk::rust-observability",
            "rust-runtime::rust-observability",
        )
        .replace("target = \"rust-sdk\"", "target = \"rust-runtime\"");
    let duplicated_lock =
        format!("{original_lock}\n[blocks.\"rust-runtime::rust-observability\"]{cloned_row}");
    write_file(&lock_path, &duplicated_lock);

    let (ok_dup_v, out_dup_v, _) = run_hachi(
        &repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_dup_v,
        "overlapping lock rows with identical features MUST fail verify:\n{out_dup_v}"
    );
    let v_dup: Value = serde_json::from_str(&out_dup_v).unwrap();
    assert_eq!(v_dup["ok"], false, "{v_dup}");
    assert!(
        v_dup["wiring_drift_count"].as_u64().unwrap_or(0) > 0,
        "expected wiring_drift_count > 0 for overlapping lock rows:\n{v_dup}"
    );
    assert!(
        out_dup_v.contains("managed path overlap"),
        "expected managed path overlap diagnostic:\n{out_dup_v}"
    );

    // Restore clean lock and verify positive controls:
    // (a) disjoint workspace root (`runtime`) succeeds & verifies cleanly;
    // (b) same-key reapply (`rust-sdk` in `sdk` with `--feature json`) succeeds & verifies cleanly.
    write_file(&lock_path, &original_lock);

    let (ok_rt, out_rt, err_rt) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--workspace-root",
            "runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_rt,
        "disjoint workspace root install must succeed:\n{out_rt}\n{err_rt}"
    );

    let (ok_reapply, out_reapply, err_reapply) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--workspace-root",
            "sdk",
            "--mode",
            "reference",
            "--feature",
            "json",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_reapply,
        "same-key reapply with --feature json must succeed:\n{out_reapply}\n{err_reapply}"
    );

    let (ok_final_v, out_final_v, err_final_v) = run_hachi(
        &repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_final_v,
        "verify must pass with disjoint roots + reapplied sdk block:\n{out_final_v}\n{err_final_v}"
    );
}

#[test]
fn external_workspace_opt_in_and_root_target_glob_members_caught_across_preview_apply_and_verify() {
    let tmp = TempDir::new("undiscovered-owners");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    let run_cargo_metadata = |ws_dir: &Path| -> (bool, String, String) {
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .output()
            .expect("cargo metadata");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // Part A: Outside `tools` crate with `[package].workspace = "../sdk"` reached via normal dep
    //         AND via dev dep MUST be discovered as an actual workspace member (catching `tracing`),
    //         while without `workspace = "../sdk"` it remains external.
    for (dep_section, label) in [
        ("dependencies", "normal-dep"),
        ("dev-dependencies", "dev-dep"),
    ] {
        let repo = tmp.path().join(format!("optin-{label}"));
        init_consumer_repo(&repo, &["rust-sdk"]);
        write_file(
            &repo.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &repo.join("sdk/app/Cargo.toml"),
            &format!(
                "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[{dep_section}]\ntools = {{ path = \"../../tools\" }}\n"
            ),
        );
        write_file(&repo.join("sdk/app/src/lib.rs"), "");
        write_file(
            &repo.join("tools/Cargo.toml"),
            "[package]\nname = \"tools\"\nversion = \"0.1.0\"\nedition = \"2024\"\nworkspace = \"../sdk\"\n\n[dependencies]\ntracing = \"0.1\"\n",
        );
        write_file(&repo.join("tools/src/lib.rs"), "");

        let (cm_ok, cm_out, cm_err) = run_cargo_metadata(&repo.join("sdk"));
        assert!(cm_ok, "{label}: cargo metadata failed:\n{cm_err}");
        assert!(
            cm_out.contains("tools#0.1.0") || cm_out.contains("tools#tools@0.1.0"),
            "{label}: cargo metadata must include opted-in outside crate `tools`:\n{cm_out}"
        );

        let before = snapshot_tree_digests(&repo);
        let (ok_p, out_p, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_p,
            "{label}: opted-in outside member using tracing MUST fail preview:\n{out_p}"
        );
        let vp: Value = serde_json::from_str(&out_p).unwrap();
        assert_eq!(vp["conflicts"][0]["code"], "incompatible_owner", "{vp}");

        let (ok_a, out_a, err_a) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_a,
            "{label}: opted-in outside member using tracing MUST fail apply:\n{out_a}\n{err_a}"
        );
        assert_eq!(snapshot_tree_digests(&repo), before);

        // Remove `tracing` -> install & verify pass -> re-add `tracing` -> post-install verify fails!
        write_file(
            &repo.join("tools/Cargo.toml"),
            "[package]\nname = \"tools\"\nversion = \"0.1.0\"\nedition = \"2024\"\nworkspace = \"../sdk\"\n",
        );
        let (ok_clean_a, out_clean_a, err_clean_a) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            ok_clean_a,
            "{label}: clean opted-in tools install failed:\n{out_clean_a}\n{err_clean_a}"
        );
        let (ok_clean_v, out_clean_v, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            ok_clean_v,
            "{label}: clean opted-in tools verify failed:\n{out_clean_v}"
        );

        write_file(
            &repo.join("tools/Cargo.toml"),
            "[package]\nname = \"tools\"\nversion = \"0.1.0\"\nedition = \"2024\"\nworkspace = \"../sdk\"\n\n[dependencies]\ntracing = \"0.1\"\n",
        );
        let (ok_drift_v, out_drift_v, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_drift_v,
            "{label}: post-install tracing added to opted-in tools MUST fail verify:\n{out_drift_v}"
        );
    }

    // Positive control: WITHOUT `[package].workspace = "../sdk"`, `tools` stays external (non-member).
    let ext_repo = tmp.path().join("external-without-optin");
    init_consumer_repo(&ext_repo, &["rust-sdk"]);
    write_file(
        &ext_repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &ext_repo.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ntools = { path = \"../../tools\" }\n",
    );
    write_file(&ext_repo.join("sdk/app/src/lib.rs"), "");
    write_file(
        &ext_repo.join("tools/Cargo.toml"),
        "[package]\nname = \"tools\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    write_file(&ext_repo.join("tools/src/lib.rs"), "");

    let (cm_ext_ok, cm_ext_out, cm_ext_err) = run_cargo_metadata(&ext_repo.join("sdk"));
    assert!(
        cm_ext_ok,
        "external control cargo metadata failed:\n{cm_ext_err}"
    );
    let cm_ext_json: Value = serde_json::from_str(&cm_ext_out).unwrap();
    assert_eq!(
        cm_ext_json["workspace_members"].as_array().unwrap().len(),
        1,
        "without workspace='../sdk', tools must not be a workspace member:\n{cm_ext_out}"
    );
    let (ok_ext_a, out_ext_a, err_ext_a) = run_hachi(
        &ext_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ext_a,
        "external non-member tools using tracing must not block install:\n{out_ext_a}\n{err_ext_a}"
    );
    let (ok_ext_v, out_ext_v, _) = run_hachi(
        &ext_repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(ok_ext_v, "external control verify failed:\n{out_ext_v}");

    // Part B: Root-level `members = ["*/application"]` matching `target/application` using
    //         `tracing` MUST be caught in preview, apply, AND verify, while `target/debug` is
    //         pruned cleanly without unbounded traversal.
    let target_repo = tmp.path().join("root-target-application");
    init_consumer_repo(&target_repo, &["rust-sdk"]);
    write_file(
        &target_repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"*/application\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &target_repo.join("sdk/app/application/Cargo.toml"),
        "[package]\nname = \"app-application\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&target_repo.join("sdk/app/application/src/lib.rs"), "");
    write_file(
        &target_repo.join("sdk/target/application/Cargo.toml"),
        "[package]\nname = \"target-application\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    write_file(&target_repo.join("sdk/target/application/src/lib.rs"), "");
    // Seed a deep `target/debug` subtree that would trip MAX_GLOB_DEPTH if not pruned by prefix!
    let mut deep_debug = target_repo.join("sdk/target/debug");
    for i in 1..=35 {
        deep_debug = deep_debug.join(format!("d{i}"));
    }
    fs::create_dir_all(&deep_debug).unwrap();

    let (cm_t_ok, cm_t_out, cm_t_err) = run_cargo_metadata(&target_repo.join("sdk"));
    assert!(
        cm_t_ok,
        "target/application cargo metadata failed:\n{cm_t_err}"
    );
    assert!(
        cm_t_out.contains("target-application"),
        "cargo metadata must include sdk/target/application:\n{cm_t_out}"
    );

    let before_t = snapshot_tree_digests(&target_repo);
    let (ok_tp, out_tp, _) = run_hachi(
        &target_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_tp,
        "target/application using tracing MUST fail preview:\n{out_tp}"
    );
    let vtp: Value = serde_json::from_str(&out_tp).unwrap();
    assert_eq!(vtp["conflicts"][0]["code"], "incompatible_owner", "{vtp}");

    let (ok_ta, out_ta, err_ta) = run_hachi(
        &target_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_ta,
        "target/application using tracing MUST fail apply:\n{out_ta}\n{err_ta}"
    );
    assert_eq!(snapshot_tree_digests(&target_repo), before_t);

    // Remove tracing -> install & verify pass (proving target/debug was pruned cleanly!) -> re-add tracing -> verify fails!
    write_file(
        &target_repo.join("sdk/target/application/Cargo.toml"),
        "[package]\nname = \"target-application\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    let (ok_tc_a, out_tc_a, err_tc_a) = run_hachi(
        &target_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_tc_a,
        "clean target/application with deep target/debug must install cleanly:\n{out_tc_a}\n{err_tc_a}"
    );
    let (ok_tc_v, out_tc_v, _) = run_hachi(
        &target_repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_tc_v,
        "clean target/application verify failed:\n{out_tc_v}"
    );

    write_file(
        &target_repo.join("sdk/target/application/Cargo.toml"),
        "[package]\nname = \"target-application\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    let (ok_td_v, out_td_v, _) = run_hachi(
        &target_repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_td_v,
        "post-install tracing in target/application MUST fail verify:\n{out_td_v}"
    );
}

#[test]
fn verify_rejects_broken_required_edges_and_edition_2015_while_allowing_comments_and_modern_editions()
 {
    let tmp = TempDir::new("required-edges-and-edition");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    // Part A: Broken required edges (`optional = true` / invalid `optional`) fail verify with
    //         `wiring_drift_count > 0`, while comment-only edits stay `ok = true, modified_files = 1, wiring_drift_count = 0`.
    let repo = tmp.path().join("required-edges");
    init_consumer_repo(&repo, &["rust-sdk"]);
    write_file(
        &repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo.join("sdk/crates/app/src/lib.rs"), "");

    let (ok_a, out_a, err_a) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(ok_a, "initial install failed:\n{out_a}\n{err_a}");

    let infra_cargo_path = repo.join("sdk/crates/shared/observability/infrastructure/Cargo.toml");
    let orig_infra_cargo = fs::read_to_string(&infra_cargo_path).unwrap();

    for (label, from, to) in [
        (
            "optional-ref-pkg",
            "hachi-observability = { workspace = true }",
            "hachi-observability = { workspace = true, optional = true }",
        ),
        (
            "optional-domain-pkg",
            "shared-observability-domain = { workspace = true }",
            "shared-observability-domain = { workspace = true, optional = true }",
        ),
        (
            "non-bool-optional",
            "hachi-observability = { workspace = true }",
            "hachi-observability = { workspace = true, optional = \"yes\" }",
        ),
    ] {
        assert!(
            orig_infra_cargo.contains(from),
            "{label}: expected '{from}' in generated Cargo.toml:\n{orig_infra_cargo}"
        );
        write_file(&infra_cargo_path, &orig_infra_cargo.replace(from, to));
        let (ok_v, out_v, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_v,
            "{label}: broken required edge MUST fail verify:\n{out_v}"
        );
        let vv: Value = serde_json::from_str(&out_v).unwrap();
        assert_eq!(vv["ok"], false, "{label}: {vv}");
        assert!(
            vv["wiring_drift_count"].as_u64().unwrap_or(0) > 0,
            "{label}: expected wiring_drift_count > 0:\n{vv}"
        );
        let cargo_chk = Command::new("cargo")
            .current_dir(repo.join("sdk"))
            .args(["check", "--workspace"])
            .output()
            .expect("cargo check broken required edge");
        assert!(
            !cargo_chk.status.success(),
            "{label}: cargo check must also fail on broken required edge"
        );
    }

    // Comment-only edit stays informational (`ok = true, modified_files = 1, wiring_drift_count = 0`)
    // and still compiles cleanly with `cargo check --workspace`.
    write_file(
        &infra_cargo_path,
        &format!("# local notes\n{orig_infra_cargo}"),
    );
    let (ok_comment_v, out_comment_v, err_comment_v) = run_hachi(
        &repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_comment_v,
        "comment-only edit must pass verify:\n{out_comment_v}\n{err_comment_v}"
    );
    let vc: Value = serde_json::from_str(&out_comment_v).unwrap();
    assert_eq!(vc["ok"], true, "{vc}");
    assert_eq!(vc["modified_files"], 1, "{vc}");
    assert_eq!(vc["wiring_drift_count"], 0, "{vc}");
    let cargo_chk_comment = Command::new("cargo")
        .current_dir(repo.join("sdk"))
        .args(["check", "--workspace"])
        .output()
        .expect("cargo check comment-only edit");
    assert!(
        cargo_chk_comment.status.success(),
        "comment-only edit must compile:\n{}",
        String::from_utf8_lossy(&cargo_chk_comment.stderr)
    );

    // Part B: `[workspace.package] edition = "2015"` fails `install` preflight AND `verify`,
    //         while `"2018"` and `"2021"` pass `install`, `verify`, and `cargo metadata`.
    let ed15_repo = tmp.path().join("edition-2015");
    init_consumer_repo(&ed15_repo, &["rust-sdk"]);
    write_file(
        &ed15_repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2015\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &ed15_repo.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&ed15_repo.join("sdk/crates/app/src/lib.rs"), "");

    let before_ed15 = snapshot_tree_digests(&ed15_repo);
    let (ok_15p, out_15p, _) = run_hachi(
        &ed15_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_15p,
        "edition 2015 MUST fail install preview:\n{out_15p}"
    );
    let v15p: Value = serde_json::from_str(&out_15p).unwrap();
    assert_eq!(
        v15p["conflicts"][0]["code"], "unsupported_workspace_edition",
        "{v15p}"
    );
    let (ok_15a, out_15a, err_15a) = run_hachi(
        &ed15_repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_15a,
        "edition 2015 MUST fail install apply:\n{out_15a}\n{err_15a}"
    );
    assert_eq!(snapshot_tree_digests(&ed15_repo), before_ed15);

    for edition in ["2018", "2021"] {
        let ed_repo = tmp.path().join(format!("edition-{edition}"));
        init_consumer_repo(&ed_repo, &["rust-sdk"]);
        write_file(
            &ed_repo.join("sdk/Cargo.toml"),
            &format!(
                "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"{edition}\"\nrust-version = \"1.89\"\n"
            ),
        );
        write_file(
            &ed_repo.join("sdk/crates/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&ed_repo.join("sdk/crates/app/src/lib.rs"), "");

        let (ok_eda, out_eda, err_eda) = run_hachi(
            &ed_repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            ok_eda,
            "edition {edition} install must pass:\n{out_eda}\n{err_eda}"
        );
        let (ok_edv, out_edv, _) = run_hachi(
            &ed_repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(ok_edv, "edition {edition} verify must pass:\n{out_edv}");
        let cargo_chk_ed = Command::new("cargo")
            .current_dir(ed_repo.join("sdk"))
            .args(["check", "--workspace"])
            .output()
            .expect("cargo check edition");
        assert!(
            cargo_chk_ed.status.success(),
            "edition {edition} must compile cleanly:\n{}",
            String::from_utf8_lossy(&cargo_chk_ed.stderr)
        );

        // Post-install downgrade to `edition = "2015"` MUST fail BOTH verify and `cargo check`!
        let ws_cargo_path = ed_repo.join("sdk/Cargo.toml");
        let cur_ws = fs::read_to_string(&ws_cargo_path).unwrap();
        write_file(
            &ws_cargo_path,
            &cur_ws.replace(&format!("edition = \"{edition}\""), "edition = \"2015\""),
        );
        let (ok_ed_bad_v, out_ed_bad_v, _) = run_hachi(
            &ed_repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_ed_bad_v,
            "post-install downgrade from {edition} to 2015 MUST fail verify:\n{out_ed_bad_v}"
        );
        let cargo_chk_2015 = Command::new("cargo")
            .current_dir(ed_repo.join("sdk"))
            .args(["check", "--workspace"])
            .output()
            .expect("cargo check edition 2015");
        assert!(
            !cargo_chk_2015.status.success(),
            "edition 2015 downgrade must also fail cargo check"
        );
    }
}

#[test]
fn reapply_preserves_standard_dep_table_and_git_mirror_while_rejecting_owners_corruption_and_notice_drift()
 {
    let tmp = TempDir::new("table-mirror-owners-notice");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    // Clone two distinct local Git mirrors with the exact pinned revision so we can verify
    // mirror preservation on reapply WITHOUT `--reference-git-url` AND explicit migration WITH it.
    let mirror1 = tmp.path().join("mirror-primary");
    let mirror2 = tmp.path().join("mirror-secondary");
    run_git(
        tmp.path(),
        &["clone", "-q", &dist_str, &mirror1.display().to_string()],
    );
    run_git(
        tmp.path(),
        &["clone", "-q", &dist_str, &mirror2.display().to_string()],
    );
    let mirror1_url = format!("file://{}", mirror1.display());
    let mirror2_url = format!("file://{}", mirror2.display());

    let repo = tmp.path().join("mirror-preserve-repo");
    init_consumer_repo(&repo, &["rust-sdk"]);
    write_file(
        &repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo.join("sdk/crates/app/src/lib.rs"), "");

    // 1. Initial install using local Git mirror override (`--reference-git-url`).
    let (ok_init, out_init, err_init) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--reference-git-url",
            &mirror1_url,
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_init,
        "mirror initial install failed:\n{out_init}\n{err_init}"
    );

    // 2. Rewrite `[workspace.dependencies]` pin to a standard table with comment + nested `.audit`
    //    table; verify passes, and re-running the same install (WITHOUT `--reference-git-url`)
    //    leaves the standard table, comment, nested `.audit` table, AND mirror URL untouched!
    let ws_cargo_path = repo.join("sdk/Cargo.toml");
    let standard_ws_cargo = format!(
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\", \"crates/shared/observability/domain\", \"crates/shared/observability/infrastructure\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nshared-observability-domain = {{ path = \"crates/shared/observability/domain\" }}\nshared-observability-infrastructure = {{ path = \"crates/shared/observability/infrastructure\" }}\n\n[workspace.dependencies.hachi-observability]\ngit = \"{mirror1_url}\"\nrev = \"{rev}\"\n# preserve this comment before default-features\ndefault-features = false\n\n[workspace.dependencies.hachi-observability.audit]\nticket = \"preserve-me\"\n"
    );
    write_file(&ws_cargo_path, &standard_ws_cargo);

    let (ok_std_v, out_std_v, err_std_v) = run_hachi(
        &repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_std_v,
        "standard [workspace.dependencies.hachi-observability] table must pass verify:\n{out_std_v}\n{err_std_v}"
    );

    // Reapply with `--feature json` WITHOUT `--reference-git-url`: MUST preserve mirror1_url,
    // standard table format, comment, AND nested `.audit` table!
    let (ok_feat, out_feat, err_feat) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--feature",
            "json",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_feat,
        "reapply with --feature json without git override must succeed:\n{out_feat}\n{err_feat}"
    );
    let after_feat_cargo = fs::read_to_string(&ws_cargo_path).unwrap();
    assert_eq!(
        after_feat_cargo, standard_ws_cargo,
        "reapply without source override must preserve standard table, comment, nested .audit table, and mirror URL untouched"
    );
    let lock_after_feat = fs::read_to_string(repo.join(".hachi/blocks.lock.toml")).unwrap();
    assert!(
        lock_after_feat.contains(&mirror1_url),
        "lockfile must preserve mirror1_url:\n{lock_after_feat}"
    );

    let (ok_feat_v, out_feat_v, _) = run_hachi(
        &repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_feat_v,
        "verify after --feature json reapply failed:\n{out_feat_v}"
    );

    // 3. Explicit `--reference-git-url <mirror2>` migrates the standard table IN PLACE
    //    preserving the standard table format, comment, and nested `.audit` subtable!
    let (ok_mig, out_mig, err_mig) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--reference-git-url",
            &mirror2_url,
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_mig,
        "explicit mirror migration must succeed:\n{out_mig}\n{err_mig}"
    );
    let after_mig_cargo = fs::read_to_string(&ws_cargo_path).unwrap();
    assert!(
        after_mig_cargo.contains("[workspace.dependencies.hachi-observability]\n")
            && after_mig_cargo.contains(&format!("git = \"{mirror2_url}\""))
            && after_mig_cargo.contains("# preserve this comment before default-features")
            && after_mig_cargo.contains("[workspace.dependencies.hachi-observability.audit]")
            && after_mig_cargo.contains("ticket = \"preserve-me\""),
        "explicit migration must update standard table in place while preserving comments and nested table:\n{after_mig_cargo}"
    );

    // 4. Non-string `mode` or `block_id` in `dependency-owners.toml` fails closed in BOTH
    //    `install` preflight (zero writes) AND `verify`!
    let owners_path = repo.join("sdk/dependency-owners.toml");
    let clean_owners = fs::read_to_string(&owners_path).unwrap();
    for (label, from, to) in [
        ("non-string-mode", "mode = \"reference\"", "mode = 123"),
        (
            "non-string-block-id",
            "block_id = \"rust-observability\"",
            "block_id = true",
        ),
    ] {
        write_file(&owners_path, &clean_owners.replace(from, to));
        let snap_bad = snapshot_tree_digests(&repo);
        let (ok_ip, out_ip, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_ip,
            "{label}: non-string owners field MUST fail install preview:\n{out_ip}"
        );
        assert_eq!(snapshot_tree_digests(&repo), snap_bad);

        let (ok_iv, out_iv, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_iv,
            "{label}: non-string owners field MUST fail verify:\n{out_iv}"
        );
    }

    // 5. Editing `notice_sha256` in `dependency-owners.toml` alone MUST fail `verify`!
    let tampered_notice = clean_owners
        .lines()
        .map(|line| {
            if line.starts_with("notice_sha256 = ") {
                "notice_sha256 = \"0000000000000000000000000000000000000000000000000000000000000000\""
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    assert_ne!(tampered_notice, clean_owners);
    write_file(&owners_path, &tampered_notice);
    let (ok_nv, out_nv, _) = run_hachi(
        &repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_nv,
        "edited notice_sha256 in dependency-owners.toml alone MUST fail verify:\n{out_nv}"
    );
    let vnv: Value = serde_json::from_str(&out_nv).unwrap();
    assert!(
        vnv["wiring_drift_count"].as_u64().unwrap_or(0) > 0,
        "expected wiring_drift_count > 0 for notice_sha256 drift:\n{vnv}"
    );
}

#[test]
fn cargo_parity_glob_raw_hits_nested_workspaces_package_workspace_and_external_inherited_deps() {
    let tmp = TempDir::new("cargo-parity-shapes");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    let run_cargo_metadata = |ws_dir: &Path, no_deps: bool| -> (bool, String, String) {
        let mut args = vec!["metadata", "--format-version", "1", "--offline"];
        if no_deps {
            args.push("--no-deps");
        }
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args(&args)
            .output()
            .expect("cargo metadata");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // Part A: Raw glob hits (`members = ["app", "extras/*"]`)
    // A1: `extras/disabled` excluded -> Cargo & Hachi BOTH accept!
    let r_excl = tmp.path().join("glob-excluded-hit");
    init_consumer_repo(&r_excl, &["rust-sdk"]);
    write_file(
        &r_excl.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"extras/*\"]\nexclude = [\"extras/disabled\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r_excl.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r_excl.join("sdk/app/src/lib.rs"), "");
    write_file(
        &r_excl.join("sdk/extras/disabled/Cargo.toml"),
        "[package]\nname = \"disabled\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(&r_excl.join("sdk/extras/disabled/src/lib.rs"), "");

    assert!(run_cargo_metadata(&r_excl.join("sdk"), true).0);
    let (ok_ea, out_ea, err_ea) = run_hachi(
        &r_excl,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ea,
        "excluded glob hit extras/disabled must install cleanly:\n{out_ea}\n{err_ea}"
    );
    assert!(
        run_hachi(
            &r_excl,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // A2: Only file `extras/README.md` exists under `extras/` -> Cargo & Hachi BOTH accept!
    let r_file = tmp.path().join("glob-file-only-hit");
    init_consumer_repo(&r_file, &["rust-sdk"]);
    write_file(
        &r_file.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"extras/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r_file.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r_file.join("sdk/app/src/lib.rs"), "");
    write_file(&r_file.join("sdk/extras/README.md"), "placeholder\n");

    assert!(run_cargo_metadata(&r_file.join("sdk"), true).0);
    let (ok_fa, out_fa, err_fa) = run_hachi(
        &r_file,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_fa,
        "file-only glob hit extras/README.md must install cleanly:\n{out_fa}\n{err_fa}"
    );
    assert!(
        run_hachi(
            &r_file,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // A3: Truly empty `extras/` -> Cargo & Hachi BOTH reject!
    let r_empty = tmp.path().join("glob-empty-dir");
    init_consumer_repo(&r_empty, &["rust-sdk"]);
    write_file(
        &r_empty.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"extras/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r_empty.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&r_empty.join("sdk/app/src/lib.rs"), "");
    fs::create_dir_all(r_empty.join("sdk/extras")).unwrap();

    assert!(!run_cargo_metadata(&r_empty.join("sdk"), true).0);
    let before_empty = snapshot_tree_digests(&r_empty);
    let (ok_ep, out_ep, _) = run_hachi(
        &r_empty,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(!ok_ep, "truly empty extras/* MUST fail preview:\n{out_ep}");
    assert_eq!(snapshot_tree_digests(&r_empty), before_empty);

    // Part B: Pre-existing invalid workspace shapes cross-checked against real `cargo metadata`!
    // B1: Unexcluded nested `[workspace]` via path dep fails Cargo & Hachi; excluding it passes BOTH!
    let r_nested = tmp.path().join("unexcluded-nested-ws");
    init_consumer_repo(&r_nested, &["rust-sdk"]);
    write_file(
        &r_nested.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r_nested.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nnested = { path = \"../nested\" }\n",
    );
    write_file(&r_nested.join("sdk/app/src/lib.rs"), "");
    write_file(
        &r_nested.join("sdk/nested/Cargo.toml"),
        "[workspace]\n[package]\nname = \"nested\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(&r_nested.join("sdk/nested/src/lib.rs"), "");

    assert!(
        !run_cargo_metadata(&r_nested.join("sdk"), true).0,
        "cargo metadata must reject unexcluded nested [workspace]"
    );
    let before_nested = snapshot_tree_digests(&r_nested);
    let (ok_np, out_np, _) = run_hachi(
        &r_nested,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_np,
        "unexcluded nested [workspace] MUST fail install preview:\n{out_np}"
    );
    assert_eq!(snapshot_tree_digests(&r_nested), before_nested);

    // Positive control: excluding `nested` passes Cargo, Hachi install, and Hachi verify;
    // then removing `exclude` fails post-install verify!
    write_file(
        &r_nested.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\nexclude = [\"nested\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    assert!(run_cargo_metadata(&r_nested.join("sdk"), true).0);
    let (ok_ne_a, out_ne_a, err_ne_a) = run_hachi(
        &r_nested,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ne_a,
        "excluded nested [workspace] must install cleanly:\n{out_ne_a}\n{err_ne_a}"
    );
    assert!(
        run_hachi(
            &r_nested,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    let cur_nested_ws = fs::read_to_string(r_nested.join("sdk/Cargo.toml")).unwrap();
    write_file(
        &r_nested.join("sdk/Cargo.toml"),
        &cur_nested_ws.replace("exclude = [\"nested\"]\n", ""),
    );
    assert!(
        !run_hachi(
            &r_nested,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0,
        "unexcluding nested [workspace] post-install MUST fail verify"
    );

    // B2: Wrong `[package].workspace` (missing, non-workspace, or different workspace)
    for (label, ws_target) in [
        ("missing", "../missing"),
        ("not-a-workspace", "../plain"),
        ("different-workspace", "../../other_ws"),
    ] {
        let r_ws = tmp.path().join(format!("wrong-pkg-ws-{label}"));
        init_consumer_repo(&r_ws, &["rust-sdk"]);
        write_file(
            &r_ws.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &r_ws.join("sdk/plain/Cargo.toml"),
            "[package]\nname = \"plain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(&r_ws.join("sdk/plain/src/lib.rs"), "");
        write_file(
            &r_ws.join("other_ws/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = []\n",
        );
        write_file(
            &r_ws.join("sdk/app/Cargo.toml"),
            &format!(
                "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\nworkspace = \"{ws_target}\"\n"
            ),
        );
        write_file(&r_ws.join("sdk/app/src/lib.rs"), "");

        assert!(
            !run_cargo_metadata(&r_ws.join("sdk"), true).0,
            "{label}: cargo metadata must reject wrong [package].workspace"
        );
        let before_ws = snapshot_tree_digests(&r_ws);
        let (ok_wp, out_wp, _) = run_hachi(
            &r_ws,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_wp,
            "{label}: wrong [package].workspace MUST fail install preview:\n{out_wp}"
        );
        assert_eq!(snapshot_tree_digests(&r_ws), before_ws);
    }

    // B3: External helper crate (`vendor/helper`) inheriting missing OR cyclic path dep via
    //     `workspace = true` from its own enclosing workspace (`vendor/Cargo.toml`).
    // B3a: Missing inherited path dep
    let r_ext_miss = tmp.path().join("ext-helper-missing-ws-dep");
    init_consumer_repo(&r_ext_miss, &["rust-sdk"]);
    write_file(
        &r_ext_miss.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r_ext_miss.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nhelper = { path = \"../../vendor/helper\" }\n",
    );
    write_file(&r_ext_miss.join("sdk/app/src/lib.rs"), "");
    write_file(
        &r_ext_miss.join("vendor/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"helper\"]\n\n[workspace.dependencies]\nmissing = { path = \"missing\" }\n",
    );
    write_file(
        &r_ext_miss.join("vendor/helper/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nmissing = { workspace = true }\n",
    );
    write_file(&r_ext_miss.join("vendor/helper/src/lib.rs"), "");

    assert!(
        !run_cargo_metadata(&r_ext_miss.join("sdk"), false).0,
        "full cargo metadata must reject external helper inheriting missing path dep"
    );
    let before_em = snapshot_tree_digests(&r_ext_miss);
    let (ok_emp, out_emp, _) = run_hachi(
        &r_ext_miss,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_emp,
        "external helper inheriting missing path dep MUST fail install preview:\n{out_emp}"
    );
    assert_eq!(snapshot_tree_digests(&r_ext_miss), before_em);

    // B3b: Cyclic inherited path dep (`vendor/helper <-> vendor/other` via `vendor/Cargo.toml`)
    let r_ext_cyc = tmp.path().join("ext-helper-cyclic-ws-dep");
    init_consumer_repo(&r_ext_cyc, &["rust-sdk"]);
    write_file(
        &r_ext_cyc.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &r_ext_cyc.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nhelper = { path = \"../../vendor/helper\" }\n",
    );
    write_file(&r_ext_cyc.join("sdk/app/src/lib.rs"), "");
    write_file(
        &r_ext_cyc.join("vendor/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"helper\", \"other\"]\n\n[workspace.dependencies]\nhelper = { path = \"helper\" }\nother = { path = \"other\" }\n",
    );
    write_file(
        &r_ext_cyc.join("vendor/helper/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nother = { workspace = true }\n",
    );
    write_file(&r_ext_cyc.join("vendor/helper/src/lib.rs"), "");
    write_file(
        &r_ext_cyc.join("vendor/other/Cargo.toml"),
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nhelper = { workspace = true }\n",
    );
    write_file(&r_ext_cyc.join("vendor/other/src/lib.rs"), "");

    assert!(
        !run_cargo_metadata(&r_ext_cyc.join("sdk"), false).0,
        "full cargo metadata must reject cyclic external workspace inherited path dep"
    );
    let before_ec = snapshot_tree_digests(&r_ext_cyc);
    let (ok_ecp, out_ecp, _) = run_hachi(
        &r_ext_cyc,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_ecp,
        "external helper inheriting cyclic path dep MUST fail install preview:\n{out_ecp}"
    );
    let vecp: Value = serde_json::from_str(&out_ecp).unwrap();
    assert_eq!(vecp["conflicts"][0]["code"], "dependency_cycle", "{vecp}");
    assert_eq!(snapshot_tree_digests(&r_ext_cyc), before_ec);

    // Break cycle -> install & verify pass -> restore cycle -> post-install verify fails!
    write_file(
        &r_ext_cyc.join("vendor/other/Cargo.toml"),
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    assert!(run_cargo_metadata(&r_ext_cyc.join("sdk"), false).0);
    let (ok_ec_clean, out_ec_clean, err_ec_clean) = run_hachi(
        &r_ext_cyc,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ec_clean,
        "acyclic external workspace inherited dep must install cleanly:\n{out_ec_clean}\n{err_ec_clean}"
    );
    assert!(
        run_hachi(
            &r_ext_cyc,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    write_file(
        &r_ext_cyc.join("vendor/other/Cargo.toml"),
        "[package]\nname = \"other\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nhelper = { workspace = true }\n",
    );
    assert!(
        !run_hachi(
            &r_ext_cyc,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0,
        "restoring cyclic external inherited path dep post-install MUST fail verify"
    );
}

#[test]
fn clock_copy_mode_preflight_matches_verify_for_stale_pins_and_duplicate_local_domains() {
    let tmp = TempDir::new("clock-copy-preflight");
    let (clock_repo, rev, dist_digests, dist_tree_sha) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let ext_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_repo,
        &rev,
        &dist_digests,
        &dist_tree_sha,
    );
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = clock_repo.display().to_string();

    // Case 1: SDK workspace with unused `[workspace.dependencies] hachi-clock = "=0.1.0"`
    //         MUST fail `install rust-clock --mode copy` in preview AND apply with ZERO writes!
    let sdk_stale = tmp.path().join("sdk-stale-clock-pin");
    init_consumer_repo(&sdk_stale, &["rust-sdk"]);
    write_file(
        &sdk_stale.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nhachi-clock = \"=0.1.0\"\n",
    );
    write_file(
        &sdk_stale.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&sdk_stale.join("sdk/crates/app/src/lib.rs"), "");

    let before_stale = snapshot_tree_digests(&sdk_stale);
    let (ok_sp, out_sp, _) = run_hachi(
        &sdk_stale,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_sp,
        "stale hachi-clock workspace pin MUST fail copy-mode preview:\n{out_sp}"
    );
    let vsp: Value = serde_json::from_str(&out_sp).unwrap();
    assert_eq!(vsp["conflicts"][0]["code"], "stale_external_pin", "{vsp}");

    let (ok_sa, out_sa, err_sa) = run_hachi(
        &sdk_stale,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_sa,
        "stale hachi-clock workspace pin MUST fail copy-mode apply:\n{out_sa}\n{err_sa}"
    );
    assert_eq!(snapshot_tree_digests(&sdk_stale), before_stale);

    // Clean SDK control: removing unused `hachi-clock` passes preview -> apply -> verify!
    write_file(
        &sdk_stale.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_sc_a, out_sc_a, err_sc_a) = run_hachi(
        &sdk_stale,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_sc_a,
        "clean sdk copy install failed:\n{out_sc_a}\n{err_sc_a}"
    );
    assert!(
        run_hachi(
            &sdk_stale,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // Case 2: Backend workspace with compatible `shared-kernel-domain` PLUS EITHER existing
    //         `shared-time-domain` in `[workspace.dependencies]` OR explicit
    //         `crates/shared/time/domain` in `[workspace].members` MUST fail copy-mode preflight
    //         with ZERO writes, while a clean kernel-reuse backend passes install & verify!
    let kernel_lib_rs = r#"
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Timestamp(i64);

impl Timestamp {
    pub fn from_unix_millis(ms: i64) -> Self {
        Self(ms)
    }

    pub fn as_unix_millis(&self) -> i64 {
        self.0
    }
}

pub trait Clock: Send + Sync {
    fn now(&self) -> Timestamp;
}
"#;

    for (label, extra_member, extra_ws_dep) in [
        (
            "duplicate-ws-dep",
            false,
            "shared-time-domain = { path = \"crates/shared/time/domain\" }\n",
        ),
        ("duplicate-member", true, ""),
    ] {
        let be = tmp.path().join(format!("backend-{label}"));
        init_consumer_repo(&be, &["rust-backend"]);
        write_file(
            &be.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
            "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"shared_kernel_domain\"\n",
        );
        write_file(
            &be.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
            kernel_lib_rs,
        );
        write_file(
            &be.join("backend/crates/shared/time/domain/Cargo.toml"),
            "[package]\nname = \"shared-time-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(&be.join("backend/crates/shared/time/domain/src/lib.rs"), "");
        let members_line = if extra_member {
            "members = [\"crates/app\", \"crates/shared/time/domain\"]"
        } else {
            "members = [\"crates/app\"]"
        };
        write_file(
            &be.join("backend/Cargo.toml"),
            &format!(
                "[workspace]\nresolver = \"3\"\n{members_line}\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nshared-kernel-domain = {{ path = \"../contracts/crates/shared/kernel/domain\" }}\n{extra_ws_dep}"
            ),
        );
        write_file(
            &be.join("backend/crates/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&be.join("backend/crates/app/src/lib.rs"), "");

        let before_be = snapshot_tree_digests(&be);
        let (ok_bp, out_bp, _) = run_hachi(
            &be,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-backend",
                "--mode",
                "copy",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_bp,
            "{label}: duplicate local domain alongside compatible kernel MUST fail preview:\n{out_bp}"
        );
        let vbp: Value = serde_json::from_str(&out_bp).unwrap();
        assert_eq!(
            vbp["conflicts"][0]["code"], "duplicate_local_domain",
            "{label}: {vbp}"
        );

        let (ok_ba, out_ba, err_ba) = run_hachi(
            &be,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-backend",
                "--mode",
                "copy",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_ba,
            "{label}: duplicate local domain alongside compatible kernel MUST fail apply:\n{out_ba}\n{err_ba}"
        );
        assert_eq!(snapshot_tree_digests(&be), before_be);
    }

    // Clean backend control with compatible `shared-kernel-domain` (no duplicate local domain).
    let be_clean = tmp.path().join("backend-clean-kernel");
    init_consumer_repo(&be_clean, &["rust-backend"]);
    write_file(
        &be_clean.join("contracts/crates/shared/kernel/domain/Cargo.toml"),
        "[package]\nname = \"shared-kernel-domain\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lib]\nname = \"shared_kernel_domain\"\n",
    );
    write_file(
        &be_clean.join("contracts/crates/shared/kernel/domain/src/lib.rs"),
        kernel_lib_rs,
    );
    write_file(
        &be_clean.join("backend/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n\n[workspace.dependencies]\nshared-kernel-domain = { path = \"../contracts/crates/shared/kernel/domain\" }\n",
    );
    write_file(
        &be_clean.join("backend/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&be_clean.join("backend/crates/app/src/lib.rs"), "");

    let (ok_bca, out_bca, err_bca) = run_hachi(
        &be_clean,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_bca,
        "clean backend kernel copy install failed:\n{out_bca}\n{err_bca}"
    );
    let (ok_bcv, out_bcv, err_bcv) = run_hachi(
        &be_clean,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_bcv,
        "clean backend kernel copy verify failed:\n{out_bcv}\n{err_bcv}"
    );
}

#[test]
fn legacy_string_array_dependency_owners_and_multiline_comment_preservation() {
    let tmp = TempDir::new("legacy-owners-arrays");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    // 1. Real consumer `dependency-owners.toml` with legacy string-array entries mixed with an
    //    unrelated table entry MUST install & verify cleanly without rewriting string arrays.
    let repo = tmp.path().join("clean-legacy-arrays");
    init_consumer_repo(&repo, &["rust-sdk"]);
    write_file(
        &repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo.join("sdk/crates/app/src/lib.rs"), "");
    let initial_owners = r#"# Workspace dependency owners
[owners]
shared-storage-infrastructure = ["rusqlite"]
shared-http-infrastructure = ["reqwest"]

[owners.custom-cache-infrastructure]
crate_path = "crates/shared/cache/infrastructure"
package = "shared-cache-infrastructure"
owns_external = ["moka"]
"#;
    write_file(&repo.join("sdk/dependency-owners.toml"), initial_owners);

    let (ok_inst, out_inst, err_inst) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_inst,
        "install with legacy string-array owners must succeed:\n{out_inst}\n{err_inst}"
    );
    let after_owners = fs::read_to_string(repo.join("sdk/dependency-owners.toml")).unwrap();
    assert!(
        after_owners.contains("shared-storage-infrastructure = [\"rusqlite\"]")
            && after_owners.contains("shared-http-infrastructure = [\"reqwest\"]"),
        "existing string-array owner entries must remain untouched verbatim:\n{after_owners}"
    );
    let (ok_ver, out_ver, err_ver) = run_hachi(
        &repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ver,
        "verify with legacy string-array owners must succeed:\n{out_ver}\n{err_ver}"
    );

    // 2. Multiline `owns_external` comments (inline + trailing) survive identical reapply verbatim!
    let commented_owners = after_owners.replace(
        "owns_external = [\"hachi-observability\", \"tracing\", \"tracing-subscriber\"]",
        "owns_external = [\n  # inline facade comment\n  \"hachi-observability\", # trailing facade comment\n  # tracing runtime\n  \"tracing\",\n  \"tracing-subscriber\", # subscriber comment\n]",
    );
    assert_ne!(
        commented_owners, after_owners,
        "expected owns_external replacement to match:\n{after_owners}"
    );
    write_file(&repo.join("sdk/dependency-owners.toml"), &commented_owners);
    let (ok_reapply, out_reapply, err_reapply) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_reapply,
        "reapply with multiline commented owns_external failed:\n{out_reapply}\n{err_reapply}"
    );
    assert_eq!(
        fs::read_to_string(repo.join("sdk/dependency-owners.toml")).unwrap(),
        commented_owners,
        "identical reapply must preserve multiline owns_external comments byte-for-byte"
    );
    assert!(
        run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // 3. Key collision (`observability-infrastructure = ["other"]`) and package ownership conflict
    //    (`foo = ["tracing"]`) MUST both fail closed before writes!
    for (label, owners_body, expected_code) in [
        (
            "key-collision",
            "[owners]\nobservability-infrastructure = [\"other\"]\n",
            "owner_registry_conflict",
        ),
        (
            "tracing-conflict",
            "[owners]\nfoo = [\"tracing\"]\n",
            "incompatible_owner",
        ),
        (
            "malformed-int-array",
            "[owners]\nbad = [123]\n",
            "malformed_manifest",
        ),
        (
            "malformed-mixed-array",
            "[owners]\nbad = [\"ok\", true]\n",
            "malformed_manifest",
        ),
        (
            "malformed-int-scalar",
            "[owners]\nbad = 123\n",
            "malformed_manifest",
        ),
        (
            "malformed-str-scalar",
            "[owners]\nbad = \"str\"\n",
            "malformed_manifest",
        ),
        (
            "malformed-bool-scalar",
            "[owners]\nbad = true\n",
            "malformed_manifest",
        ),
    ] {
        let bad_repo = tmp.path().join(format!("bad-owners-{label}"));
        init_consumer_repo(&bad_repo, &["rust-sdk"]);
        write_file(
            &bad_repo.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &bad_repo.join("sdk/crates/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&bad_repo.join("sdk/crates/app/src/lib.rs"), "");
        write_file(&bad_repo.join("sdk/dependency-owners.toml"), owners_body);

        let before = snapshot_tree_digests(&bad_repo);
        let (ok_p, out_p, _) = run_hachi(
            &bad_repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_p,
            "{label}: preview must refuse invalid/conflicting owners:\n{out_p}"
        );
        let vp: Value = serde_json::from_str(&out_p).unwrap();
        assert_eq!(vp["conflicts"][0]["code"], expected_code, "{label}: {vp}");
        let (ok_a, _, _) = run_hachi(
            &bad_repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(!ok_a, "{label}: apply must refuse");
        assert_eq!(
            snapshot_tree_digests(&bad_repo),
            before,
            "{label}: zero disk writes on refusal"
        );
    }

    // Post-install malformed owners entry MUST also fail `verify`!
    write_file(
        &repo.join("sdk/dependency-owners.toml"),
        &format!("{commented_owners}\n[owners]\nbad_scalar = 42\n"),
    );
    assert!(
        !run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0,
        "malformed scalar in owners must fail verify"
    );
}

#[test]
fn parent_workspace_membership_refused_while_excluded_standalone_child_passes() {
    let tmp = TempDir::new("parent-workspace-membership");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    let run_cargo_metadata = |ws_dir: &Path| -> (bool, String) {
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .output()
            .expect("cargo metadata");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // 1. Parent `[workspace] members = ["sdk"]` with plain package, `package.workspace = ".."`,
    //    and inherited `thiserror = { workspace = true }` MUST ALL refuse BEFORE writes!
    for (label, parent_extra, sdk_cargo) in [
        (
            "plain-child-member",
            "",
            "[package]\nname = \"sdk\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        (
            "explicit-package-workspace",
            "",
            "[package]\nname = \"sdk\"\nversion = \"0.1.0\"\nedition = \"2024\"\nworkspace = \"..\"\n",
        ),
        (
            "inherited-workspace-dep",
            "\n[workspace.dependencies]\nthiserror = { path = \"dep_stub\" }\n",
            "[package]\nname = \"sdk\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nthiserror = { workspace = true }\n",
        ),
    ] {
        let repo = tmp.path().join(label);
        init_consumer_repo(&repo, &["rust-sdk"]);
        write_file(
            &repo.join("Cargo.toml"),
            &format!("[workspace]\nresolver = \"3\"\nmembers = [\"sdk\"]\n{parent_extra}"),
        );
        if !parent_extra.is_empty() {
            write_file(
                &repo.join("dep_stub/Cargo.toml"),
                "[package]\nname = \"thiserror\"\nversion = \"2.0.0\"\nedition = \"2024\"\n",
            );
            write_file(&repo.join("dep_stub/src/lib.rs"), "");
        }
        write_file(&repo.join("sdk/Cargo.toml"), sdk_cargo);
        write_file(&repo.join("sdk/src/lib.rs"), "");

        let (root_meta_ok, root_meta_err) = run_cargo_metadata(&repo);
        assert!(
            root_meta_ok,
            "{label} root cargo metadata before: {root_meta_err}"
        );
        let (sdk_meta_ok, sdk_meta_err) = run_cargo_metadata(&repo.join("sdk"));
        assert!(
            sdk_meta_ok,
            "{label} sdk cargo metadata before: {sdk_meta_err}"
        );

        let before = snapshot_tree_digests(&repo);
        let (ok_p, out_p, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_p,
            "{label}: child of enclosing parent workspace MUST fail preview:\n{out_p}"
        );
        let (ok_a, _, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_a,
            "{label}: child of enclosing parent workspace MUST fail apply"
        );
        assert_eq!(
            snapshot_tree_digests(&repo),
            before,
            "{label}: zero disk writes on refusal"
        );
    }

    // 2. Positive control: parent explicitly excludes `sdk` (`exclude = ["sdk"]`), does NOT list
    //    `sdk` in `members`, and `sdk` has no `package.workspace` -> install + verify SUCCEED and
    //    `cargo metadata` succeeds at BOTH root AND `sdk`!
    let excluded = tmp.path().join("excluded-standalone-sdk");
    init_consumer_repo(&excluded, &["rust-sdk"]);
    write_file(
        &excluded.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\nexclude = [\"sdk\"]\n",
    );
    write_file(
        &excluded.join("app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(&excluded.join("app/src/lib.rs"), "");
    write_file(
        &excluded.join("sdk/Cargo.toml"),
        "[package]\nname = \"sdk\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(&excluded.join("sdk/src/lib.rs"), "");

    assert!(run_cargo_metadata(&excluded).0);
    assert!(run_cargo_metadata(&excluded.join("sdk")).0);

    let (ok_inst, out_inst, err_inst) = run_hachi(
        &excluded,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_inst,
        "excluded standalone sdk install must succeed:\n{out_inst}\n{err_inst}"
    );
    let (ok_ver, out_ver, err_ver) = run_hachi(
        &excluded,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ver,
        "excluded standalone sdk verify must succeed:\n{out_ver}\n{err_ver}"
    );
    let (root_after_ok, root_after_err) = run_cargo_metadata(&excluded);
    assert!(
        root_after_ok,
        "root cargo metadata after install: {root_after_err}"
    );
    let (sdk_after_ok, sdk_after_err) = run_cargo_metadata(&excluded.join("sdk"));
    assert!(
        sdk_after_ok,
        "sdk cargo metadata after install: {sdk_after_err}"
    );

    // 3. Post-install parent workspace claiming `sdk` in `members` breaks root `cargo metadata`
    //    AND MUST immediately fail `verify`!
    write_file(
        &excluded.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"sdk\"]\n",
    );
    assert!(!run_cargo_metadata(&excluded).0);
    assert!(
        !run_hachi(
            &excluded,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0,
        "verify must fail closed when enclosing parent workspace claims sdk in members"
    );
}

#[test]
fn literal_member_exclude_precedence_matches_cargo_across_globs_subtrees_and_self_exclude() {
    let tmp = TempDir::new("literal-member-exclude-precedence");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    let run_cargo_metadata = |ws_dir: &Path| -> (bool, String, String) {
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .output()
            .expect("cargo metadata");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // (a) Planned literal member un-excludes subtree matched by member glob (`crates/shared/*/*/*`)!
    let repo_a = tmp.path().join("planned-literal-unexcludes-glob");
    init_consumer_repo(&repo_a, &["rust-sdk"]);
    write_file(
        &repo_a.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"crates/shared/*/*/*\"]\nexclude = [\"crates/shared\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_a.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_a.join("sdk/app/src/lib.rs"), "");
    write_file(
        &repo_a.join("sdk/crates/shared/legacy/api/src/README.md"),
        "legacy docs\n",
    );

    assert!(
        run_cargo_metadata(&repo_a.join("sdk")).0,
        "pre-install cargo metadata must succeed"
    );
    let before_a = snapshot_tree_digests(&repo_a);
    let (ok_ap, out_ap, _) = run_hachi(
        &repo_a,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_ap,
        "planned literal member un-excluding src dir matched by glob MUST fail preview:\n{out_ap}"
    );
    let vap: Value = serde_json::from_str(&out_ap).unwrap();
    assert_eq!(
        vap["conflicts"][0]["code"], "workspace_glob_conflict",
        "{vap}"
    );
    let (ok_aa, _, _) = run_hachi(
        &repo_a,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(!ok_aa, "apply must refuse before writes");
    assert_eq!(snapshot_tree_digests(&repo_a), before_a);

    // Removing the glob lets install, verify, and cargo metadata all succeed; re-adding the glob
    // fails BOTH cargo metadata and verify!
    write_file(
        &repo_a.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\nexclude = [\"crates/shared\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_ac, out_ac, err_ac) = run_hachi(
        &repo_a,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ac,
        "without glob, install must succeed:\n{out_ac}\n{err_ac}"
    );
    assert!(run_cargo_metadata(&repo_a.join("sdk")).0);
    assert!(
        run_hachi(
            &repo_a,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    let installed_cargo = fs::read_to_string(repo_a.join("sdk/Cargo.toml")).unwrap();
    write_file(
        &repo_a.join("sdk/Cargo.toml"),
        &installed_cargo.replace(
            "members = [\"app\",",
            "members = [\"app\", \"crates/shared/*/*/*\",",
        ),
    );
    assert!(
        !run_cargo_metadata(&repo_a.join("sdk")).0,
        "cargo metadata must fail when glob matches un-excluded literal member src dir"
    );
    assert!(
        !run_hachi(
            &repo_a,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0,
        "verify must fail closed matching cargo metadata"
    );

    // (b) Literal member `helper` overrides `exclude = ["helper/inner"]` (discovering `tracing`),
    //     while glob member `help*` leaves `helper/inner` excluded!
    let repo_b = tmp.path().join("literal-vs-glob-exclude-subtree");
    init_consumer_repo(&repo_b, &["rust-sdk"]);
    write_file(
        &repo_b.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"helper\"]\nexclude = [\"helper/inner\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_b.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nhelper = { path = \"../helper\" }\n",
    );
    write_file(&repo_b.join("sdk/app/src/lib.rs"), "");
    write_file(
        &repo_b.join("sdk/helper/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\ninner = { path = \"inner\" }\n",
    );
    write_file(&repo_b.join("sdk/helper/src/lib.rs"), "");
    write_file(
        &repo_b.join("sdk/helper/inner/Cargo.toml"),
        "[package]\nname = \"inner\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    write_file(&repo_b.join("sdk/helper/inner/src/lib.rs"), "");

    let (ok_bm, out_bm, err_bm) = run_cargo_metadata(&repo_b.join("sdk"));
    assert!(ok_bm, "cargo metadata literal helper: {err_bm}");
    let meta_bm: Value = serde_json::from_str(&out_bm).unwrap();
    let pkgs_bm: Vec<&str> = meta_bm["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    assert!(
        pkgs_bm.contains(&"inner"),
        "Cargo includes helper/inner when helper is a literal member: {pkgs_bm:?}"
    );
    let before_b = snapshot_tree_digests(&repo_b);
    let (ok_bp, out_bp, _) = run_hachi(
        &repo_b,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_bp,
        "literal helper + exclude helper/inner MUST discover helper/inner tracing dep:\n{out_bp}"
    );
    let vbp: Value = serde_json::from_str(&out_bp).unwrap();
    assert_eq!(vbp["conflicts"][0]["code"], "incompatible_owner", "{vbp}");
    assert_eq!(snapshot_tree_digests(&repo_b), before_b);

    // Changing literal `"helper"` to glob `"help*"` excludes `helper/inner` in Cargo AND Hachi!
    write_file(
        &repo_b.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"help*\"]\nexclude = [\"helper/inner\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_bgm, out_bgm, err_bgm) = run_cargo_metadata(&repo_b.join("sdk"));
    assert!(ok_bgm, "cargo metadata glob help*: {err_bgm}");
    let meta_bgm: Value = serde_json::from_str(&out_bgm).unwrap();
    let pkgs_bgm: Vec<&str> = meta_bgm["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["name"].as_str())
        .collect();
    assert!(
        !pkgs_bgm.contains(&"inner"),
        "Cargo excludes helper/inner when helper is matched via glob help*: {pkgs_bgm:?}"
    );
    let (ok_bg, out_bg, err_bg) = run_hachi(
        &repo_b,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_bg,
        "glob help* + exclude helper/inner must install:\n{out_bg}\n{err_bg}"
    );
    assert!(
        run_hachi(
            &repo_b,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // (c) Explicit literal `members = ["helper"]` + `exclude = ["helper"]` succeeds in Cargo
    //     for BOTH root workspace AND external/vendor workspace!
    let repo_c = tmp.path().join("explicit-self-excluded-member");
    init_consumer_repo(&repo_c, &["rust-sdk"]);
    write_file(
        &repo_c.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"helper\"]\nexclude = [\"helper\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_c.join("sdk/helper/Cargo.toml"),
        "[package]\nname = \"helper\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nvendor-helper = { path = \"../../vendor/helper\" }\n",
    );
    write_file(&repo_c.join("sdk/helper/src/lib.rs"), "");
    write_file(
        &repo_c.join("vendor/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"helper\"]\nexclude = [\"helper\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &repo_c.join("vendor/helper/Cargo.toml"),
        "[package]\nname = \"vendor-helper\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_c.join("vendor/helper/src/lib.rs"), "");

    assert!(run_cargo_metadata(&repo_c.join("sdk")).0);
    assert!(run_cargo_metadata(&repo_c.join("vendor")).0);
    let (ok_ci, out_ci, err_ci) = run_hachi(
        &repo_c,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ci,
        "root & vendor literal members=[helper]+exclude=[helper] must install:\n{out_ci}\n{err_ci}"
    );
    let (ok_cv, out_cv, err_cv) = run_hachi(
        &repo_c,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_cv,
        "self-excluded literal member verify failed:\n{out_cv}\n{err_cv}"
    );
}

#[test]
fn physical_path_aliases_refused_in_preflight_and_verify_while_separate_roots_pass() {
    let tmp = TempDir::new("physical-path-aliases");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    let repo = tmp.path().join("alias-repo");
    init_consumer_repo(&repo, &["rust-sdk", "rust-runtime"]);
    write_file(
        &repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo.join("sdk/crates/app/src/lib.rs"), "");
    write_file(
        &repo.join("runtime/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/rt_app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo.join("runtime/crates/rt_app/Cargo.toml"),
        "[package]\nname = \"rt-app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo.join("runtime/crates/rt_app/src/lib.rs"), "");

    // 1. Install `rust-observability` for `rust-sdk` under `sdk`.
    let (ok_first, out_first, err_first) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--workspace-root",
            "sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_first,
        "initial sdk install failed:\n{out_first}\n{err_first}"
    );

    // 2. On case-insensitive filesystems (e.g. macOS APFS), installing `rust-runtime` under
    //    `--workspace-root SDK` MUST fail closed in preflight (zero writes) AND in `verify`!
    let is_case_insensitive = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            match (
                fs::symlink_metadata(repo.join("sdk")),
                fs::symlink_metadata(repo.join("SDK")),
            ) {
                (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
                _ => false,
            }
        }
        #[cfg(not(unix))]
        {
            false
        }
    };
    if is_case_insensitive {
        let before = snapshot_tree_digests(&repo);
        let (ok_cp, out_cp, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-runtime",
                "--workspace-root",
                "SDK",
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_cp,
            "case-alias --workspace-root SDK MUST fail preview:\n{out_cp}"
        );
        let vcp: Value = serde_json::from_str(&out_cp).unwrap();
        assert_eq!(vcp["conflicts"][0]["code"], "managed_path_overlap", "{vcp}");
        let (ok_ca, _, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-runtime",
                "--workspace-root",
                "SDK",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(!ok_ca, "case-alias --workspace-root SDK MUST fail apply");
        assert_eq!(snapshot_tree_digests(&repo), before);

        // Also forge a lockfile with both `sdk` and `SDK` rows -> `verify` MUST fail BOTH rows!
        let lock_path = repo.join(".hachi/blocks.lock.toml");
        let orig_lock = fs::read_to_string(&lock_path).unwrap();
        let sdk_section = orig_lock
            .split_once("[blocks.\"rust-sdk::rust-observability\"]")
            .map(|(_, rest)| format!("[blocks.\"rust-sdk::rust-observability\"]{rest}"))
            .unwrap();
        let forged_rt = sdk_section
            .replace(
                "rust-sdk::rust-observability",
                "rust-runtime::rust-observability",
            )
            .replace("target = \"rust-sdk\"", "target = \"rust-runtime\"")
            .replace("workspace_root = \"sdk\"", "workspace_root = \"SDK\"")
            .replace("path = \"sdk/", "path = \"SDK/");
        write_file(&lock_path, &format!("{orig_lock}\n{forged_rt}"));

        let (ok_fv, out_fv, _) = run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_fv,
            "verify must reject case-alias lock entries owning identical physical files:\n{out_fv}"
        );
        let vfv: Value = serde_json::from_str(&out_fv).unwrap();
        let blocks = vfv["blocks"].as_array().unwrap();
        assert_eq!(blocks.len(), 2);
        assert!(
            blocks.iter().all(|b| b["wiring_ok"] == false),
            "BOTH colliding lock rows must be marked failed:\n{vfv}"
        );
        write_file(&lock_path, &orig_lock);
    }

    // 3. Symlink alias (`sdk_link -> sdk`) MUST also be refused before writes on all Unix platforms!
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(repo.join("sdk"), repo.join("sdk_link")).unwrap();
        let before_link = snapshot_tree_digests(&repo);
        let (ok_sp, out_sp, err_sp) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-runtime",
                "--workspace-root",
                "sdk_link",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_sp,
            "symlink alias --workspace-root sdk_link MUST be refused:\n{out_sp}\n{err_sp}"
        );
        assert_eq!(snapshot_tree_digests(&repo), before_link);
        fs::remove_file(repo.join("sdk_link")).unwrap();
    }

    // 4. Positive control: truly separate roots (`sdk` vs `runtime`) pass install + verify!
    let (ok_rt, out_rt, err_rt) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-runtime",
            "--workspace-root",
            "runtime",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_rt,
        "disjoint runtime install failed:\n{out_rt}\n{err_rt}"
    );
    let (ok_ver, out_ver, err_ver) = run_hachi(
        &repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ver,
        "disjoint sdk + runtime verify failed:\n{out_ver}\n{err_ver}"
    );
}

#[test]
fn cross_slot_stale_external_pin_refused_in_same_workspace_while_valid_combinations_pass() {
    let tmp = TempDir::new("cross-slot-stale-pin");
    let (clock_dist, clock_rev, clock_files, clock_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist,
        &clock_rev,
        &clock_files,
        &clock_tree,
    );
    let clock_cat_str = clock_cat.display().to_string();
    let clock_dist_str = clock_dist.display().to_string();

    let obs_dist = tmp.path().join("dist-hachi-observability");
    let obs_cat = tmp.path().join("ext-cat-observability");
    let _obs_rev = build_observability_dist_and_catalog(&obs_dist, &obs_cat);
    let obs_cat_str = obs_cat.display().to_string();
    let obs_dist_str = obs_dist.display().to_string();

    // 1. Copy (`rust-sdk`, slot `clock`) followed by Reference (`rust-backend --workspace-root sdk`,
    //    slot `time`, disjoint folder, adds `hachi-clock` to `[workspace.dependencies]`) MUST
    //    fail BEFORE writes!
    let repo_cr = tmp.path().join("copy-then-ref");
    init_consumer_repo(&repo_cr, &["rust-sdk", "rust-backend"]);
    write_file(
        &repo_cr.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_cr.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_cr.join("sdk/crates/app/src/lib.rs"), "");

    let (ok_c1, out_c1, err_c1) = run_hachi(
        &repo_cr,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &clock_cat_str,
            "--cache-dir",
            &clock_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(ok_c1, "initial clock copy failed:\n{out_c1}\n{err_c1}");

    let before_ref = snapshot_tree_digests(&repo_cr);
    let (ok_rp, out_rp, _) = run_hachi(
        &repo_cr,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--workspace-root",
            "sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &clock_cat_str,
            "--cache-dir",
            &clock_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_rp,
        "copy-then-reference cross-slot install in same workspace MUST fail preview:\n{out_rp}"
    );
    let vrp: Value = serde_json::from_str(&out_rp).unwrap();
    assert!(
        vrp["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "stale_external_pin"),
        "expected stale_external_pin conflict:\n{vrp}"
    );
    let (ok_ra, _, _) = run_hachi(
        &repo_cr,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--workspace-root",
            "sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &clock_cat_str,
            "--cache-dir",
            &clock_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(!ok_ra, "copy-then-reference apply MUST fail");
    assert_eq!(snapshot_tree_digests(&repo_cr), before_ref);

    // Reverse order (reference first, then copy) MUST also refuse before writes!
    let repo_rc = tmp.path().join("ref-then-copy");
    init_consumer_repo(&repo_rc, &["rust-sdk", "rust-backend"]);
    write_file(
        &repo_rc.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_rc.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_rc.join("sdk/crates/app/src/lib.rs"), "");
    assert!(
        run_hachi(
            &repo_rc,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-backend",
                "--workspace-root",
                "sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    let before_copy = snapshot_tree_digests(&repo_rc);
    assert!(
        !run_hachi(
            &repo_rc,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-sdk",
                "--workspace-root",
                "sdk",
                "--mode",
                "copy",
                "--approve",
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    assert_eq!(snapshot_tree_digests(&repo_rc), before_copy);

    // Control 1: Two `copy` installs in disjoint slots (`clock` + `time`) in the same `sdk` pass!
    let (ok_c2, out_c2, err_c2) = run_hachi(
        &repo_cr,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--workspace-root",
            "sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &clock_cat_str,
            "--cache-dir",
            &clock_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_c2,
        "two copy installs in disjoint slots (clock + time) must succeed:\n{out_c2}\n{err_c2}"
    );
    assert!(
        run_hachi(
            &repo_cr,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // Control 2: `copy` in `sdk` + `reference` in DIFFERENT workspace root `backend` pass!
    let repo_sep = tmp.path().join("copy-and-ref-separate-roots");
    init_consumer_repo(&repo_sep, &["rust-sdk", "rust-backend"]);
    for (ws, app) in [("sdk", "sdk_app"), ("backend", "be_app")] {
        write_file(
            &repo_sep.join(format!("{ws}/Cargo.toml")),
            &format!(
                "[workspace]\nresolver = \"3\"\nmembers = [\"crates/{app}\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n"
            ),
        );
        write_file(
            &repo_sep.join(format!("{ws}/crates/{app}/Cargo.toml")),
            &format!(
                "[package]\nname = \"{app}\"\nversion.workspace = true\nedition.workspace = true\n"
            ),
        );
        write_file(&repo_sep.join(format!("{ws}/crates/{app}/src/lib.rs")), "");
    }
    assert!(
        run_hachi(
            &repo_sep,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "copy",
                "--approve",
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    assert!(
        run_hachi(
            &repo_sep,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-backend",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    assert!(
        run_hachi(
            &repo_sep,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // Control 3: `rust-clock` (copy) + `rust-observability` (reference) in the same `sdk`
    //            workspace pass in BOTH install orders!
    for (label, clock_first) in [("clock-then-obs", true), ("obs-then-clock", false)] {
        let repo_pair = tmp.path().join(label);
        init_consumer_repo(&repo_pair, &["rust-sdk"]);
        write_file(
            &repo_pair.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &repo_pair.join("sdk/crates/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&repo_pair.join("sdk/crates/app/src/lib.rs"), "");

        let clock_step = ("rust-clock", "copy");
        let obs_step = ("rust-observability", "reference");
        let order = if clock_first {
            [clock_step, obs_step]
        } else {
            [obs_step, clock_step]
        };
        for (id, mode) in order {
            let (ok, out, err) = run_hachi(
                &repo_pair,
                &[
                    "blocks",
                    "install",
                    id,
                    "--target",
                    "rust-sdk",
                    "--mode",
                    mode,
                    "--approve",
                    "--extra-catalog",
                    &clock_cat_str,
                    "--extra-catalog",
                    &obs_cat_str,
                    "--cache-dir",
                    &clock_dist_str,
                    "--cache-dir",
                    &obs_dist_str,
                    "--format",
                    "json",
                ],
            );
            assert!(ok, "{label} install {id} failed:\n{out}\n{err}");
        }
        let (ok_v, out_v, err_v) = run_hachi(
            &repo_pair,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat_str,
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        );
        assert!(ok_v, "{label} verify failed:\n{out_v}\n{err_v}");
    }
}

#[test]
fn cargo_manifest_parity_project_synonym_missing_workspace_dep_virtual_path_dep_and_dir_globs() {
    let tmp = TempDir::new("cargo-manifest-parity-cases");
    let dist_repo = tmp.path().join("dist-hachi-observability");
    let ext_cat = tmp.path().join("ext-cat-observability");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.display().to_string();
    let dist_str = dist_repo.display().to_string();

    let run_cargo_metadata = |ws_dir: &Path, no_deps: bool| -> (bool, String) {
        let mut args = vec!["metadata", "--format-version", "1", "--offline"];
        if no_deps {
            args.push("--no-deps");
        }
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args(&args)
            .output()
            .expect("cargo metadata");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // 1. `[project]` root manifest depending on `tracing` is caught identically to `[package]`,
    //    and declaring BOTH `[package]` and `[project]` fails closed!
    let repo_proj = tmp.path().join("project-synonym");
    init_consumer_repo(&repo_proj, &["rust-sdk"]);
    write_file(
        &repo_proj.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = []\n\n[project]\nname = \"sdk-root\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\ntracing = \"0.1\"\n",
    );
    write_file(&repo_proj.join("sdk/src/lib.rs"), "");
    let (proj_meta_ok, proj_meta_err) = run_cargo_metadata(&repo_proj.join("sdk"), true);
    assert!(proj_meta_ok, "cargo metadata [project]: {proj_meta_err}");

    let before_proj = snapshot_tree_digests(&repo_proj);
    let (ok_pp, out_pp, _) = run_hachi(
        &repo_proj,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_pp,
        "root [project] depending on tracing MUST fail preview:\n{out_pp}"
    );
    let vpp: Value = serde_json::from_str(&out_pp).unwrap();
    assert_eq!(vpp["conflicts"][0]["code"], "incompatible_owner", "{vpp}");
    assert_eq!(snapshot_tree_digests(&repo_proj), before_proj);

    // Declaring BOTH `[package]` and `[project]` fails closed!
    write_file(
        &repo_proj.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = []\n\n[package]\nname = \"p1\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[project]\nname = \"p2\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    let (ok_both, out_both, _) = run_hachi(
        &repo_proj,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_both,
        "dual [package]+[project] must fail preview:\n{out_both}"
    );
    let vboth: Value = serde_json::from_str(&out_both).unwrap();
    assert_eq!(
        vboth["conflicts"][0]["code"], "malformed_manifest",
        "{vboth}"
    );

    // 2. Missing `workspace = true` dependency fails closed in both preflight and verify!
    let repo_miss = tmp.path().join("missing-ws-dep");
    init_consumer_repo(&repo_miss, &["rust-sdk"]);
    write_file(
        &repo_miss.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_miss.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nmissing = { workspace = true }\n",
    );
    write_file(&repo_miss.join("sdk/app/src/lib.rs"), "");
    assert!(!run_cargo_metadata(&repo_miss.join("sdk"), true).0);

    let before_miss = snapshot_tree_digests(&repo_miss);
    let (ok_mp, out_mp, _) = run_hachi(
        &repo_miss,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_mp,
        "missing workspace=true dep MUST fail preview:\n{out_mp}"
    );
    let vmp: Value = serde_json::from_str(&out_mp).unwrap();
    assert_eq!(
        vmp["conflicts"][0]["code"], "missing_workspace_dependency",
        "{vmp}"
    );
    assert_eq!(snapshot_tree_digests(&repo_miss), before_miss);

    // Clean install, then inject `missing = { workspace = true }` post-install -> `verify` fails!
    write_file(
        &repo_miss.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    assert!(
        run_hachi(
            &repo_miss,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    write_file(
        &repo_miss.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nmissing = { workspace = true }\n",
    );
    assert!(
        !run_hachi(
            &repo_miss,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // 3. Path dependency `path = ".."` pointing to virtual workspace root fails closed in
    //    preflight and verify (matching `cargo metadata --offline`)!
    let repo_virt = tmp.path().join("virtual-root-path-dep");
    init_consumer_repo(&repo_virt, &["rust-sdk"]);
    write_file(
        &repo_virt.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_virt.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nvirt = { path = \"..\" }\n",
    );
    write_file(&repo_virt.join("sdk/app/src/lib.rs"), "");
    assert!(
        !run_cargo_metadata(&repo_virt.join("sdk"), false).0,
        "cargo metadata (full) must reject path dep to virtual workspace root"
    );

    let before_virt = snapshot_tree_digests(&repo_virt);
    let (ok_vp, out_vp, _) = run_hachi(
        &repo_virt,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_vp,
        "path = '..' to virtual workspace root MUST fail preview:\n{out_vp}"
    );
    let vvp: Value = serde_json::from_str(&out_vp).unwrap();
    assert_eq!(vvp["conflicts"][0]["code"], "malformed_manifest", "{vvp}");
    assert_eq!(snapshot_tree_digests(&repo_virt), before_virt);

    write_file(
        &repo_virt.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    assert!(
        run_hachi(
            &repo_virt,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    write_file(
        &repo_virt.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n\n[dependencies]\nvirt = { path = \"..\" }\n",
    );
    assert!(
        !run_hachi(
            &repo_virt,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // 4. `extras/*/` and `extras/**` vs `extras/*` with ONLY `extras/README.md` under excluded
    //    `extras` MUST match `cargo metadata --no-deps --offline` 100%!
    for (label, pat, should_pass) in [
        ("trailing-slash", "extras/*/", false),
        ("trailing-doublestar", "extras/**", false),
        ("plain-star", "extras/*", true),
    ] {
        let repo_g = tmp.path().join(format!("glob-file-only-{label}"));
        init_consumer_repo(&repo_g, &["rust-sdk"]);
        write_file(
            &repo_g.join("sdk/Cargo.toml"),
            &format!(
                "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"{pat}\"]\nexclude = [\"extras\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n"
            ),
        );
        write_file(
            &repo_g.join("sdk/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&repo_g.join("sdk/app/src/lib.rs"), "");
        write_file(&repo_g.join("sdk/extras/README.md"), "file only\n");

        let (meta_ok, meta_err) = run_cargo_metadata(&repo_g.join("sdk"), true);
        assert_eq!(
            meta_ok, should_pass,
            "{label}: cargo metadata expectation mismatch (stderr={meta_err})"
        );
        let before_g = snapshot_tree_digests(&repo_g);
        let (ok_gi, out_gi, err_gi) = run_hachi(
            &repo_g,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert_eq!(
            ok_gi, should_pass,
            "{label}: hachi install must match cargo metadata:\n{out_gi}\n{err_gi}"
        );
        if should_pass {
            assert!(
                run_hachi(
                    &repo_g,
                    &[
                        "blocks",
                        "verify",
                        "--extra-catalog",
                        &ext_cat_str,
                        "--cache-dir",
                        &dist_str,
                        "--format",
                        "json",
                    ],
                )
                .0,
                "{label}: verify must pass"
            );
        } else {
            assert_eq!(
                snapshot_tree_digests(&repo_g),
                before_g,
                "{label}: rejected glob must perform zero disk writes"
            );
        }
    }
}

#[test]
fn workspace_root_preserves_component_identity_and_rejects_whitespace_ambiguous_paths() {
    let tmp = TempDir::new("ws-root-whitespace-identity");
    let dist_repo = tmp.path().join("hachi-observability-dist");
    let ext_cat = tmp.path().join("ext-catalog");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.to_string_lossy().into_owned();
    let dist_str = dist_repo.to_string_lossy().into_owned();

    let repo = tmp.path().join("repo");
    init_consumer_repo(&repo, &["rust-sdk"]);

    // Create three distinct standalone Cargo workspaces: `"sdk"`, `"sdk "` (trailing ASCII space),
    // and `"sdk\u{2009}"` (trailing Unicode thin space).
    for dir_name in ["sdk", "sdk ", "sdk\u{2009}"] {
        let ws = repo.join(dir_name);
        write_file(
            &ws.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &ws.join("app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&ws.join("app/src/lib.rs"), "");
    }

    let before_all = snapshot_tree_digests(&repo);

    // Both trailing ASCII space (`"sdk /."`) and Unicode thin space (`"sdk\u{2009}/."`) MUST be
    // rejected BEFORE any writes (never collapsing onto `"sdk"`!).
    for bad_root in ["sdk /.", "sdk\u{2009}/.", "sdk ", " sdk", "   "] {
        for approve in [false, true] {
            let mut args = vec![
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--workspace-root",
                bad_root,
                "--mode",
                "reference",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ];
            if approve {
                args.push("--approve");
            }
            let (ok, out, err) = run_hachi(&repo, &args);
            assert!(
                !ok,
                "ambiguous workspace_root {bad_root:?} (approve={approve}) MUST fail closed:\n{out}\n{err}"
            );
            assert_eq!(
                snapshot_tree_digests(&repo),
                before_all,
                "rejected workspace_root {bad_root:?} MUST leave sdk and sibling whitespace dirs completely untouched"
            );
        }
    }

    // Harmless canonical dot-alias `"sdk/./"` MUST continue to pass, writing ONLY into `sdk/`
    // and recording `workspace_root = "sdk"` in `.hachi/blocks.lock.toml`.
    let before_space_ws = snapshot_tree_digests(&repo.join("sdk "));
    let before_thin_ws = snapshot_tree_digests(&repo.join("sdk\u{2009}"));
    let (ok_dot, out_dot, err_dot) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--workspace-root",
            "sdk/./",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_dot,
        "harmless alias 'sdk/./' MUST pass:\n{out_dot}\n{err_dot}"
    );
    assert!(
        repo.join("sdk/crates/shared/observability/infrastructure/Cargo.toml")
            .is_file()
    );
    assert_eq!(
        snapshot_tree_digests(&repo.join("sdk ")),
        before_space_ws,
        "'sdk ' must remain untouched"
    );
    assert_eq!(
        snapshot_tree_digests(&repo.join("sdk\u{2009}")),
        before_thin_ws,
        "'sdk\\u{{2009}}' must remain untouched"
    );
    let lock_path = repo.join(".hachi/blocks.lock.toml");
    let clean_lock = fs::read_to_string(&lock_path).unwrap();
    assert!(
        clean_lock.contains("workspace_root = \"sdk\""),
        "lockfile must record exact canonical workspace_root:\n{clean_lock}"
    );
    assert!(
        run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0,
        "clean install via 'sdk/./' must pass verify"
    );

    // Tampered lockfile with whitespace-ambiguous `workspace_root` MUST fail closed in `verify`!
    for tampered_ws in ["sdk /.", "sdk\u{2009}/."] {
        let tampered_lock = clean_lock.replace(
            "workspace_root = \"sdk\"",
            &format!("workspace_root = \"{tampered_ws}\""),
        );
        write_file(&lock_path, &tampered_lock);
        let (ok_v, out_v, err_v) = run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_v,
            "verify MUST reject tampered whitespace workspace_root {tampered_ws:?}:\n{out_v}\n{err_v}"
        );
        let v: Value = serde_json::from_str(&out_v).unwrap();
        assert_eq!(v["ok"], false, "{v}");
        assert_eq!(v["blocks"][0]["wiring_ok"], false, "{v}");
    }
}

#[test]
fn cargo_membership_default_members_ancestor_captures_unexcluded_subtrees_and_symlinks() {
    let tmp = TempDir::new("cargo-membership-parity");
    let dist_repo = tmp.path().join("hachi-observability-dist");
    let ext_cat = tmp.path().join("ext-catalog");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.to_string_lossy().into_owned();
    let dist_str = dist_repo.to_string_lossy().into_owned();

    let run_cargo_metadata = |ws_dir: &Path| -> (bool, String, String) {
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .output()
            .expect("cargo metadata");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // -------------------------------------------------------------------------
    // 2a. `[workspace].default-members` globs vs exact literals
    // -------------------------------------------------------------------------
    let repo_dm = tmp.path().join("default-members-glob");
    init_consumer_repo(&repo_dm, &["rust-sdk"]);
    write_file(
        &repo_dm.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\ndefault-members = [\"crates/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_dm.join("sdk/crates/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_dm.join("sdk/crates/app/src/lib.rs"), "");
    assert!(
        run_cargo_metadata(&repo_dm.join("sdk")).0,
        "pre-install default-members = [\"crates/*\"] with only crates/app is valid in Cargo"
    );

    let before_dm = snapshot_tree_digests(&repo_dm);
    let (ok_dm, out_dm, err_dm) = run_hachi(
        &repo_dm,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_dm,
        "default-members = [\"crates/*\"] creating non-member crates/shared MUST fail preflight:\n{out_dm}\n{err_dm}"
    );
    assert_eq!(
        snapshot_tree_digests(&repo_dm),
        before_dm,
        "rejected default-members glob must perform zero writes"
    );

    // Positive control: exact `default-members = ["crates/app"]` passes install, Cargo, and verify.
    write_file(
        &repo_dm.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/app\"]\ndefault-members = [\"crates/app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    let (ok_dm_ok, out_dm_ok, err_dm_ok) = run_hachi(
        &repo_dm,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_dm_ok,
        "exact default-members = [\"crates/app\"] MUST pass:\n{out_dm_ok}\n{err_dm_ok}"
    );
    assert!(run_cargo_metadata(&repo_dm.join("sdk")).0);
    assert!(
        run_hachi(
            &repo_dm,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // Post-install drift to `default-members = ["crates/*"]` breaks Cargo AND fails `verify`!
    let installed_cargo = fs::read_to_string(repo_dm.join("sdk/Cargo.toml")).unwrap();
    write_file(
        &repo_dm.join("sdk/Cargo.toml"),
        &installed_cargo.replace(
            "default-members = [\"crates/app\"]",
            "default-members = [\"crates/*\"]",
        ),
    );
    assert!(
        !run_cargo_metadata(&repo_dm.join("sdk")).0,
        "Cargo must reject post-install default-members = [\"crates/*\"]"
    );
    assert!(
        !run_hachi(
            &repo_dm,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0,
        "verify must reject post-install default-members = [\"crates/*\"]"
    );

    // -------------------------------------------------------------------------
    // 2b. Enclosing ancestor `[workspace].members` & `default-members` capturing child dirs/crates
    // -------------------------------------------------------------------------
    for (label, parent_ws_toml, parent_ws_excluded_toml, sample_crate_rel) in [
        (
            "parent-captures-intermediate-dir",
            "[workspace]\nresolver = \"3\"\nmembers = [\"*/crates/*\"]\n",
            "[workspace]\nresolver = \"3\"\nmembers = [\"*/crates/*\"]\nexclude = [\"sdk\"]\n",
            "server/crates/sample",
        ),
        (
            "parent-captures-generated-domain-crate",
            "[workspace]\nresolver = \"3\"\nmembers = [\"*/crates/shared/*/domain\"]\n",
            "[workspace]\nresolver = \"3\"\nmembers = [\"*/crates/shared/*/domain\"]\nexclude = [\"sdk\"]\n",
            "server/crates/shared/sample/domain",
        ),
    ] {
        let repo_anc = tmp.path().join(label);
        init_consumer_repo(&repo_anc, &["rust-sdk"]);
        write_file(&repo_anc.join("Cargo.toml"), parent_ws_toml);
        write_file(
            &repo_anc.join(format!("{sample_crate_rel}/Cargo.toml")),
            "[package]\nname = \"sample\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(&repo_anc.join(format!("{sample_crate_rel}/src/lib.rs")), "");
        write_file(
            &repo_anc.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &repo_anc.join("sdk/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&repo_anc.join("sdk/app/src/lib.rs"), "");

        assert!(
            run_cargo_metadata(&repo_anc).0,
            "{label}: parent cargo metadata must pass before install"
        );
        assert!(
            run_cargo_metadata(&repo_anc.join("sdk")).0,
            "{label}: child cargo metadata must pass before install"
        );

        let before_anc = snapshot_tree_digests(&repo_anc);
        let (ok_anc, out_anc, err_anc) = run_hachi(
            &repo_anc,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_anc,
            "{label}: unexcluded enclosing parent glob MUST fail preflight:\n{out_anc}\n{err_anc}"
        );
        assert_eq!(
            snapshot_tree_digests(&repo_anc),
            before_anc,
            "{label}: rejected ancestor capture must perform zero writes"
        );

        // Positive control: parent `exclude = ["sdk"]` passes install, Cargo, and verify!
        write_file(&repo_anc.join("Cargo.toml"), parent_ws_excluded_toml);
        let (ok_excl, out_excl, err_excl) = run_hachi(
            &repo_anc,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            ok_excl,
            "{label}: parent exclude=['sdk'] MUST pass:\n{out_excl}\n{err_excl}"
        );
        assert!(
            run_cargo_metadata(&repo_anc).0,
            "{label}: parent cargo metadata must pass with exclude=['sdk']"
        );
        assert!(
            run_cargo_metadata(&repo_anc.join("sdk")).0,
            "{label}: child cargo metadata must pass"
        );
        assert!(
            run_hachi(
                &repo_anc,
                &[
                    "blocks",
                    "verify",
                    "--extra-catalog",
                    &ext_cat_str,
                    "--cache-dir",
                    &dist_str,
                    "--format",
                    "json",
                ],
            )
            .0,
            "{label}: verify must pass with exclude=['sdk']"
        );

        // Post-install removal of parent `exclude = ["sdk"]` breaks parent Cargo AND fails verify!
        write_file(&repo_anc.join("Cargo.toml"), parent_ws_toml);
        assert!(
            !run_cargo_metadata(&repo_anc).0,
            "{label}: removing parent exclude=['sdk'] must break parent cargo metadata"
        );
        assert!(
            !run_hachi(
                &repo_anc,
                &[
                    "blocks",
                    "verify",
                    "--extra-catalog",
                    &ext_cat_str,
                    "--cache-dir",
                    &dist_str,
                    "--format",
                    "json",
                ],
            )
            .0,
            "{label}: verify must catch post-install unexcluded ancestor capture"
        );
    }

    // -------------------------------------------------------------------------
    // 2c. Re-expanding existing disk subtrees under newly un-excluded planned literal members
    // -------------------------------------------------------------------------
    for (label, has_cargo_with_tracing) in [
        ("unexcluded-non-crate-example-dir", false),
        ("unexcluded-crate-using-tracing", true),
    ] {
        let repo_unex = tmp.path().join(label);
        init_consumer_repo(&repo_unex, &["rust-sdk"]);
        write_file(
            &repo_unex.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"crates/shared/**/examples/*\"]\nexclude = [\"crates/shared\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &repo_unex.join("sdk/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&repo_unex.join("sdk/app/src/lib.rs"), "");
        if has_cargo_with_tracing {
            write_file(
                &repo_unex.join(
                    "sdk/crates/shared/observability/infrastructure/examples/sample/Cargo.toml",
                ),
                "[package]\nname = \"sample-example\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ntracing = \"0.1\"\n",
            );
            write_file(
                &repo_unex.join(
                    "sdk/crates/shared/observability/infrastructure/examples/sample/src/lib.rs",
                ),
                "",
            );
        } else {
            write_file(
                &repo_unex.join(
                    "sdk/crates/shared/observability/infrastructure/examples/sample/README.md",
                ),
                "non-crate example directory\n",
            );
        }

        assert!(
            run_cargo_metadata(&repo_unex.join("sdk")).0,
            "{label}: pre-install workspace must be valid in Cargo while crates/shared is excluded"
        );

        let before_unex = snapshot_tree_digests(&repo_unex);
        let (ok_unex, out_unex, err_unex) = run_hachi(
            &repo_unex,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_unex,
            "{label}: un-excluded pre-existing subtree MUST fail preflight BEFORE writes:\n{out_unex}\n{err_unex}"
        );
        assert_eq!(
            snapshot_tree_digests(&repo_unex),
            before_unex,
            "{label}: rejected un-excluded subtree must perform ZERO disk writes"
        );
    }

    // Clean companion for 2c (excluded raw-hit example elsewhere; nothing conflicting under observability):
    let repo_clean_unex = tmp.path().join("unexcluded-clean-companion");
    init_consumer_repo(&repo_clean_unex, &["rust-sdk"]);
    write_file(
        &repo_clean_unex.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"crates/shared/**/examples/*\"]\nexclude = [\"crates/shared\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_clean_unex.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_clean_unex.join("sdk/app/src/lib.rs"), "");
    write_file(
        &repo_clean_unex.join("sdk/crates/shared/other/examples/clean/README.md"),
        "still excluded under crates/shared\n",
    );
    assert!(run_cargo_metadata(&repo_clean_unex.join("sdk")).0);
    let (ok_cu, out_cu, err_cu) = run_hachi(
        &repo_clean_unex,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_cu,
        "clean un-excluded companion MUST pass install:\n{out_cu}\n{err_cu}"
    );
    assert!(run_cargo_metadata(&repo_clean_unex.join("sdk")).0);
    assert!(
        run_hachi(
            &repo_clean_unex,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // -------------------------------------------------------------------------
    // 2d. Symlinks matching `[workspace].members` globs (duplicate AND unique pkg names)
    // -------------------------------------------------------------------------
    #[cfg(unix)]
    {
        for (label, linked_pkg_name) in [
            (
                "symlink-duplicate-pkg",
                "shared-observability-infrastructure",
            ),
            ("symlink-unique-pkg", "unique-vendor-plugin"),
        ] {
            let repo_sym = tmp.path().join(label);
            init_consumer_repo(&repo_sym, &["rust-sdk"]);
            write_file(
                &repo_sym.join("vendor/linked/Cargo.toml"),
                &format!(
                    "[package]\nname = \"{linked_pkg_name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
                ),
            );
            write_file(&repo_sym.join("vendor/linked/src/lib.rs"), "");
            write_file(
                &repo_sym.join("sdk/Cargo.toml"),
                "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"plugins/*\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
            );
            write_file(
                &repo_sym.join("sdk/app/Cargo.toml"),
                "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
            );
            write_file(&repo_sym.join("sdk/app/src/lib.rs"), "");
            write_file(
                &repo_sym.join("sdk/plugins/first/Cargo.toml"),
                "[package]\nname = \"first-plugin\"\nversion.workspace = true\nedition.workspace = true\n",
            );
            write_file(&repo_sym.join("sdk/plugins/first/src/lib.rs"), "");
            std::os::unix::fs::symlink("../../vendor/linked", repo_sym.join("sdk/plugins/linked"))
                .unwrap();

            let (cm_ok, cm_out, cm_err) = run_cargo_metadata(&repo_sym.join("sdk"));
            assert!(cm_ok, "{label}: cargo metadata failed: {cm_err}");
            assert!(
                cm_out.contains(linked_pkg_name),
                "{label}: cargo metadata must enumerate symlinked member {linked_pkg_name}"
            );

            let before_sym = snapshot_tree_digests(&repo_sym);
            let (ok_sym, out_sym, err_sym) = run_hachi(
                &repo_sym,
                &[
                    "blocks",
                    "install",
                    "rust-observability",
                    "--target",
                    "rust-sdk",
                    "--mode",
                    "reference",
                    "--approve",
                    "--extra-catalog",
                    &ext_cat_str,
                    "--cache-dir",
                    &dist_str,
                    "--format",
                    "json",
                ],
            );
            assert!(
                !ok_sym,
                "{label}: symlink matching [workspace].members glob MUST fail closed before writes:\n{out_sym}\n{err_sym}"
            );
            assert_eq!(
                snapshot_tree_digests(&repo_sym),
                before_sym,
                "{label}: rejected matching symlink must perform zero writes"
            );
        }

        // Positive control: real non-conflicting directory passes, unrelated/excluded symlinks
        // remain unaffected, and adding a matching symlink post-install fails `verify`!
        let repo_real = tmp.path().join("symlink-controls");
        init_consumer_repo(&repo_real, &["rust-sdk"]);
        write_file(
            &repo_real.join("vendor/linked/Cargo.toml"),
            "[package]\nname = \"unique-vendor-plugin\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(&repo_real.join("vendor/linked/src/lib.rs"), "");
        write_file(
            &repo_real.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"plugins/*\"]\nexclude = [\"plugins/excluded_link\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &repo_real.join("sdk/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&repo_real.join("sdk/app/src/lib.rs"), "");
        write_file(
            &repo_real.join("sdk/plugins/first/Cargo.toml"),
            "[package]\nname = \"first-plugin\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&repo_real.join("sdk/plugins/first/src/lib.rs"), "");
        fs::create_dir_all(repo_real.join("sdk/docs")).unwrap();
        std::os::unix::fs::symlink(
            "../../vendor/linked",
            repo_real.join("sdk/docs/unrelated_link"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            "../../vendor/linked",
            repo_real.join("sdk/plugins/excluded_link"),
        )
        .unwrap();

        assert!(run_cargo_metadata(&repo_real.join("sdk")).0);
        let (ok_real, out_real, err_real) = run_hachi(
            &repo_real,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            ok_real,
            "real directory + unrelated/excluded symlinks MUST pass:\n{out_real}\n{err_real}"
        );
        assert!(run_cargo_metadata(&repo_real.join("sdk")).0);
        assert!(
            run_hachi(
                &repo_real,
                &[
                    "blocks",
                    "verify",
                    "--extra-catalog",
                    &ext_cat_str,
                    "--cache-dir",
                    &dist_str,
                    "--format",
                    "json",
                ],
            )
            .0
        );

        // Post-install injection of matching non-excluded symlink MUST fail `verify`!
        std::os::unix::fs::symlink("../../vendor/linked", repo_real.join("sdk/plugins/linked"))
            .unwrap();
        assert!(
            !run_hachi(
                &repo_real,
                &[
                    "blocks",
                    "verify",
                    "--extra-catalog",
                    &ext_cat_str,
                    "--cache-dir",
                    &dist_str,
                    "--format",
                    "json",
                ],
            )
            .0,
            "verify MUST refuse post-install symlink matching [workspace].members glob"
        );
    }
}

#[test]
fn reference_git_url_validation_rejects_invalid_urls_in_install_and_verify() {
    let tmp = TempDir::new("reference-git-url-validation");
    let (clock_dist_repo, _clock_rev, _dist_files, _dist_sha) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_dist_str = clock_dist_repo.to_string_lossy().into_owned();
    let clock_file_url = format!("file://{}", clock_dist_repo.display());

    // Build an isolated extra-catalog manifest pointing at the local self-contained clock fixture
    // so the test is 100% offline and independent of any external cache.
    let ext_cat = tmp.path().join("ext-catalog");
    let tpl_src = stack_root().join("catalog/templates/rust-clock");
    let tpl_dst = ext_cat.join("templates/rust-clock");
    copy_dir_recursive(&tpl_src, &tpl_dst);
    let mut tpl_entries = Vec::new();
    for entry in fs::read_dir(&tpl_dst).unwrap() {
        let p = entry.unwrap().path();
        if p.is_file() {
            let name = p.file_name().unwrap().to_str().unwrap().to_string();
            let sha = sha256_hex(fs::read(&p).unwrap());
            tpl_entries.push((name, sha));
        }
    }
    let tpl_tree_sha = canonical_manifest_sha(&tpl_entries);
    let mut manifest = format!(
        r#"schema_version = 1
id = "rust-clock"
version = "0.1.0"
title = "Hexagonal Clock"
summary = "Pure clock port and adapters"
category = "time"
capability = "clock"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "std"
targets = ["rust-backend", "rust-sdk", "rust-runtime"]
msrv = "1.89"
license = "Apache-2.0"
availability = "installable"
features = ["wall-clock"]
tags = ["clock"]
requires_blocks = []
wraps_external = []
incompatible_external_owners = []
supported_modes = ["reference", "copy"]
default_mode = "reference"
reuse_kernel_port = false

[target_slots]
rust-backend = "time"
rust-runtime = "clock"
rust-sdk = "clock"

[provenance]
repo = "{clock_file_url}"
subdir = "."
tag = "v0.1.0"
rev = "{_clock_rev}"
distribution_tree_sha256 = "{_dist_sha}"
templates_dir = "templates/rust-clock"
templates_tree_sha256 = "{tpl_tree_sha}"
notice_path = "NOTICE"
update_policy = "pinned"

[reference]
package_name = "hachi-clock"
package_version = "0.1.0"
default_features = false
optional_features = []

[reference.target_gated_features]

[[reference.facade_files]]
source = "ref_lib.rs"
dest = "src/lib.rs"

[[reference.facade_files]]
source = "ref_adapters_mod.rs"
dest = "src/adapters/mod.rs"

[[reference.facade_files]]
source = "ref_facade.rs"
dest = "src/adapters/facade.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/lib.rs"
dest = "src/lib.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/errors/mod.rs"
dest = "src/errors/mod.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/errors/clock_error.rs"
dest = "src/errors/clock_error.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/interfaces/mod.rs"
dest = "src/interfaces/mod.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/interfaces/clock_port.rs"
dest = "src/interfaces/clock_port.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/models/mod.rs"
dest = "src/models/mod.rs"

[[port_copy_files]]
source = "runtime/crates/clock/domain/src/models/timestamp.rs"
dest = "src/models/timestamp.rs"
"#
    );
    for (p, h) in &tpl_entries {
        manifest.push_str(&format!(
            "\n[[template_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
        ));
    }
    for (p, h) in &_dist_files {
        manifest.push_str(&format!(
            "\n[[distribution_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
        ));
    }
    write_file(&ext_cat.join("blocks/rust-clock.toml"), &manifest);
    let ext_cat_str = ext_cat.to_string_lossy().into_owned();

    let repo = tmp.path().join("consumer");
    init_consumer_repo(&repo, &["rust-sdk"]);
    write_file(
        &repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo.join("sdk/app/src/lib.rs"), "");

    let before = snapshot_tree_digests(&repo);
    for bad_url in [
        clock_dist_str.as_str(),
        "",
        "https://example.com/with space.git",
        "git@github.com:org/repo.git",
    ] {
        for approve in [false, true] {
            let mut args = vec![
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--reference-git-url",
                bad_url,
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ];
            if approve {
                args.push("--approve");
            }
            let (ok, out, err) = run_hachi(&repo, &args);
            assert!(
                !ok,
                "invalid --reference-git-url {bad_url:?} (approve={approve}) MUST fail before writes:\n{out}\n{err}"
            );
            assert_eq!(
                snapshot_tree_digests(&repo),
                before,
                "rejected --reference-git-url {bad_url:?} must leave disk untouched"
            );
        }
    }

    // Positive control: `file:///...` passes install, real `cargo metadata`, and `verify`!
    let (ok_good, out_good, err_good) = run_hachi(
        &repo,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--reference-git-url",
            &clock_file_url,
            "--approve",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &clock_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_good,
        "valid file:// URL MUST pass install:\n{out_good}\n{err_good}"
    );
    let cm = Command::new("cargo")
        .current_dir(repo.join("sdk"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .output()
        .unwrap();
    assert!(
        cm.status.success(),
        "cargo metadata must succeed for file:// git URL: {}",
        String::from_utf8_lossy(&cm.stderr)
    );
    assert!(
        run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // Tampering BOTH `Cargo.toml` and `.hachi/blocks.lock.toml` to an invalid git URL MUST fail
    // `verify` (even though Cargo.toml and lockfile agree with each other!).
    let orig_cargo = fs::read_to_string(repo.join("sdk/Cargo.toml")).unwrap();
    let orig_lock = fs::read_to_string(repo.join(".hachi/blocks.lock.toml")).unwrap();
    for bad_url in [
        clock_dist_str.as_str(),
        "https://example.com/with space.git",
    ] {
        write_file(
            &repo.join("sdk/Cargo.toml"),
            &orig_cargo.replace(&clock_file_url, bad_url),
        );
        write_file(
            &repo.join(".hachi/blocks.lock.toml"),
            &orig_lock.replace(&clock_file_url, bad_url),
        );
        if bad_url == clock_dist_str {
            let cm_bad = Command::new("cargo")
                .current_dir(repo.join("sdk"))
                .args([
                    "metadata",
                    "--format-version",
                    "1",
                    "--no-deps",
                    "--offline",
                ])
                .output()
                .unwrap();
            assert!(
                !cm_bad.status.success(),
                "cargo metadata must reject plain filesystem path git URL"
            );
        }
        let (ok_v, out_v, err_v) = run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_v,
            "verify MUST reject tampered invalid git URL {bad_url:?}:\n{out_v}\n{err_v}"
        );
    }
}

#[test]
fn custom_catalog_closure_owners_final_missing_deps_lock_manifests_and_orphan_refusal() {
    let tmp = TempDir::new("custom-catalog-edge-cases");
    let obs_dist = tmp.path().join("hachi-observability-dist");
    let obs_cat = tmp.path().join("obs-catalog");
    let _obs_rev = build_observability_dist_and_catalog(&obs_dist, &obs_cat);
    let obs_cat_str = obs_cat.to_string_lossy().into_owned();
    let obs_dist_str = obs_dist.to_string_lossy().into_owned();

    // Helper to build a custom `test-clock` external catalog + distribution directory cleanly.
    #[allow(clippy::too_many_arguments)]
    let build_test_clock_catalog =
        |cat_dir: &Path,
         dist_dir: &Path,
         version: &str,
         slot: &str,
         requires_obs: bool,
         wraps_external: &[&str],
         incompatible_external: &[&str],
         include_port_files: bool,
         copy_files: &[(&str, &str, &str)],
         ref_package_name: Option<&str>| {
            let notice = format!("test-clock {version}\nApache-2.0\n");
            let port_lib = format!("pub const PORT_VERSION: &str = \"{version}\";\n");
            write_file(&dist_dir.join("NOTICE"), &notice);
            write_file(&dist_dir.join("port/lib.rs"), &port_lib);
            let dist_entries = vec![
                ("NOTICE".to_string(), sha256_hex(notice.as_bytes())),
                ("port/lib.rs".to_string(), sha256_hex(port_lib.as_bytes())),
            ];
            let dist_tree_sha = canonical_manifest_sha(&dist_entries);

            let mut tpl_entries = Vec::new();
            for &(tpl_name, _dest, content) in copy_files {
                write_file(
                    &cat_dir.join(format!("templates/test-clock/{tpl_name}")),
                    content,
                );
                tpl_entries.push((tpl_name.to_string(), sha256_hex(content.as_bytes())));
            }
            let tpl_tree_sha = canonical_manifest_sha(&tpl_entries);

            let req_toml = if requires_obs {
                "[\"rust-observability\"]"
            } else {
                "[]"
            };
            let wraps_toml = wraps_external
                .iter()
                .map(|s| format!("\"{s}\""))
                .collect::<Vec<_>>()
                .join(", ");
            let incompat_toml = incompatible_external
                .iter()
                .map(|s| format!("\"{s}\""))
                .collect::<Vec<_>>()
                .join(", ");

            let mut manifest = format!(
                r#"schema_version = 1
id = "test-clock"
version = "{version}"
title = "Test Clock"
summary = "Custom test clock block"
category = "time"
capability = "{slot}"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "std"
targets = ["rust-sdk", "rust-backend", "rust-runtime"]
msrv = "1.89"
license = "Apache-2.0"
availability = "installable"
features = []
tags = ["clock"]
requires_blocks = {req_toml}
wraps_external = [{wraps_toml}]
incompatible_external_owners = [{incompat_toml}]
supported_modes = ["copy"]
default_mode = "copy"
reuse_kernel_port = false

[target_slots]
rust-sdk = "{slot}"
rust-backend = "{slot}"
rust-runtime = "{slot}"

[provenance]
repo = "https://github.com/OpenGigantic/test-clock.git"
subdir = "."
tag = "v{version}"
rev = "1111111111111111111111111111111111111111"
distribution_tree_sha256 = "{dist_tree_sha}"
templates_dir = "templates/test-clock"
templates_tree_sha256 = "{tpl_tree_sha}"
notice_path = "NOTICE"
update_policy = "pinned"
"#
            );
            if let Some(pkg) = ref_package_name {
                manifest.push_str(&format!(
                    r#"
[reference]
package_name = "{pkg}"
package_version = "{version}"
default_features = false
optional_features = []

[reference.target_gated_features]
"#
                ));
            }
            if include_port_files {
                manifest.push_str(
                    "\n[[port_copy_files]]\nsource = \"port/lib.rs\"\ndest = \"src/lib.rs\"\n",
                );
            }
            for &(tpl_name, dest, _) in copy_files {
                manifest.push_str(&format!(
                "\n[[copy_files]]\nfrom = \"template\"\nsource = \"{tpl_name}\"\ndest = \"{dest}\"\n"
            ));
            }
            for (p, h) in &tpl_entries {
                manifest.push_str(&format!(
                    "\n[[template_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
                ));
            }
            for (p, h) in &dist_entries {
                manifest.push_str(&format!(
                    "\n[[distribution_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
                ));
            }
            write_file(&cat_dir.join("blocks/test-clock.toml"), &manifest);
        };

    // -------------------------------------------------------------------------
    // 4a-1. Multi-block closure `new_owners` overlay & incompatible-external-owner check
    // -------------------------------------------------------------------------
    let cat_4a_conflict = tmp.path().join("cat-4a-conflict");
    let dist_4a_conflict = tmp.path().join("dist-4a-conflict");
    build_test_clock_catalog(
        &cat_4a_conflict,
        &dist_4a_conflict,
        "0.1.0",
        "clock",
        true,
        &["tracing"],
        &["tracing"],
        true,
        &[(
            "copy_lib.rs",
            "src/lib.rs",
            "pub use {{domain_crate}}::PORT_VERSION;\n",
        )],
        None,
    );
    let repo_4a1 = tmp.path().join("repo-4a1");
    init_consumer_repo(&repo_4a1, &["rust-sdk"]);
    write_file(
        &repo_4a1.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_4a1.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_4a1.join("sdk/app/src/lib.rs"), "");

    let before_4a1 = snapshot_tree_digests(&repo_4a1);
    let (ok_4a1, out_4a1, err_4a1) = run_hachi(
        &repo_4a1,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &obs_cat_str,
            "--extra-catalog",
            cat_4a_conflict.to_str().unwrap(),
            "--cache-dir",
            &obs_dist_str,
            "--cache-dir",
            dist_4a_conflict.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_4a1,
        "multi-block closure with overlapping 'tracing' owners MUST fail preflight before writes:\n{out_4a1}\n{err_4a1}"
    );
    assert_eq!(snapshot_tree_digests(&repo_4a1), before_4a1);

    // Positive control: disjoint external owner `"extra-tracing"` passes install + verify!
    let cat_4a_ctrl = tmp.path().join("cat-4a-ctrl");
    let dist_4a_ctrl = tmp.path().join("dist-4a-ctrl");
    build_test_clock_catalog(
        &cat_4a_ctrl,
        &dist_4a_ctrl,
        "0.1.0",
        "clock",
        true,
        &["extra-tracing"],
        &["extra-tracing"],
        true,
        &[(
            "copy_lib.rs",
            "src/lib.rs",
            "pub use {{domain_crate}}::PORT_VERSION;\n",
        )],
        None,
    );
    let (ok_4a1_ctrl, out_4a1_ctrl, err_4a1_ctrl) = run_hachi(
        &repo_4a1,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &obs_cat_str,
            "--extra-catalog",
            cat_4a_ctrl.to_str().unwrap(),
            "--cache-dir",
            &obs_dist_str,
            "--cache-dir",
            dist_4a_ctrl.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        ok_4a1_ctrl,
        "disjoint 'extra-tracing' closure control MUST pass:\n{out_4a1_ctrl}\n{err_4a1_ctrl}"
    );
    assert!(
        run_hachi(
            &repo_4a1,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &obs_cat_str,
                "--extra-catalog",
                cat_4a_ctrl.to_str().unwrap(),
                "--cache-dir",
                &obs_dist_str,
                "--cache-dir",
                dist_4a_ctrl.to_str().unwrap(),
                "--format",
                "json",
            ],
        )
        .0
    );

    // -------------------------------------------------------------------------
    // 4a-2. Missing `[workspace.dependencies]` key on FINAL generated crate edges
    // -------------------------------------------------------------------------
    let cat_4a_noport = tmp.path().join("cat-4a-noport");
    let dist_4a_noport = tmp.path().join("dist-4a-noport");
    build_test_clock_catalog(
        &cat_4a_noport,
        &dist_4a_noport,
        "0.1.0",
        "clock",
        false,
        &[],
        &[],
        false, // Empty [[port_copy_files]] -> leaves `shared-clock-domain.workspace = true` undefined!
        &[("copy_lib.rs", "src/lib.rs", "pub fn noop() {}\n")],
        None,
    );
    let repo_4a2 = tmp.path().join("repo-4a2");
    init_consumer_repo(&repo_4a2, &["rust-sdk"]);
    write_file(
        &repo_4a2.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_4a2.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_4a2.join("sdk/app/src/lib.rs"), "");

    let before_4a2 = snapshot_tree_digests(&repo_4a2);
    let (ok_4a2, out_4a2, _err_4a2) = run_hachi(
        &repo_4a2,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--extra-catalog",
            cat_4a_noport.to_str().unwrap(),
            "--cache-dir",
            dist_4a_noport.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_4a2,
        "empty [[port_copy_files]] leaving undefined shared-clock-domain.workspace=true MUST fail preview:\n{out_4a2}"
    );
    let v4a2: Value = serde_json::from_str(&out_4a2).unwrap();
    assert!(
        v4a2["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "missing_workspace_dependency"),
        "expected missing_workspace_dependency conflict: {v4a2}"
    );
    assert_eq!(snapshot_tree_digests(&repo_4a2), before_4a2);

    // -------------------------------------------------------------------------
    // 4b. Missing catalog manifest for an affected existing lock row MUST fail closed!
    // -------------------------------------------------------------------------
    let cat_4b = tmp.path().join("cat-4b");
    let dist_4b = tmp.path().join("dist-4b");
    build_test_clock_catalog(
        &cat_4b,
        &dist_4b,
        "0.1.0",
        "clock",
        false,
        &[],
        &[],
        true,
        &[(
            "copy_lib.rs",
            "src/lib.rs",
            "pub use {{domain_crate}}::PORT_VERSION;\n",
        )],
        Some("hachi-clock"),
    );
    let (clock_dist_repo, _, _, _) = create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_file_url = format!("file://{}", clock_dist_repo.display());

    let repo_4b = tmp.path().join("repo-4b");
    init_consumer_repo(&repo_4b, &["rust-sdk", "rust-backend"]);
    write_file(
        &repo_4b.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_4b.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_4b.join("sdk/app/src/lib.rs"), "");

    assert!(
        run_hachi(
            &repo_4b,
            &[
                "blocks",
                "install",
                "test-clock",
                "--target",
                "rust-sdk",
                "--workspace-root",
                "sdk",
                "--mode",
                "copy",
                "--approve",
                "--extra-catalog",
                cat_4b.to_str().unwrap(),
                "--cache-dir",
                dist_4b.to_str().unwrap(),
                "--format",
                "json",
            ],
        )
        .0
    );

    // Now attempt installing stock `rust-clock --mode reference` in the SAME `sdk` workspace
    // WITHOUT `--extra-catalog` -> MUST fail closed with `missing_lock_block_manifest` before writes!
    let before_4b = snapshot_tree_digests(&repo_4b);
    let (ok_4b_prev, out_4b_prev, _err_4b_prev) = run_hachi(
        &repo_4b,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--workspace-root",
            "sdk",
            "--mode",
            "reference",
            "--reference-git-url",
            &clock_file_url,
            "--cache-dir",
            clock_dist_repo.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_4b_prev,
        "omitting --extra-catalog when modifying a workspace containing a locked custom block MUST fail preview:\n{out_4b_prev}"
    );
    let v4b: Value = serde_json::from_str(&out_4b_prev).unwrap();
    assert!(
        v4b["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "missing_lock_block_manifest"),
        "expected missing_lock_block_manifest conflict: {v4b}"
    );
    assert_eq!(snapshot_tree_digests(&repo_4b), before_4b);

    let (ok_4b_apply, out_4b_apply, err_4b_apply) = run_hachi(
        &repo_4b,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-backend",
            "--workspace-root",
            "sdk",
            "--mode",
            "reference",
            "--reference-git-url",
            &clock_file_url,
            "--approve",
            "--cache-dir",
            clock_dist_repo.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_4b_apply,
        "apply without --extra-catalog MUST fail closed:\n{out_4b_apply}\n{err_4b_apply}"
    );
    assert_eq!(snapshot_tree_digests(&repo_4b), before_4b);

    // -------------------------------------------------------------------------
    // 4c. Refuse orphaned managed files, members, or owners on upgrade `0.1.0 -> 0.2.0`
    // -------------------------------------------------------------------------
    let cat_v1 = tmp.path().join("cat-4c-v1");
    let dist_v1 = tmp.path().join("dist-4c-v1");
    build_test_clock_catalog(
        &cat_v1,
        &dist_v1,
        "0.1.0",
        "clock",
        false,
        &[],
        &[],
        true,
        &[
            (
                "copy_lib.rs",
                "src/lib.rs",
                "pub mod old;\npub use {{domain_crate}}::PORT_VERSION;\n",
            ),
            (
                "copy_old.rs",
                "src/old.rs",
                "pub fn old_v1() -> u32 { 1 }\n",
            ),
        ],
        None,
    );
    let repo_4c = tmp.path().join("repo-4c");
    init_consumer_repo(&repo_4c, &["rust-sdk"]);
    write_file(
        &repo_4c.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_4c.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_4c.join("sdk/app/src/lib.rs"), "");

    assert!(
        run_hachi(
            &repo_4c,
            &[
                "blocks",
                "install",
                "test-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "copy",
                "--approve",
                "--extra-catalog",
                cat_v1.to_str().unwrap(),
                "--cache-dir",
                dist_v1.to_str().unwrap(),
                "--format",
                "json",
            ],
        )
        .0
    );

    // Attempt 1: v0.2.0 changes slot `clock -> time` (would orphan old files, members, and owner!)
    let cat_v2_slot = tmp.path().join("cat-4c-v2-slot");
    let dist_v2_slot = tmp.path().join("dist-4c-v2-slot");
    build_test_clock_catalog(
        &cat_v2_slot,
        &dist_v2_slot,
        "0.2.0",
        "time",
        false,
        &[],
        &[],
        true,
        &[
            (
                "copy_lib.rs",
                "src/lib.rs",
                "pub mod old;\npub use {{domain_crate}}::PORT_VERSION;\n",
            ),
            (
                "copy_old.rs",
                "src/old.rs",
                "pub fn old_v2() -> u32 { 2 }\n",
            ),
        ],
        None,
    );
    let before_4c = snapshot_tree_digests(&repo_4c);
    let (ok_slot, out_slot, _) = run_hachi(
        &repo_4c,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--extra-catalog",
            cat_v2_slot.to_str().unwrap(),
            "--cache-dir",
            dist_v2_slot.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_slot,
        "slot rename clock -> time MUST fail preview:\n{out_slot}"
    );
    let vslot: Value = serde_json::from_str(&out_slot).unwrap();
    assert!(
        vslot["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "orphaned_managed_artifacts"),
        "expected orphaned_managed_artifacts conflict: {vslot}"
    );
    assert_eq!(snapshot_tree_digests(&repo_4c), before_4c);

    // Attempt 2: v0.2.0 keeps slot `clock` but drops ONE file mapping (`src/old.rs`) -> MUST fail!
    let cat_v2_drop = tmp.path().join("cat-4c-v2-drop");
    let dist_v2_drop = tmp.path().join("dist-4c-v2-drop");
    build_test_clock_catalog(
        &cat_v2_drop,
        &dist_v2_drop,
        "0.2.0",
        "clock",
        false,
        &[],
        &[],
        true,
        &[(
            "copy_lib.rs",
            "src/lib.rs",
            "pub use {{domain_crate}}::PORT_VERSION;\n",
        )],
        None,
    );
    let (ok_drop, out_drop, _) = run_hachi(
        &repo_4c,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--extra-catalog",
            cat_v2_drop.to_str().unwrap(),
            "--cache-dir",
            dist_v2_drop.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_drop,
        "dropping a single mapped file (src/old.rs) MUST fail preview:\n{out_drop}"
    );
    let vdrop: Value = serde_json::from_str(&out_drop).unwrap();
    assert!(
        vdrop["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "orphaned_managed_artifacts"),
        "expected orphaned_managed_artifacts conflict: {vdrop}"
    );
    assert_eq!(snapshot_tree_digests(&repo_4c), before_4c);

    // Positive control: unchanged-slot v0.2.0 bump with identical path/member/owner coverage passes!
    let cat_v2_ok = tmp.path().join("cat-4c-v2-ok");
    let dist_v2_ok = tmp.path().join("dist-4c-v2-ok");
    build_test_clock_catalog(
        &cat_v2_ok,
        &dist_v2_ok,
        "0.2.0",
        "clock",
        false,
        &[],
        &[],
        true,
        &[
            (
                "copy_lib.rs",
                "src/lib.rs",
                "pub mod old;\npub use {{domain_crate}}::PORT_VERSION;\n",
            ),
            (
                "copy_old.rs",
                "src/old.rs",
                "pub fn old_v2() -> u32 { 2 }\n",
            ),
        ],
        None,
    );
    let (ok_bump, out_bump, err_bump) = run_hachi(
        &repo_4c,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            cat_v2_ok.to_str().unwrap(),
            "--cache-dir",
            dist_v2_ok.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        ok_bump,
        "unchanged-slot v0.1.0 -> v0.2.0 bump with full path coverage MUST pass:\n{out_bump}\n{err_bump}"
    );
    assert!(
        run_hachi(
            &repo_4c,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                cat_v2_ok.to_str().unwrap(),
                "--cache-dir",
                dist_v2_ok.to_str().unwrap(),
                "--format",
                "json",
            ],
        )
        .0
    );
}

#[test]
fn verify_bounds_diagnostics_for_8192_malformed_members_across_32_lock_rows() {
    let tmp = TempDir::new("bounded-verify-malformed-32-rows");
    let dist_repo = tmp.path().join("hachi-observability-dist");
    let ext_cat = tmp.path().join("ext-catalog");
    let _rev = build_observability_dist_and_catalog(&dist_repo, &ext_cat);
    let ext_cat_str = ext_cat.to_string_lossy().into_owned();
    let dist_str = dist_repo.to_string_lossy().into_owned();

    let repo = tmp.path().join("repo");
    init_consumer_repo(&repo, &["rust-sdk"]);
    write_file(
        &repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo.join("sdk/app/src/lib.rs"), "");

    assert!(
        run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &ext_cat_str,
                "--cache-dir",
                &dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // Expand `.hachi/blocks.lock.toml` to 32 distinct lock rows all sharing `workspace_root = "sdk"`,
    // and replace `sdk/Cargo.toml` with 8,192 non-string `[workspace].members` entries.
    let orig_lock = fs::read_to_string(repo.join(".hachi/blocks.lock.toml")).unwrap();
    let row_start = orig_lock
        .find("[blocks.\"rust-sdk::rust-observability\"]")
        .expect("lock row header");
    let row_template = &orig_lock[row_start..];
    let mut expanded_lock = String::from(&orig_lock[..row_start]);
    for i in 0..32usize {
        let target_name = format!("target-{i:02}");
        let cloned = row_template
            .replace(
                "[blocks.\"rust-sdk::rust-observability\"]",
                &format!("[blocks.\"{target_name}::rust-observability\"]"),
            )
            .replace(
                "[[blocks.\"rust-sdk::rust-observability\".files]]",
                &format!("[[blocks.\"{target_name}::rust-observability\".files]]"),
            )
            .replace(
                "[blocks.\"rust-sdk::rust-observability\".target_gated_features]",
                &format!("[blocks.\"{target_name}::rust-observability\".target_gated_features]"),
            )
            .replace(
                "target = \"rust-sdk\"",
                &format!("target = \"{target_name}\""),
            );
        expanded_lock.push_str(&cloned);
        expanded_lock.push('\n');
    }
    write_file(&repo.join(".hachi/blocks.lock.toml"), &expanded_lock);

    let mut huge_cargo = String::from("[workspace]\nresolver = \"3\"\nmembers = [\n");
    for i in 0..8_192 {
        huge_cargo.push_str(&format!("  {i},\n"));
    }
    huge_cargo.push_str("]\n");
    write_file(&repo.join("sdk/Cargo.toml"), &huge_cargo);

    let (ok_v, out_v, err_v) = run_hachi(
        &repo,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &ext_cat_str,
            "--cache-dir",
            &dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_v,
        "verify MUST fail closed on 8,192 malformed members:\n{err_v}"
    );
    assert!(
        out_v.len() < 256 * 1024,
        "verify JSON output for 8,192 malformed members x 32 lock rows MUST stay bounded (got {} bytes)",
        out_v.len()
    );
    let report: Value = serde_json::from_str(&out_v).unwrap();
    assert_eq!(report["ok"], false);
    let rows = report["blocks"].as_array().unwrap();
    assert_eq!(rows.len(), 32, "all 32 lock rows must be reported");
    let mut total_malformed_bytes = 0usize;
    let mut total_wiring_issue_bytes = 0usize;
    for (idx, row) in rows.iter().enumerate() {
        assert_eq!(row["wiring_ok"], false, "every row must be marked failed");
        let issues: Vec<&str> = row["wiring_issues"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        total_wiring_issue_bytes += issues.iter().map(|s| s.len()).sum::<usize>();
        let malformed_only: Vec<&str> = issues
            .iter()
            .copied()
            .filter(|s| s.contains("malformed"))
            .collect();
        total_malformed_bytes += malformed_only.iter().map(|s| s.len()).sum::<usize>();
        if idx == 0 {
            assert_eq!(
                malformed_only.len(),
                2,
                "first row must emit 1 deduplicated malformed diagnostic + 1 omitted summary: {malformed_only:?}"
            );
            assert!(
                malformed_only
                    .iter()
                    .any(|m| m.contains("additional malformed workspace diagnostics omitted: 8191")),
                "first row must report exact omitted malformed count: {malformed_only:?}"
            );
        } else {
            assert_eq!(
                malformed_only.len(),
                1,
                "row {idx} sharing the same workspace root must emit exactly 1 concise summary: {malformed_only:?}"
            );
            assert!(
                malformed_only[0].contains("malformed Cargo manifest in shared workspace 'sdk'"),
                "row {idx} must reference shared workspace summary: {malformed_only:?}"
            );
        }
    }
    assert!(
        total_malformed_bytes < 8 * 1024,
        "aggregate malformed workspace diagnostics across 8,192 members x 32 lock rows MUST stay within a few KB (got {total_malformed_bytes} bytes)"
    );
    assert!(
        total_wiring_issue_bytes < 96 * 1024,
        "aggregate wiring issues across all 32 lock rows MUST stay bounded (got {total_wiring_issue_bytes} bytes)"
    );
}

#[test]
fn cargo_descendant_exclude_unexcluded_duplicates_and_workspace_inheritance_parity() {
    let tmp = TempDir::new("descendant-exclude-dup-inherit");
    let obs_dist = tmp.path().join("hachi-observability-dist");
    let obs_cat = tmp.path().join("obs-catalog");
    let _obs_rev = build_observability_dist_and_catalog(&obs_dist, &obs_cat);
    let obs_cat_str = obs_cat.to_string_lossy().into_owned();
    let obs_dist_str = obs_dist.to_string_lossy().into_owned();

    let run_cargo_metadata = |ws_dir: &Path| -> (bool, String, String) {
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .output()
            .expect("cargo metadata");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // 1a. Descendant exclude (`crates/shared/observability/infrastructure/examples`) intersects
    //     planned literal member (`crates/shared/observability/infrastructure`): BOTH non-crate
    //     `README.md` AND a `tracing`-depending crate under `examples/sample` MUST be refused
    //     before ANY disk writes!
    for (label, with_tracing_crate) in [
        ("descendant-exclude-readme-only", false),
        ("descendant-exclude-tracing-crate", true),
    ] {
        let repo = tmp.path().join(label);
        init_consumer_repo(&repo, &["rust-sdk"]);
        write_file(
            &repo.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"crates/shared/**/examples/*\"]\nexclude = [\"crates/shared/observability/infrastructure/examples\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &repo.join("sdk/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&repo.join("sdk/app/src/lib.rs"), "");
        let sample_dir =
            repo.join("sdk/crates/shared/observability/infrastructure/examples/sample");
        if with_tracing_crate {
            write_file(
                &sample_dir.join("Cargo.toml"),
                "[package]\nname = \"sample-example\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ntracing = \"0.1\"\n",
            );
            write_file(&sample_dir.join("src/lib.rs"), "");
        } else {
            write_file(&sample_dir.join("README.md"), "example docs only\n");
        }

        assert!(
            run_cargo_metadata(&repo.join("sdk")).0,
            "{label}: pre-install cargo metadata must succeed while examples is excluded"
        );

        let before = snapshot_tree_digests(&repo);
        for approve in [false, true] {
            let mut args = vec![
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ];
            if approve {
                args.push("--approve");
            }
            let (ok, out, err) = run_hachi(&repo, &args);
            assert!(
                !ok,
                "{label} (approve={approve}): descendant exclude un-excluded by planned literal member MUST fail preflight:\n{out}\n{err}"
            );
            assert_eq!(
                snapshot_tree_digests(&repo),
                before,
                "{label} (approve={approve}): rejected install must perform zero writes"
            );
        }
    }

    // 1b. Newly visible unmanaged package duplicating `app`'s package name (exact & normalized)
    //     OR inheriting missing `license.workspace = true`, `authors.workspace = true`, or
    //     `[lints] workspace = true` MUST fail preview & apply BEFORE writes!
    let bad_sample_cases = [
        (
            "unexcluded-dup-exact-app",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        (
            "unexcluded-dup-normalized-app",
            "[package]\nname = \"my_app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        (
            "unexcluded-missing-license-inherit",
            "[package]\nname = \"sample-helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\nlicense.workspace = true\n",
        ),
        (
            "unexcluded-missing-authors-inherit",
            "[package]\nname = \"sample-helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\nauthors.workspace = true\n",
        ),
        (
            "unexcluded-missing-lints-inherit",
            "[package]\nname = \"sample-helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lints]\nworkspace = true\n",
        ),
    ];

    for (label, sample_cargo) in bad_sample_cases {
        let repo = tmp.path().join(label);
        init_consumer_repo(&repo, &["rust-sdk"]);
        let app_pkg = if label.contains("normalized") {
            "my-app"
        } else {
            "app"
        };
        write_file(
            &repo.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"crates/shared/**/examples/*\"]\nexclude = [\"crates/shared\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &repo.join("sdk/app/Cargo.toml"),
            &format!(
                "[package]\nname = \"{app_pkg}\"\nversion.workspace = true\nedition.workspace = true\n"
            ),
        );
        write_file(&repo.join("sdk/app/src/lib.rs"), "");
        let sample_dir =
            repo.join("sdk/crates/shared/observability/infrastructure/examples/sample");
        write_file(&sample_dir.join("Cargo.toml"), sample_cargo);
        write_file(&sample_dir.join("src/lib.rs"), "");

        assert!(
            run_cargo_metadata(&repo.join("sdk")).0,
            "{label}: pre-install cargo metadata must pass while crates/shared is excluded"
        );
        let before = snapshot_tree_digests(&repo);
        let (ok, out, err) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok,
            "{label}: newly visible broken/duplicate package MUST fail before writes:\n{out}\n{err}"
        );
        assert_eq!(
            snapshot_tree_digests(&repo),
            before,
            "{label}: rejected install must perform zero writes"
        );
    }

    // Positive controls for 1b:
    // (a) Normal helper with declared values passes install, real `cargo metadata`, and `verify`;
    //     post-install injection of missing `authors.workspace = true` or `[lints] workspace = true`
    //     or duplicate `app` fails BOTH `cargo metadata` AND `verify`!
    // (b) Workspace declaring `[workspace.package]` `license` + `authors` and `[workspace.lints]`
    //     with `sample` inheriting them passes install, real `cargo metadata`, and `verify`!
    for (label, ws_extra, sample_cargo) in [
        (
            "positive-declared-helper",
            "",
            "[package]\nname = \"sample-helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\nlicense = \"Apache-2.0\"\nauthors = [\"Test\"]\n\n[lints.rust]\nunused = \"warn\"\n",
        ),
        (
            "positive-declared-workspace-inheritance",
            "license = \"Apache-2.0\"\nauthors = [\"Test\"]\n\n[workspace.lints.rust]\nunused = \"warn\"\n",
            "[package]\nname = \"sample-helper\"\nversion.workspace = true\nedition.workspace = true\nlicense.workspace = true\nauthors.workspace = true\n\n[lints]\nworkspace = true\n",
        ),
    ] {
        let repo = tmp.path().join(label);
        init_consumer_repo(&repo, &["rust-sdk"]);
        write_file(
            &repo.join("sdk/Cargo.toml"),
            &format!(
                "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"crates/shared/**/examples/*\"]\nexclude = [\"crates/shared\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n{ws_extra}"
            ),
        );
        write_file(
            &repo.join("sdk/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&repo.join("sdk/app/src/lib.rs"), "");
        let sample_dir =
            repo.join("sdk/crates/shared/observability/infrastructure/examples/sample");
        write_file(&sample_dir.join("Cargo.toml"), sample_cargo);
        write_file(&sample_dir.join("src/lib.rs"), "");

        let (ok, out, err) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        );
        assert!(ok, "{label}: positive control must install:\n{out}\n{err}");
        assert!(
            run_cargo_metadata(&repo.join("sdk")).0,
            "{label}: cargo metadata must succeed"
        );
        assert!(
            run_hachi(
                &repo,
                &[
                    "blocks",
                    "verify",
                    "--extra-catalog",
                    &obs_cat_str,
                    "--cache-dir",
                    &obs_dist_str,
                    "--format",
                    "json",
                ],
            )
            .0,
            "{label}: verify must succeed"
        );

        if label == "positive-declared-helper" {
            // Post-install drift: make `sample` inherit missing `[lints] workspace = true` ->
            // breaks real `cargo metadata` AND fails `verify`!
            write_file(
                &sample_dir.join("Cargo.toml"),
                "[package]\nname = \"sample-helper\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[lints]\nworkspace = true\n",
            );
            assert!(
                !run_cargo_metadata(&repo.join("sdk")).0,
                "post-install missing [workspace.lints] must break cargo metadata"
            );
            assert!(
                !run_hachi(
                    &repo,
                    &[
                        "blocks",
                        "verify",
                        "--extra-catalog",
                        &obs_cat_str,
                        "--cache-dir",
                        &obs_dist_str,
                        "--format",
                        "json",
                    ],
                )
                .0,
                "verify MUST catch post-install missing [workspace.lints]"
            );

            // Post-install drift: duplicate `app` package name on `sample` -> breaks real
            // `cargo metadata` AND fails `verify`!
            write_file(
                &sample_dir.join("Cargo.toml"),
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            );
            assert!(
                !run_cargo_metadata(&repo.join("sdk")).0,
                "post-install duplicate package name must break cargo metadata"
            );
            assert!(
                !run_hachi(
                    &repo,
                    &[
                        "blocks",
                        "verify",
                        "--extra-catalog",
                        &obs_cat_str,
                        "--cache-dir",
                        &obs_dist_str,
                        "--format",
                        "json",
                    ],
                )
                .0,
                "verify MUST catch post-install duplicate package name"
            );
        }
    }
}

#[test]
fn ancestor_symlink_aliases_unparsed_patterns_verify_src_capture_and_default_members_parity() {
    let tmp = TempDir::new("ancestor-symlink-dotdot-src-defmem");
    let obs_dist = tmp.path().join("hachi-observability-dist");
    let obs_cat = tmp.path().join("obs-catalog");
    let _obs_rev = build_observability_dist_and_catalog(&obs_dist, &obs_cat);
    let obs_cat_str = obs_cat.to_string_lossy().into_owned();
    let obs_dist_str = obs_dist.to_string_lossy().into_owned();

    let run_cargo_metadata = |ws_dir: &Path| -> (bool, String, String) {
        let out = Command::new("cargo")
            .current_dir(ws_dir)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .output()
            .expect("cargo metadata");
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // 2a-1. Parent `members = ["packages/*/crates/*"]` with `packages/server/crates/api` and
    //       local symlink `packages/sdk -> ../sdk` plus independent child `sdk` with `app`.
    #[cfg(unix)]
    {
        let repo_sym = tmp.path().join("ancestor-symlink-alias");
        init_consumer_repo(&repo_sym, &["rust-sdk"]);
        write_file(
            &repo_sym.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"packages/*/crates/*\"]\n",
        );
        write_file(
            &repo_sym.join("packages/server/crates/api/Cargo.toml"),
            "[package]\nname = \"api\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        );
        write_file(&repo_sym.join("packages/server/crates/api/src/lib.rs"), "");
        write_file(
            &repo_sym.join("sdk/Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
        );
        write_file(
            &repo_sym.join("sdk/app/Cargo.toml"),
            "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
        );
        write_file(&repo_sym.join("sdk/app/src/lib.rs"), "");
        std::os::unix::fs::symlink("../sdk", repo_sym.join("packages/sdk")).unwrap();

        assert!(run_cargo_metadata(&repo_sym).0);
        assert!(run_cargo_metadata(&repo_sym.join("sdk")).0);

        let before = snapshot_tree_digests(&repo_sym);
        let (ok, out, err) = run_hachi(
            &repo_sym,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok,
            "ancestor symlink alias packages/sdk -> ../sdk MUST fail preflight before writes:\n{out}\n{err}"
        );
        assert_eq!(snapshot_tree_digests(&repo_sym), before);

        // Positive control: excluding the symlink path (`exclude = ["packages/sdk"]`) passes
        // install, real parent+child `cargo metadata`, and `verify`; removing that exclude
        // post-install breaks parent `cargo metadata` AND fails `verify`!
        write_file(
            &repo_sym.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"packages/*/crates/*\"]\nexclude = [\"packages/sdk\"]\n",
        );
        let (ok_excl, out_excl, err_excl) = run_hachi(
            &repo_sym,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            ok_excl,
            "excluding ancestor symlink packages/sdk MUST pass:\n{out_excl}\n{err_excl}"
        );
        assert!(run_cargo_metadata(&repo_sym).0);
        assert!(run_cargo_metadata(&repo_sym.join("sdk")).0);
        assert!(
            run_hachi(
                &repo_sym,
                &[
                    "blocks",
                    "verify",
                    "--extra-catalog",
                    &obs_cat_str,
                    "--cache-dir",
                    &obs_dist_str,
                    "--format",
                    "json",
                ],
            )
            .0
        );

        write_file(
            &repo_sym.join("Cargo.toml"),
            "[workspace]\nresolver = \"3\"\nmembers = [\"packages/*/crates/*\"]\n",
        );
        assert!(
            !run_cargo_metadata(&repo_sym).0,
            "removing exclude=['packages/sdk'] must break parent cargo metadata"
        );
        assert!(
            !run_hachi(
                &repo_sym,
                &[
                    "blocks",
                    "verify",
                    "--extra-catalog",
                    &obs_cat_str,
                    "--cache-dir",
                    &obs_dist_str,
                    "--format",
                    "json",
                ],
            )
            .0,
            "verify MUST catch post-install unexcluded ancestor symlink alias"
        );
    }

    // 2a-2. Parent `members = ["packages/../*/crates/*"]` with real `packages/` and
    //       `server/crates/api`: unparsed `..` pattern MUST NOT be silently discarded!
    let repo_dd = tmp.path().join("ancestor-dotdot-pattern");
    init_consumer_repo(&repo_dd, &["rust-sdk"]);
    fs::create_dir_all(repo_dd.join("packages")).unwrap();
    write_file(
        &repo_dd.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"packages/../*/crates/*\"]\n",
    );
    write_file(
        &repo_dd.join("server/crates/api/Cargo.toml"),
        "[package]\nname = \"api\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(&repo_dd.join("server/crates/api/src/lib.rs"), "");
    write_file(
        &repo_dd.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_dd.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_dd.join("sdk/app/src/lib.rs"), "");

    assert!(run_cargo_metadata(&repo_dd).0);
    assert!(run_cargo_metadata(&repo_dd.join("sdk")).0);

    let before_dd = snapshot_tree_digests(&repo_dd);
    let (ok_dd, out_dd, err_dd) = run_hachi(
        &repo_dd,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &obs_cat_str,
            "--cache-dir",
            &obs_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_dd,
        "unexcluded ancestor pattern with '..' MUST fail closed before writes:\n{out_dd}\n{err_dd}"
    );
    assert_eq!(snapshot_tree_digests(&repo_dd), before_dd);

    // Positive control: parent `exclude = ["sdk"]` passes install, Cargo, and verify; removing
    // `exclude = ["sdk"]` breaks parent Cargo AND fails `verify`!
    write_file(
        &repo_dd.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"packages/../*/crates/*\"]\nexclude = [\"sdk\"]\n",
    );
    assert!(
        run_hachi(
            &repo_dd,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    assert!(run_cargo_metadata(&repo_dd).0);
    assert!(
        run_hachi(
            &repo_dd,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    write_file(
        &repo_dd.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"packages/../*/crates/*\"]\n",
    );
    assert!(!run_cargo_metadata(&repo_dd).0);
    assert!(
        !run_hachi(
            &repo_dd,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0,
        "verify MUST fail when unexcluded ancestor contains unsupported '..' pattern"
    );

    // 2b. Post-install added ancestor glob `*/crates/shared/*/*/src` in parent `members` AND
    //     `default-members` MUST fail BOTH parent `cargo metadata` AND `verify`!
    let repo_src = tmp.path().join("ancestor-src-capture-verify");
    init_consumer_repo(&repo_src, &["rust-sdk"]);
    write_file(
        &repo_src.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"server/app\"]\n",
    );
    write_file(
        &repo_src.join("server/app/Cargo.toml"),
        "[package]\nname = \"server-app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(&repo_src.join("server/app/src/lib.rs"), "");
    write_file(
        &repo_src.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_src.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_src.join("sdk/app/src/lib.rs"), "");
    assert!(
        run_hachi(
            &repo_src,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    for (label, parent_toml) in [
        (
            "members-src-glob",
            "[workspace]\nresolver = \"3\"\nmembers = [\"server/app\", \"*/crates/shared/*/*/src\"]\n",
        ),
        (
            "default-members-src-glob",
            "[workspace]\nresolver = \"3\"\nmembers = [\"server/app\"]\ndefault-members = [\"server/app\", \"*/crates/shared/*/*/src\"]\n",
        ),
    ] {
        write_file(&repo_src.join("Cargo.toml"), parent_toml);
        assert!(
            !run_cargo_metadata(&repo_src).0,
            "{label}: parent cargo metadata must fail on */crates/shared/*/*/src"
        );
        assert!(
            !run_hachi(
                &repo_src,
                &[
                    "blocks",
                    "verify",
                    "--extra-catalog",
                    &obs_cat_str,
                    "--cache-dir",
                    &obs_dist_str,
                    "--format",
                    "json",
                ],
            )
            .0,
            "{label}: verify MUST supply managed file paths and catch ancestor */crates/shared/*/*/src capture"
        );
    }

    // 2c. `default-members = ["plugins/foo"]` with `exclude = ["plugins/foo"]` after moving
    //     `foo` outside `plugins` MUST fail real `cargo metadata`, Hachi preview/apply, AND `verify`!
    let repo_dm = tmp.path().join("default-members-moved-foo");
    init_consumer_repo(&repo_dm, &["rust-sdk"]);
    write_file(
        &repo_dm.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"plugins/*\"]\nexclude = [\"plugins/foo\"]\ndefault-members = [\"plugins/foo\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_dm.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_dm.join("sdk/app/src/lib.rs"), "");
    write_file(
        &repo_dm.join("sdk/plugins/bar/Cargo.toml"),
        "[package]\nname = \"bar\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_dm.join("sdk/plugins/bar/src/lib.rs"), "");
    // `foo` moved outside `plugins/` so `plugins/foo` no longer exists!
    write_file(
        &repo_dm.join("sdk/moved_foo/Cargo.toml"),
        "[package]\nname = \"foo\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_dm.join("sdk/moved_foo/src/lib.rs"), "");

    assert!(
        !run_cargo_metadata(&repo_dm.join("sdk")).0,
        "Cargo must exit 101 when default-members=['plugins/foo'] no longer exists"
    );
    let before_dm = snapshot_tree_digests(&repo_dm);
    let (ok_dm, out_dm, err_dm) = run_hachi(
        &repo_dm,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &obs_cat_str,
            "--cache-dir",
            &obs_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_dm,
        "absent/excluded default-members=['plugins/foo'] MUST fail preflight:\n{out_dm}\n{err_dm}"
    );
    assert_eq!(snapshot_tree_digests(&repo_dm), before_dm);

    // Positive control: `default-members = ["app"]` installs & verifies cleanly, and mutating
    // back to `default-members = ["plugins/foo"]` post-install fails `verify`!
    write_file(
        &repo_dm.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\", \"plugins/*\"]\nexclude = [\"plugins/foo\"]\ndefault-members = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    assert!(run_cargo_metadata(&repo_dm.join("sdk")).0);
    assert!(
        run_hachi(
            &repo_dm,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    assert!(
        run_hachi(
            &repo_dm,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    let installed_dm = fs::read_to_string(repo_dm.join("sdk/Cargo.toml")).unwrap();
    write_file(
        &repo_dm.join("sdk/Cargo.toml"),
        &installed_dm.replace(
            "default-members = [\"app\"]",
            "default-members = [\"plugins/foo\"]",
        ),
    );
    assert!(!run_cargo_metadata(&repo_dm.join("sdk")).0);
    assert!(
        !run_hachi(
            &repo_dm,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0,
        "verify MUST reject absent/excluded default-members=['plugins/foo']"
    );
}

#[test]
fn git_url_whatwg_host_validation_matches_cargo_metadata_across_install_and_verify() {
    let tmp = TempDir::new("git-url-whatwg-hosts");
    let (clock_dist, clock_rev, clock_files, clock_tree) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let clock_cat = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist,
        &clock_rev,
        &clock_files,
        &clock_tree,
    );
    let clock_cat_str = clock_cat.display().to_string();
    let clock_dist_str = clock_dist.display().to_string();
    let clock_file_url = format!("file://{}", clock_dist.display());

    let check_cargo_accepts_git_url = |url: &str| -> bool {
        let probe = tmp.path().join(format!(
            "probe-{}",
            sha256_hex(url.as_bytes())
                .chars()
                .take(12)
                .collect::<String>()
        ));
        write_file(
            &probe.join("Cargo.toml"),
            &format!(
                "[workspace]\nresolver = \"3\"\nmembers = [\"a\"]\n\n[workspace.dependencies]\nhachi-clock = {{ git = \"{url}\", rev = \"{clock_rev}\", default-features = false }}\n"
            ),
        );
        write_file(
            &probe.join("a/Cargo.toml"),
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\nhachi-clock.workspace = true\n",
        );
        write_file(&probe.join("a/src/lib.rs"), "");
        Command::new("cargo")
            .current_dir(&probe)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .output()
            .expect("cargo metadata")
            .status
            .success()
    };

    let repo = tmp.path().join("consumer");
    init_consumer_repo(&repo, &["rust-sdk"]);
    write_file(
        &repo.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo.join("sdk/app/src/lib.rs"), "");

    let invalid_urls = [
        "https://192.0.2.999/org/repo.git",
        "https://[2001:db8]/org/repo.git",
        "https://git.123/org/repo.git",
    ];
    let before = snapshot_tree_digests(&repo);
    for bad_url in invalid_urls {
        assert!(
            !check_cargo_accepts_git_url(bad_url),
            "Cargo must reject invalid URL {bad_url}"
        );
        for approve in [false, true] {
            let mut args = vec![
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--reference-git-url",
                bad_url,
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ];
            if approve {
                args.push("--approve");
            }
            let (ok, out, err) = run_hachi(&repo, &args);
            assert!(
                !ok,
                "invalid host URL {bad_url} (approve={approve}) MUST fail before writes:\n{out}\n{err}"
            );
            assert_eq!(snapshot_tree_digests(&repo), before);
        }
    }

    let valid_urls = [
        "https://192.0.2.1/org/repo.git",
        "https://[2001:db8::1]/org/repo.git",
        "https://git.example/org/repo.git",
        clock_file_url.as_str(),
    ];
    for good_url in valid_urls {
        assert!(
            check_cargo_accepts_git_url(good_url),
            "Cargo must accept valid URL {good_url}"
        );
        let (ok_prev, out_prev, err_prev) = run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--reference-git-url",
                good_url,
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            ok_prev,
            "valid host URL {good_url} MUST pass preview:\n{out_prev}\n{err_prev}"
        );
    }

    // Install with valid `file:///...`, verify green, then tamper BOTH `Cargo.toml` and
    // `.hachi/blocks.lock.toml` to each invalid URL -> `verify` MUST reject every one!
    assert!(
        run_hachi(
            &repo,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--reference-git-url",
                &clock_file_url,
                "--approve",
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    assert!(
        run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    let orig_cargo = fs::read_to_string(repo.join("sdk/Cargo.toml")).unwrap();
    let orig_lock = fs::read_to_string(repo.join(".hachi/blocks.lock.toml")).unwrap();
    for bad_url in invalid_urls {
        write_file(
            &repo.join("sdk/Cargo.toml"),
            &orig_cargo.replace(&clock_file_url, bad_url),
        );
        write_file(
            &repo.join(".hachi/blocks.lock.toml"),
            &orig_lock.replace(&clock_file_url, bad_url),
        );
        let (ok_v, out_v, err_v) = run_hachi(
            &repo,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &clock_cat_str,
                "--cache-dir",
                &clock_dist_str,
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_v,
            "verify MUST reject invalid git URL host {bad_url}:\n{out_v}\n{err_v}"
        );
    }
}

#[test]
fn catalog_manifest_identity_binding_refuses_overlay_policy_mutation_and_version_fallback() {
    let tmp = TempDir::new("catalog-manifest-identity-binding");
    let (clock_dist_v1, clock_rev_v1, clock_files_v1, clock_tree_v1) =
        create_self_contained_clock_distribution(tmp.path(), "0.1.0");
    let (clock_dist_v2, clock_rev_v2, clock_files_v2, clock_tree_v2) =
        create_self_contained_clock_distribution(tmp.path(), "0.2.0");
    let obs_dist = tmp.path().join("hachi-observability-dist");
    let obs_cat = tmp.path().join("obs-catalog");
    let _obs_rev = build_observability_dist_and_catalog(&obs_dist, &obs_cat);

    let obs_cat_str = obs_cat.display().to_string();
    let obs_dist_str = obs_dist.display().to_string();

    // 4a. Two `--extra-catalog` overrides of `rust-clock v0.1.0` with identical repo/rev/paths/files
    //     differing ONLY in `incompatible_external_owners = ["tracing"]` vs `[]`!
    let strict_cat = tmp.path().join("cat-strict");
    let permissive_cat = tmp.path().join("cat-permissive");
    let base_cat_v1 = write_external_clock_catalog(
        tmp.path(),
        "0.1.0",
        &clock_dist_v1,
        &clock_rev_v1,
        &clock_files_v1,
        &clock_tree_v1,
    );
    copy_dir_recursive(&base_cat_v1, &strict_cat);
    copy_dir_recursive(&base_cat_v1, &permissive_cat);
    let orig_manifest_v1 = fs::read_to_string(base_cat_v1.join("blocks/rust-clock.toml")).unwrap();
    write_file(
        &strict_cat.join("blocks/rust-clock.toml"),
        &orig_manifest_v1.replace(
            "incompatible_external_owners = []",
            "incompatible_external_owners = [\"tracing\"]",
        ),
    );
    // Remove index.toml if present so `blocks/*.toml` hashes fresh bytes cleanly.
    let _ = fs::remove_file(strict_cat.join("index.toml"));
    let _ = fs::remove_file(permissive_cat.join("index.toml"));

    let strict_cat_str = strict_cat.display().to_string();
    let permissive_cat_str = permissive_cat.display().to_string();
    let clock_dist_v1_str = clock_dist_v1.display().to_string();

    let repo_policy = tmp.path().join("policy-overlay-switch");
    init_consumer_repo(&repo_policy, &["rust-sdk"]);
    write_file(
        &repo_policy.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_policy.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_policy.join("sdk/app/src/lib.rs"), "");

    assert!(
        run_hachi(
            &repo_policy,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "copy",
                "--approve",
                "--extra-catalog",
                &strict_cat_str,
                "--cache-dir",
                &clock_dist_v1_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    let lock_text = fs::read_to_string(repo_policy.join(".hachi/blocks.lock.toml")).unwrap();
    assert!(
        lock_text.contains("manifest_sha256 = \""),
        "install MUST persist manifest_sha256 in blocks.lock.toml:\n{lock_text}"
    );
    assert!(
        run_hachi(
            &repo_policy,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &strict_cat_str,
                "--cache-dir",
                &clock_dist_v1_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // Switching to permissive v0.1 overlay MUST fail `verify` AND fail installing Observability!
    assert!(
        !run_hachi(
            &repo_policy,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &permissive_cat_str,
                "--cache-dir",
                &clock_dist_v1_str,
                "--format",
                "json",
            ],
        )
        .0,
        "verify MUST reject policy-only overlay switch via manifest_sha256 mismatch"
    );

    let before_policy = snapshot_tree_digests(&repo_policy);
    let (ok_perm, out_perm, _) = run_hachi(
        &repo_policy,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &permissive_cat_str,
            "--extra-catalog",
            &obs_cat_str,
            "--cache-dir",
            &clock_dist_v1_str,
            "--cache-dir",
            &obs_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_perm,
        "installing Observability with permissive v0.1 overlay MUST fail preview:\n{out_perm}"
    );
    let vperm: Value = serde_json::from_str(&out_perm).unwrap();
    assert!(
        vperm["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "catalog_manifest_mismatch"),
        "expected catalog_manifest_mismatch conflict: {vperm}"
    );
    assert!(
        !run_hachi(
            &repo_policy,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &permissive_cat_str,
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &clock_dist_v1_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
    assert_eq!(snapshot_tree_digests(&repo_policy), before_policy);

    // 4b. Install `rust-clock v0.2.0` via `--extra-catalog`, then omit `--extra-catalog`:
    //     BOTH installing `rust-observability` AND re-running `install rust-clock` MUST fail
    //     closed (`catalog_manifest_mismatch`) instead of silently falling back to stock `v0.1.0`!
    let cat_v2 = write_external_clock_catalog(
        tmp.path(),
        "0.2.0",
        &clock_dist_v2,
        &clock_rev_v2,
        &clock_files_v2,
        &clock_tree_v2,
    );
    let cat_v2_str = cat_v2.display().to_string();
    let dist_v2_str = clock_dist_v2.display().to_string();

    let repo_v2 = tmp.path().join("v02-omit-extra-catalog");
    init_consumer_repo(&repo_v2, &["rust-sdk"]);
    write_file(
        &repo_v2.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_v2.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_v2.join("sdk/app/src/lib.rs"), "");

    assert!(
        run_hachi(
            &repo_v2,
            &[
                "blocks",
                "install",
                "rust-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "copy",
                "--approve",
                "--extra-catalog",
                &cat_v2_str,
                "--cache-dir",
                &dist_v2_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    let before_v2 = snapshot_tree_digests(&repo_v2);
    // (1) Installing Observability while omitting `cat_v2` -> retained `rust-clock` would fall
    //     back to stock v0.1.0 -> MUST fail closed with `catalog_manifest_mismatch`!
    let (ok_fb_obs, out_fb_obs, _) = run_hachi(
        &repo_v2,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--extra-catalog",
            &obs_cat_str,
            "--cache-dir",
            &obs_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_fb_obs,
        "omitting v0.2 --extra-catalog while installing Observability MUST fail:\n{out_fb_obs}"
    );
    let vfb_obs: Value = serde_json::from_str(&out_fb_obs).unwrap();
    assert!(
        vfb_obs["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "catalog_manifest_mismatch"),
        "expected catalog_manifest_mismatch: {vfb_obs}"
    );
    assert_eq!(snapshot_tree_digests(&repo_v2), before_v2);

    // (2) Re-running `install rust-clock` while omitting `cat_v2` -> silent stack fallback from
    //     External v0.2.0 to Stack v0.1.0 -> MUST fail closed before writes!
    let (ok_fb_self, out_fb_self, _) = run_hachi(
        &repo_v2,
        &[
            "blocks",
            "install",
            "rust-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--cache-dir",
            &clock_dist_v1_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_fb_self,
        "omitting v0.2 --extra-catalog on rust-clock MUST refuse silent fallback to stock v0.1:\n{out_fb_self}"
    );
    let vfb_self: Value = serde_json::from_str(&out_fb_self).unwrap();
    assert!(
        vfb_self["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "catalog_manifest_mismatch"),
        "expected catalog_manifest_mismatch: {vfb_self}"
    );
    assert_eq!(snapshot_tree_digests(&repo_v2), before_v2);

    // Positive control: supplying `cat_v2` alongside `obs_cat` installs cleanly and verifies green!
    let (ok_v2_ctrl, out_v2_ctrl, err_v2_ctrl) = run_hachi(
        &repo_v2,
        &[
            "blocks",
            "install",
            "rust-observability",
            "--target",
            "rust-sdk",
            "--mode",
            "reference",
            "--approve",
            "--extra-catalog",
            &cat_v2_str,
            "--extra-catalog",
            &obs_cat_str,
            "--cache-dir",
            &dist_v2_str,
            "--cache-dir",
            &obs_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        ok_v2_ctrl,
        "supplying matching v0.2 catalog MUST pass:\n{out_v2_ctrl}\n{err_v2_ctrl}"
    );
    assert!(
        run_hachi(
            &repo_v2,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &cat_v2_str,
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &dist_v2_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );
}

#[test]
fn final_generated_state_entrypoints_reserved_dests_msrv_normalized_names_and_notice_upgrades() {
    let tmp = TempDir::new("final-generated-state");
    let obs_dist = tmp.path().join("hachi-observability-dist");
    let obs_cat = tmp.path().join("obs-catalog");
    let _obs_rev = build_observability_dist_and_catalog(&obs_dist, &obs_cat);
    let obs_cat_str = obs_cat.display().to_string();
    let obs_dist_str = obs_dist.display().to_string();

    let run_cargo_metadata = |ws_dir: &Path| -> bool {
        Command::new("cargo")
            .current_dir(ws_dir)
            .args([
                "metadata",
                "--format-version",
                "1",
                "--no-deps",
                "--offline",
            ])
            .output()
            .expect("cargo metadata")
            .status
            .success()
    };

    #[allow(clippy::too_many_arguments)]
    let write_custom_block =
        |cat_dir: &Path,
         dist_dir: &Path,
         id: &str,
         version: &str,
         slot: &str,
         msrv: &str,
         requires: &[&str],
         notice_path: &str,
         port_files: &[(&str, &str, &str)],
         copy_files: &[(&str, &str, &str)],
         ref_facade_files: Option<&[(&str, &str, &str)]>| {
            let mut dist_entries = Vec::new();
            if !notice_path.is_empty() {
                let notice_body = format!("{id} {version}\nApache-2.0\n");
                let notice_rel = notice_path.trim_start_matches("./");
                write_file(&dist_dir.join(notice_rel), &notice_body);
                dist_entries.push((notice_rel.to_string(), sha256_hex(notice_body.as_bytes())));
            }
            for &(src, _dest, body) in port_files {
                write_file(&dist_dir.join(src), body);
                dist_entries.push((src.to_string(), sha256_hex(body.as_bytes())));
            }
            if dist_entries.is_empty() {
                let marker = format!("marker-{id}-{version}\n");
                write_file(&dist_dir.join("MARKER"), &marker);
                dist_entries.push(("MARKER".to_string(), sha256_hex(marker.as_bytes())));
            }
            let dist_tree_sha = canonical_manifest_sha(&dist_entries);

            let mut tpl_entries = Vec::new();
            for &(src, _dest, body) in copy_files {
                write_file(&cat_dir.join(format!("templates/{id}/{src}")), body);
                tpl_entries.push((src.to_string(), sha256_hex(body.as_bytes())));
            }
            if let Some(facades) = ref_facade_files {
                for &(src, _dest, body) in facades {
                    write_file(&cat_dir.join(format!("templates/{id}/{src}")), body);
                    if !tpl_entries.iter().any(|(p, _)| p == src) {
                        tpl_entries.push((src.to_string(), sha256_hex(body.as_bytes())));
                    }
                }
            }
            let tpl_tree_sha = canonical_manifest_sha(&tpl_entries);
            let req_toml = requires
                .iter()
                .map(|r| format!("\"{r}\""))
                .collect::<Vec<_>>()
                .join(", ");
            let modes_toml = if ref_facade_files.is_some() {
                "[\"copy\", \"reference\"]"
            } else {
                "[\"copy\"]"
            };

            let mut manifest = format!(
                r#"schema_version = 1
id = "{id}"
version = "{version}"
title = "Custom {id}"
summary = "Custom test block"
category = "time"
capability = "{slot}"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "std"
targets = ["rust-sdk"]
msrv = "{msrv}"
license = "Apache-2.0"
availability = "installable"
features = []
tags = ["test"]
requires_blocks = [{req_toml}]
wraps_external = []
incompatible_external_owners = []
supported_modes = {modes_toml}
default_mode = "copy"
reuse_kernel_port = false

[target_slots]
rust-sdk = "{slot}"

[provenance]
repo = "https://github.com/OpenGigantic/{id}.git"
subdir = "."
tag = "v{version}"
rev = "1111111111111111111111111111111111111111"
distribution_tree_sha256 = "{dist_tree_sha}"
templates_dir = "templates/{id}"
templates_tree_sha256 = "{tpl_tree_sha}"
notice_path = "{notice_path}"
update_policy = "pinned"
"#
            );
            if let Some(facades) = ref_facade_files {
                manifest.push_str(&format!(
                    r#"
[reference]
package_name = "hachi-{id}"
package_version = "{version}"
default_features = false
optional_features = []

[reference.target_gated_features]
"#
                ));
                for &(src, dest, _) in facades {
                    manifest.push_str(&format!(
                    "\n[[reference.facade_files]]\nfrom = \"template\"\nsource = \"{src}\"\ndest = \"{dest}\"\n"
                ));
                }
            }
            for &(src, dest, _) in port_files {
                manifest.push_str(&format!(
                    "\n[[port_copy_files]]\nsource = \"{src}\"\ndest = \"{dest}\"\n"
                ));
            }
            for &(src, dest, _) in copy_files {
                manifest.push_str(&format!(
                    "\n[[copy_files]]\nfrom = \"template\"\nsource = \"{src}\"\ndest = \"{dest}\"\n"
                ));
            }
            for (p, h) in &tpl_entries {
                manifest.push_str(&format!(
                    "\n[[template_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
                ));
            }
            for (p, h) in &dist_entries {
                manifest.push_str(&format!(
                    "\n[[distribution_files]]\npath = \"{p}\"\nsha256 = \"{h}\"\n"
                ));
            }
            write_file(&cat_dir.join(format!("blocks/{id}.toml")), &manifest);
        };

    // 5a. Missing `src/lib.rs` (only `src/clock.rs`) rejected across `port_copy_files`,
    //     `copy_files`, AND `reference.facade_files` before writes!
    let repo_5a = tmp.path().join("missing-entrypoint");
    init_consumer_repo(&repo_5a, &["rust-sdk"]);
    write_file(
        &repo_5a.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_5a.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_5a.join("sdk/app/src/lib.rs"), "");

    let before_5a = snapshot_tree_digests(&repo_5a);
    type FileMapping<'a> = (&'a str, &'a str, &'a str);
    type MissingEntrypointCase<'a> = (
        &'a str,
        &'a str,
        &'a [FileMapping<'a>],
        &'a [FileMapping<'a>],
        Option<&'a [FileMapping<'a>]>,
    );
    let cases_5a: [MissingEntrypointCase<'_>; 3] = [
        (
            "missing-port-lib",
            "copy",
            &[("port/clock.rs", "src/clock.rs", "pub struct C;\n")],
            &[("lib.rs", "src/lib.rs", "pub fn ok() {}\n")],
            None,
        ),
        (
            "missing-copy-lib",
            "copy",
            &[("port/lib.rs", "src/lib.rs", "pub struct C;\n")],
            &[("clock.rs", "src/clock.rs", "pub fn ok() {}\n")],
            None,
        ),
        (
            "missing-ref-lib",
            "reference",
            &[("port/lib.rs", "src/lib.rs", "pub struct C;\n")],
            &[("lib.rs", "src/lib.rs", "pub fn ok() {}\n")],
            Some(&[("facade.rs", "src/clock.rs", "pub fn ok() {}\n")]),
        ),
    ];
    for (label, mode, port_f, copy_f, ref_f) in cases_5a {
        let cat = tmp.path().join(format!("cat-{label}"));
        let dist = tmp.path().join(format!("dist-{label}"));
        write_custom_block(
            &cat,
            &dist,
            "test-clock",
            "0.1.0",
            "clock",
            "1.89",
            &[],
            "NOTICE",
            port_f,
            copy_f,
            ref_f,
        );
        let (ok, out, _) = run_hachi(
            &repo_5a,
            &[
                "blocks",
                "install",
                "test-clock",
                "--target",
                "rust-sdk",
                "--mode",
                mode,
                "--extra-catalog",
                cat.to_str().unwrap(),
                "--cache-dir",
                dist.to_str().unwrap(),
                "--format",
                "json",
            ],
        );
        assert!(!ok, "{label}: missing src/lib.rs MUST fail preview:\n{out}");
        let v: Value = serde_json::from_str(&out).unwrap();
        assert!(
            v["conflicts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["code"] == "missing_crate_entrypoint"),
            "{label}: expected missing_crate_entrypoint conflict: {v}"
        );
        assert_eq!(snapshot_tree_digests(&repo_5a), before_5a);
    }

    // 5b. Reserved `dest = "Cargo.toml"` rejected across all mapping types; `COPY-Cargo.toml` passes!
    let cat_res = tmp.path().join("cat-reserved-dest");
    let dist_res = tmp.path().join("dist-reserved-dest");
    write_custom_block(
        &cat_res,
        &dist_res,
        "test-clock",
        "0.1.0",
        "clock",
        "1.89",
        &[],
        "NOTICE",
        &[("port/lib.rs", "src/lib.rs", "pub struct C;\n")],
        &[
            ("lib.rs", "src/lib.rs", "pub fn ok() {}\n"),
            ("hijack.toml", "Cargo.toml", "[package]\nname = \"bad\"\n"),
        ],
        None,
    );
    let (ok_res, out_res, _) = run_hachi(
        &repo_5a,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--extra-catalog",
            cat_res.to_str().unwrap(),
            "--cache-dir",
            dist_res.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_res,
        "reserved dest='Cargo.toml' MUST fail preview:\n{out_res}"
    );
    let vres: Value = serde_json::from_str(&out_res).unwrap();
    assert!(
        vres["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "reserved_generated_dest"),
        "expected reserved_generated_dest conflict: {vres}"
    );
    assert_eq!(snapshot_tree_digests(&repo_5a), before_5a);

    // Positive control: `dest = "COPY-Cargo.toml"` alongside `src/lib.rs` installs & verifies!
    let cat_copy_toml = tmp.path().join("cat-copy-cargo-toml");
    let dist_copy_toml = tmp.path().join("dist-copy-cargo-toml");
    write_custom_block(
        &cat_copy_toml,
        &dist_copy_toml,
        "test-clock",
        "0.1.0",
        "clock",
        "1.89",
        &[],
        "NOTICE",
        &[("port/lib.rs", "src/lib.rs", "pub struct C;\n")],
        &[
            ("lib.rs", "src/lib.rs", "pub fn ok() {}\n"),
            ("notes.toml", "COPY-Cargo.toml", "# non-reserved note\n"),
        ],
        None,
    );
    let (ok_ct, out_ct, err_ct) = run_hachi(
        &repo_5a,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            cat_copy_toml.to_str().unwrap(),
            "--cache-dir",
            dist_copy_toml.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        ok_ct,
        "non-reserved COPY-Cargo.toml MUST pass:\n{out_ct}\n{err_ct}"
    );
    assert!(run_cargo_metadata(&repo_5a.join("sdk")));
    assert!(
        run_hachi(
            &repo_5a,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                cat_copy_toml.to_str().unwrap(),
                "--cache-dir",
                dist_copy_toml.to_str().unwrap(),
                "--format",
                "json",
            ],
        )
        .0
    );

    // 5c-1. Multi-block MSRV conflict (`test-clock` 1.90 + `rust-observability` 1.89) without
    //       `[workspace.package].rust-version` refused BEFORE writes; inherited `1.90` passes!
    let cat_msrv_closure = tmp.path().join("cat-msrv-closure");
    let dist_msrv_closure = tmp.path().join("dist-msrv-closure");
    write_custom_block(
        &cat_msrv_closure,
        &dist_msrv_closure,
        "test-clock",
        "0.1.0",
        "clock",
        "1.90",
        &["rust-observability"],
        "NOTICE",
        &[("port/lib.rs", "src/lib.rs", "pub struct C;\n")],
        &[("lib.rs", "src/lib.rs", "pub use {{domain_crate}}::C;\n")],
        None,
    );

    let repo_msrv_no_ws = tmp.path().join("msrv-closure-no-ws-rust-version");
    init_consumer_repo(&repo_msrv_no_ws, &["rust-sdk"]);
    write_file(
        &repo_msrv_no_ws.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &repo_msrv_no_ws.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_msrv_no_ws.join("sdk/app/src/lib.rs"), "");

    let before_msrv = snapshot_tree_digests(&repo_msrv_no_ws);
    let (ok_msrv_fail, out_msrv_fail, _) = run_hachi(
        &repo_msrv_no_ws,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--extra-catalog",
            &obs_cat_str,
            "--extra-catalog",
            cat_msrv_closure.to_str().unwrap(),
            "--cache-dir",
            &obs_dist_str,
            "--cache-dir",
            dist_msrv_closure.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_msrv_fail,
        "1.90 + 1.89 closure without [workspace.package].rust-version MUST fail preview:\n{out_msrv_fail}"
    );
    let vmsrv: Value = serde_json::from_str(&out_msrv_fail).unwrap();
    assert!(
        vmsrv["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "msrv_incompatible"),
        "expected msrv_incompatible conflict: {vmsrv}"
    );
    assert_eq!(snapshot_tree_digests(&repo_msrv_no_ws), before_msrv);

    // Positive control: adding `[workspace.package].rust-version = "1.90"` passes install + verify!
    write_file(
        &repo_msrv_no_ws.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.90\"\n",
    );
    let (ok_msrv_ok, out_msrv_ok, err_msrv_ok) = run_hachi(
        &repo_msrv_no_ws,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            &obs_cat_str,
            "--extra-catalog",
            cat_msrv_closure.to_str().unwrap(),
            "--cache-dir",
            &obs_dist_str,
            "--cache-dir",
            dist_msrv_closure.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        ok_msrv_ok,
        "inherited workspace rust-version 1.90 MUST pass:\n{out_msrv_ok}\n{err_msrv_ok}"
    );
    assert!(run_cargo_metadata(&repo_msrv_no_ws.join("sdk")));
    assert!(
        run_hachi(
            &repo_msrv_no_ws,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                &obs_cat_str,
                "--extra-catalog",
                cat_msrv_closure.to_str().unwrap(),
                "--cache-dir",
                &obs_dist_str,
                "--cache-dir",
                dist_msrv_closure.to_str().unwrap(),
                "--format",
                "json",
            ],
        )
        .0
    );

    // 5c-2. Pristine single-block `test-clock` `1.89 -> 1.90` upgrade (no workspace `rust-version`)
    //       MUST succeed rather than falsely rejecting its own replaceable `1.89` manifest!
    let cat_upg_v1 = tmp.path().join("cat-msrv-upg-v1");
    let dist_upg_v1 = tmp.path().join("dist-msrv-upg-v1");
    write_custom_block(
        &cat_upg_v1,
        &dist_upg_v1,
        "test-clock",
        "0.1.0",
        "clock",
        "1.89",
        &[],
        "NOTICE",
        &[("port/lib.rs", "src/lib.rs", "pub const V: u32 = 1;\n")],
        &[("lib.rs", "src/lib.rs", "pub use {{domain_crate}}::V;\n")],
        None,
    );
    let cat_upg_v2 = tmp.path().join("cat-msrv-upg-v2");
    let dist_upg_v2 = tmp.path().join("dist-msrv-upg-v2");
    write_custom_block(
        &cat_upg_v2,
        &dist_upg_v2,
        "test-clock",
        "0.2.0",
        "clock",
        "1.90",
        &[],
        "", // Also exercises 5d: upgrading `notice_path` from "NOTICE" -> "" clears stale notice_sha256!
        &[("port/lib.rs", "src/lib.rs", "pub const V: u32 = 2;\n")],
        &[("lib.rs", "src/lib.rs", "pub use {{domain_crate}}::V;\n")],
        None,
    );

    let repo_upg = tmp.path().join("msrv-pristine-upgrade-and-notice-removal");
    init_consumer_repo(&repo_upg, &["rust-sdk"]);
    write_file(
        &repo_upg.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    );
    write_file(
        &repo_upg.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_upg.join("sdk/app/src/lib.rs"), "");

    assert!(
        run_hachi(
            &repo_upg,
            &[
                "blocks",
                "install",
                "test-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "copy",
                "--approve",
                "--extra-catalog",
                cat_upg_v1.to_str().unwrap(),
                "--cache-dir",
                dist_upg_v1.to_str().unwrap(),
                "--format",
                "json",
            ],
        )
        .0
    );
    let owners_v1 = fs::read_to_string(repo_upg.join("sdk/dependency-owners.toml")).unwrap();
    assert!(
        owners_v1.contains("notice_sha256 = \""),
        "v1 must record notice_sha256:\n{owners_v1}"
    );

    let (ok_upg, out_upg, err_upg) = run_hachi(
        &repo_upg,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            cat_upg_v2.to_str().unwrap(),
            "--cache-dir",
            dist_upg_v2.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        ok_upg,
        "pristine 1.89 -> 1.90 upgrade (with NOTICE -> \"\") MUST succeed:\n{out_upg}\n{err_upg}"
    );
    let owners_v2 = fs::read_to_string(repo_upg.join("sdk/dependency-owners.toml")).unwrap();
    assert!(
        !owners_v2.contains("notice_sha256"),
        "upgrading NOTICE -> \"\" MUST remove stale notice_sha256 from dependency-owners.toml:\n{owners_v2}"
    );
    let lock_v2 = fs::read_to_string(repo_upg.join(".hachi/blocks.lock.toml")).unwrap();
    assert!(
        !lock_v2.contains("notice_sha256"),
        "upgrading NOTICE -> \"\" MUST clear notice_sha256 in blocks.lock.toml:\n{lock_v2}"
    );
    assert!(run_cargo_metadata(&repo_upg.join("sdk")));
    let (ok_upg_v, out_upg_v, err_upg_v) = run_hachi(
        &repo_upg,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            cat_upg_v2.to_str().unwrap(),
            "--cache-dir",
            dist_upg_v2.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        ok_upg_v,
        "verify after 1.89->1.90 + NOTICE->\"\" upgrade MUST pass:\n{out_upg_v}\n{err_upg_v}"
    );

    // 5c-3. Two-clock closure with slots `wall-clock` vs `wall_clock` normalized package name
    //       collision MUST be refused BEFORE writes!
    let cat_norm_coll = tmp.path().join("cat-norm-collision");
    let dist_norm_a = tmp.path().join("dist-norm-a");
    let dist_norm_b = tmp.path().join("dist-norm-b");
    write_custom_block(
        &cat_norm_coll,
        &dist_norm_a,
        "clock-a",
        "0.1.0",
        "wall-clock",
        "1.89",
        &[],
        "NOTICE",
        &[("port/a_lib.rs", "src/lib.rs", "pub struct A;\n")],
        &[("lib.rs", "src/lib.rs", "pub use {{domain_crate}}::A;\n")],
        None,
    );
    write_custom_block(
        &cat_norm_coll,
        &dist_norm_b,
        "clock-b",
        "0.1.0",
        "wall_clock",
        "1.89",
        &["clock-a"],
        "NOTICE",
        &[("port/b_lib.rs", "src/lib.rs", "pub struct B;\n")],
        &[("lib.rs", "src/lib.rs", "pub use {{domain_crate}}::B;\n")],
        None,
    );

    let repo_norm = tmp.path().join("wall-clock-normalized-collision");
    init_consumer_repo(&repo_norm, &["rust-sdk"]);
    write_file(
        &repo_norm.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_norm.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_norm.join("sdk/app/src/lib.rs"), "");

    let before_norm = snapshot_tree_digests(&repo_norm);
    let (ok_norm, out_norm, _) = run_hachi(
        &repo_norm,
        &[
            "blocks",
            "install",
            "clock-b",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--extra-catalog",
            cat_norm_coll.to_str().unwrap(),
            "--cache-dir",
            dist_norm_a.to_str().unwrap(),
            "--cache-dir",
            dist_norm_b.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_norm,
        "wall-clock vs wall_clock closure collision MUST fail preview:\n{out_norm}"
    );
    let vnorm: Value = serde_json::from_str(&out_norm).unwrap();
    assert!(
        vnorm["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["code"] == "duplicate_package_name"),
        "expected duplicate_package_name conflict: {vnorm}"
    );
    assert_eq!(snapshot_tree_digests(&repo_norm), before_norm);

    // 5d. `./NOTICE` normalizes to `NOTICE` across install & verify!
    let cat_dot_notice = tmp.path().join("cat-dot-notice");
    let dist_dot_notice = tmp.path().join("dist-dot-notice");
    write_custom_block(
        &cat_dot_notice,
        &dist_dot_notice,
        "test-clock",
        "0.1.0",
        "clock",
        "1.89",
        &[],
        "./NOTICE",
        &[("port/lib.rs", "src/lib.rs", "pub struct C;\n")],
        &[("lib.rs", "src/lib.rs", "pub use {{domain_crate}}::C;\n")],
        None,
    );
    let repo_dn = tmp.path().join("dot-slash-notice");
    init_consumer_repo(&repo_dn, &["rust-sdk"]);
    write_file(
        &repo_dn.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_dn.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_dn.join("sdk/app/src/lib.rs"), "");

    let (ok_dn, out_dn, err_dn) = run_hachi(
        &repo_dn,
        &[
            "blocks",
            "install",
            "test-clock",
            "--target",
            "rust-sdk",
            "--mode",
            "copy",
            "--approve",
            "--extra-catalog",
            cat_dot_notice.to_str().unwrap(),
            "--cache-dir",
            dist_dot_notice.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(ok_dn, "./NOTICE install MUST pass:\n{out_dn}\n{err_dn}");
    let (ok_dn_v, out_dn_v, err_dn_v) = run_hachi(
        &repo_dn,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            cat_dot_notice.to_str().unwrap(),
            "--cache-dir",
            dist_dot_notice.to_str().unwrap(),
            "--format",
            "json",
        ],
    );
    assert!(
        ok_dn_v,
        "./NOTICE verify MUST pass green:\n{out_dn_v}\n{err_dn_v}"
    );

    // Malformed `notice_path` (`../NOTICE` and ` NOTICE`) MUST fail closed!
    for (label, bad_notice) in [
        ("dotdot-notice", "../NOTICE"),
        ("whitespace-notice", " NOTICE"),
    ] {
        let cat_bad = tmp.path().join(format!("cat-{label}"));
        let dist_bad = tmp.path().join(format!("dist-{label}"));
        write_file(&dist_bad.join("port/lib.rs"), "pub struct C;\n");
        let dist_entries = vec![("port/lib.rs".to_string(), sha256_hex(b"pub struct C;\n"))];
        let dist_sha = canonical_manifest_sha(&dist_entries);
        write_file(
            &cat_bad.join("templates/test-clock/lib.rs"),
            "pub fn ok() {}\n",
        );
        let tpl_entries = vec![("lib.rs".to_string(), sha256_hex(b"pub fn ok() {}\n"))];
        let tpl_sha = canonical_manifest_sha(&tpl_entries);
        write_file(
            &cat_bad.join("blocks/test-clock.toml"),
            &format!(
                r#"schema_version = 1
id = "test-clock"
version = "0.1.0"
title = "Bad Notice"
summary = "Bad Notice"
category = "time"
capability = "clock"
language = "rust"
layer = "infrastructure"
role = "adapter"
provider = "std"
targets = ["rust-sdk"]
msrv = "1.89"
license = "Apache-2.0"
availability = "installable"
features = []
tags = []
requires_blocks = []
wraps_external = []
incompatible_external_owners = []
supported_modes = ["copy"]
default_mode = "copy"
reuse_kernel_port = false

[target_slots]
rust-sdk = "clock"

[provenance]
repo = "https://github.com/OpenGigantic/test-clock.git"
subdir = "."
tag = "v0.1.0"
rev = "1111111111111111111111111111111111111111"
distribution_tree_sha256 = "{dist_sha}"
templates_dir = "templates/test-clock"
templates_tree_sha256 = "{tpl_sha}"
notice_path = "{bad_notice}"
update_policy = "pinned"

[[port_copy_files]]
source = "port/lib.rs"
dest = "src/lib.rs"

[[copy_files]]
from = "template"
source = "lib.rs"
dest = "src/lib.rs"

[[template_files]]
path = "lib.rs"
sha256 = "{}"

[[distribution_files]]
path = "port/lib.rs"
sha256 = "{}"
"#,
                tpl_entries[0].1, dist_entries[0].1
            ),
        );
        let (ok_bad, out_bad, err_bad) = run_hachi(
            &repo_dn,
            &[
                "blocks",
                "install",
                "test-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "copy",
                "--extra-catalog",
                cat_bad.to_str().unwrap(),
                "--cache-dir",
                dist_bad.to_str().unwrap(),
                "--format",
                "json",
            ],
        );
        assert!(
            !ok_bad,
            "{label}: malformed notice_path '{bad_notice}' MUST fail closed:\n{out_bad}\n{err_bad}"
        );
    }

    // Verify also rejects a catalog manifest missing `src/lib.rs` or targeting reserved `Cargo.toml`!
    let repo_v5 = tmp.path().join("verify-bad-mappings");
    init_consumer_repo(&repo_v5, &["rust-sdk"]);
    write_file(
        &repo_v5.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_v5.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_v5.join("sdk/app/src/lib.rs"), "");
    assert!(
        run_hachi(
            &repo_v5,
            &[
                "blocks",
                "install",
                "test-clock",
                "--target",
                "rust-sdk",
                "--mode",
                "copy",
                "--approve",
                "--extra-catalog",
                cat_copy_toml.to_str().unwrap(),
                "--cache-dir",
                dist_copy_toml.to_str().unwrap(),
                "--format",
                "json",
            ],
        )
        .0
    );
    assert!(
        !run_hachi(
            &repo_v5,
            &[
                "blocks",
                "verify",
                "--extra-catalog",
                cat_res.to_str().unwrap(),
                "--cache-dir",
                dist_res.to_str().unwrap(),
                "--format",
                "json",
            ],
        )
        .0,
        "verify MUST fail when catalog manifest maps reserved Cargo.toml destination"
    );
}

#[test]
fn bounded_default_members_diagnostics_and_invalid_lock_root_cache_isolation() {
    let tmp = TempDir::new("bounded-defmem-and-cache-isolation");
    let obs_dist = tmp.path().join("hachi-observability-dist");
    let obs_cat = tmp.path().join("obs-catalog");
    let _obs_rev = build_observability_dist_and_catalog(&obs_dist, &obs_cat);
    let obs_cat_str = obs_cat.display().to_string();
    let obs_dist_str = obs_dist.display().to_string();

    // 6b. 32 non-member dirs x 32 `default-members` globs x 8 synthetic lock rows MUST stay
    //     strictly bounded to a few KiB while marking EVERY row failed!
    let repo_dm = tmp.path().join("bounded-default-members");
    init_consumer_repo(&repo_dm, &["rust-sdk"]);
    write_file(
        &repo_dm.join("sdk/Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_dm.join("sdk/app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_dm.join("sdk/app/src/lib.rs"), "");
    assert!(
        run_hachi(
            &repo_dm,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    // Create 32 non-member directories and 32 overlapping default-members globs.
    for d in 0..32 {
        fs::create_dir_all(repo_dm.join(format!("sdk/extra/dir_{d:02}"))).unwrap();
    }
    let mut def_globs = Vec::new();
    for g in 0..32 {
        // Every glob matches all 32 directories (`extra/dir_*` with varied character classes).
        def_globs.push(format!(
            "\"extra/d[a-z]r_*{}\"",
            if g % 2 == 0 { "" } else { "?" }
        ));
    }
    let installed_cargo = fs::read_to_string(repo_dm.join("sdk/Cargo.toml")).unwrap();
    write_file(
        &repo_dm.join("sdk/Cargo.toml"),
        &installed_cargo.replace(
            "resolver = \"3\"",
            &format!(
                "resolver = \"3\"\ndefault-members = [{}]",
                def_globs.join(", ")
            ),
        ),
    );

    // Replicate lock row to 8 rows pointing at the same workspace root `sdk`.
    let base_lock = fs::read_to_string(repo_dm.join(".hachi/blocks.lock.toml")).unwrap();
    let (_, block_section) = base_lock
        .split_once("[blocks.\"rust-sdk::rust-observability\"]")
        .unwrap();
    let mut expanded_lock = base_lock.clone();
    for i in 1..8 {
        let target_name = format!("rust-synthetic-{i:02}");
        let cloned = format!("\n[blocks.\"{target_name}::rust-observability\"]{block_section}")
            .replace(
                "[[blocks.\"rust-sdk::rust-observability\".files]]",
                &format!("[[blocks.\"{target_name}::rust-observability\".files]]"),
            )
            .replace(
                "[blocks.\"rust-sdk::rust-observability\".target_gated_features]",
                &format!("[blocks.\"{target_name}::rust-observability\".target_gated_features]"),
            )
            .replace(
                "target = \"rust-sdk\"",
                &format!("target = \"{target_name}\""),
            );
        expanded_lock.push_str(&cloned);
    }
    write_file(&repo_dm.join(".hachi/blocks.lock.toml"), &expanded_lock);

    let (ok_dm, out_dm, err_dm) = run_hachi(
        &repo_dm,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &obs_cat_str,
            "--cache-dir",
            &obs_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(
        !ok_dm,
        "verify MUST fail on 32x32 default-members:\n{err_dm}"
    );
    let report: Value = serde_json::from_str(&out_dm).unwrap();
    assert_eq!(report["ok"], false);
    let rows = report["blocks"].as_array().unwrap();
    assert_eq!(rows.len(), 8);
    let mut dm_issue_bytes = 0usize;
    for row in rows {
        assert_eq!(row["wiring_ok"], false);
        for msg in row["wiring_issues"].as_array().unwrap() {
            let s = msg.as_str().unwrap();
            if s.contains("default-members") {
                dm_issue_bytes += s.len();
            }
        }
    }
    assert!(
        dm_issue_bytes > 0 && dm_issue_bytes < 8 * 1024,
        "32 dirs x 32 default-members globs x 8 rows MUST stay within a few KiB (got {dm_issue_bytes} bytes)"
    );

    // 6c. Invalid empty lock root `""` MUST NOT poison `wiring_cache` under `"."`:
    //     Lock order `["", "."]` vs `[".", ""]` MUST produce identical diagnostics for the valid
    //     `"."` row!
    let repo_cache = tmp.path().join("invalid-root-cache-isolation");
    init_consumer_repo(&repo_cache, &["rust-sdk"]);
    write_file(
        &repo_cache.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"app\"]\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2024\"\nrust-version = \"1.89\"\n",
    );
    write_file(
        &repo_cache.join("app/Cargo.toml"),
        "[package]\nname = \"app\"\nversion.workspace = true\nedition.workspace = true\n",
    );
    write_file(&repo_cache.join("app/src/lib.rs"), "");
    assert!(
        run_hachi(
            &repo_cache,
            &[
                "blocks",
                "install",
                "rust-observability",
                "--target",
                "rust-sdk",
                "--workspace-root",
                ".",
                "--mode",
                "reference",
                "--approve",
                "--extra-catalog",
                &obs_cat_str,
                "--cache-dir",
                &obs_dist_str,
                "--format",
                "json",
            ],
        )
        .0
    );

    let root_lock = fs::read_to_string(repo_cache.join(".hachi/blocks.lock.toml")).unwrap();
    let (_, valid_section) = root_lock
        .split_once("[blocks.\"rust-sdk::rust-observability\"]")
        .unwrap();
    let make_row = |target: &str, ws_root: &str| -> String {
        format!("[blocks.\"{target}::rust-observability\"]{valid_section}")
            .replace(
                "[[blocks.\"rust-sdk::rust-observability\".files]]",
                &format!("[[blocks.\"{target}::rust-observability\".files]]"),
            )
            .replace(
                "[blocks.\"rust-sdk::rust-observability\".target_gated_features]",
                &format!("[blocks.\"{target}::rust-observability\".target_gated_features]"),
            )
            .replace("target = \"rust-sdk\"", &format!("target = \"{target}\""))
            .replace(
                "workspace_root = \".\"",
                &format!("workspace_root = \"{ws_root}\""),
            )
    };

    // Order A: invalid `""` sorts BEFORE valid `"."` (`a-invalid` < `z-valid` in BTreeMap!).
    let lock_empty_first = format!(
        "schema_version = 1\n\n{}\n{}\n",
        make_row("a-invalid", ""),
        make_row("z-valid", ".")
    );
    write_file(
        &repo_cache.join(".hachi/blocks.lock.toml"),
        &lock_empty_first,
    );
    let (ok_ef, out_ef, _) = run_hachi(
        &repo_cache,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &obs_cat_str,
            "--cache-dir",
            &obs_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(!ok_ef);
    let rep_ef: Value = serde_json::from_str(&out_ef).unwrap();
    let valid_row_ef = rep_ef["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["target"] == "z-valid")
        .unwrap()
        .clone();

    // Order B: valid `"."` sorts BEFORE invalid `""` (`a-valid` < `z-invalid` in BTreeMap!).
    let lock_valid_first = format!(
        "schema_version = 1\n\n{}\n{}\n",
        make_row("a-valid", "."),
        make_row("z-invalid", "")
    );
    write_file(
        &repo_cache.join(".hachi/blocks.lock.toml"),
        &lock_valid_first,
    );
    let (ok_vf, out_vf, _) = run_hachi(
        &repo_cache,
        &[
            "blocks",
            "verify",
            "--extra-catalog",
            &obs_cat_str,
            "--cache-dir",
            &obs_dist_str,
            "--format",
            "json",
        ],
    );
    assert!(!ok_vf);
    let rep_vf: Value = serde_json::from_str(&out_vf).unwrap();
    let valid_row_vf = rep_vf["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["target"] == "a-valid")
        .unwrap()
        .clone();

    assert_eq!(
        valid_row_ef["wiring_ok"], valid_row_vf["wiring_ok"],
        "valid '.' row wiring_ok MUST be identical regardless of whether empty '' row sorts before or after it:\nempty-first: {valid_row_ef}\nvalid-first: {valid_row_vf}"
    );
    assert_eq!(
        valid_row_ef["wiring_issues"], valid_row_vf["wiring_issues"],
        "valid '.' row wiring_issues MUST be identical regardless of lock order:\nempty-first: {valid_row_ef}\nvalid-first: {valid_row_vf}"
    );
    assert_eq!(
        valid_row_ef["wiring_ok"], true,
        "valid '.' row in clean workspace MUST stay wiring_ok=true when sibling row has invalid empty root: {valid_row_ef}"
    );
}
