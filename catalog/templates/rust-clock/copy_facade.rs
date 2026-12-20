//! Purpose: Implements copied infrastructure clock adapters on top of the locally copied
//! StdWallClock and FixedWallClock primitives, bridging host time into this workspace's
//! own domain ClockPort with zero external package dependencies.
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

use crate::adapters::provider::{FixedWallClock, StdClockError, StdWallClock};
use {{domain_crate}}::{ClockError, ClockPort, Timestamp};

/*
Purpose: Live system-clock adapter bridging locally copied StdWallClock into this
workspace's domain ClockPort interface while confining std::time::SystemTime access and
provider error translation strictly within the shared infrastructure crate boundary.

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
pub struct SystemClock {
    inner: StdWallClock,
}

impl SystemClock {
    /*
    Purpose: Constructs a zero-sized live SystemClock adapter delegating to the locally
    copied StdWallClock primitive so composition roots observe host UTC wall-clock time
    with zero external crate dependencies.

    Returns:
    Self representing the constructed live SystemClock adapter.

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
            inner: StdWallClock::new(),
        }
    }
}

impl ClockPort for SystemClock {
    /*
    Purpose: Observes current UTC system time through the locally copied StdWallClock
    primitive and maps provider failures into this workspace's domain ClockError variants
    at the infrastructure boundary.

    Returns:
    Result<Timestamp, ClockError> holding the current UTC wall-clock timestamp.

    Errors:
    Returns ClockError::BeforeUnixEpoch or ClockError::TimestampOverflow when host time is out of range.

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
    fn now(&self) -> Result<Timestamp, ClockError> {
        self.inner
            .now_unix_millis()
            .map(Timestamp::from_unix_millis)
            .map_err(|err| match err {
                StdClockError::BeforeUnixEpoch => ClockError::BeforeUnixEpoch,
                StdClockError::TimestampOverflow => ClockError::TimestampOverflow,
            })
    }
}

/*
Purpose: Deterministic atomic test-clock adapter wrapping locally copied FixedWallClock
and implementing this workspace's local ClockPort trait for repeatable unit and
integration tests without host clock coupling.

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
pub struct FixedClock {
    inner: FixedWallClock,
}

impl FixedClock {
    /*
    Purpose: Constructs a deterministic FixedClock adapter anchored at an explicit
    workspace domain Timestamp so test suites simulate monotonic UTC time deterministically
    without reading host operating-system clocks.

    Parameters:
    - initial: Starting workspace domain Timestamp for simulated clock reads.

    Returns:
    Self representing the initialized deterministic FixedClock adapter.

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
    pub const fn new(initial: Timestamp) -> Self {
        Self {
            inner: FixedWallClock::new(initial.as_unix_millis()),
        }
    }

    /*
    Purpose: Advances this deterministic clock adapter monotonically by a millisecond
    offset using saturating atomic arithmetic so concurrent test threads observe consistent
    simulated UTC timestamps without overflow or panics.

    Parameters:
    - delta_millis: Millisecond duration added monotonically to this clock.

    Returns:
    Timestamp holding the newly advanced simulated UTC timestamp.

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
    pub fn advance_millis(&self, delta_millis: u64) -> Timestamp {
        Timestamp::from_unix_millis(self.inner.advance_millis(delta_millis))
    }
}

impl ClockPort for FixedClock {
    /*
    Purpose: Reads the current simulated UTC millisecond timestamp from the locally copied
    FixedWallClock primitive and converts it into this workspace's local domain Timestamp
    value object cleanly without performing any operating-system clock calls.

    Returns:
    Result<Timestamp, ClockError> holding the current simulated UTC timestamp.

    Errors:
    Never returns an error in practice; conforms to the ClockPort error signature.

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
    fn now(&self) -> Result<Timestamp, ClockError> {
        Ok(Timestamp::from_unix_millis(self.inner.now_unix_millis()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_adapter_implements_workspace_domain_port() {
        let live: &dyn ClockPort = &SystemClock::new();
        assert!(live.now().unwrap().as_unix_millis() > 1_577_836_800_000);

        let fixed = FixedClock::new(Timestamp::from_unix_millis(42_000));
        assert_eq!(fixed.advance_millis(8_000).as_unix_millis(), 50_000);
        assert_eq!(fixed.now().unwrap().as_unix_millis(), 50_000);
    }
}
