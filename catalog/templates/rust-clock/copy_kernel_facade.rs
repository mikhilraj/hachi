//! Purpose: Implements copied infrastructure clock adapters on top of locally copied
//! StdWallClock and FixedWallClock primitives, reusing the workspace's existing
//! shared_kernel_domain Clock trait and Timestamp(i64) without duplicating kernel types.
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

use crate::adapters::provider::{FixedWallClock, StdWallClock};
use shared_kernel_domain::{Clock, Timestamp};

/*
Purpose: Live system-clock adapter bridging locally copied StdWallClock directly into the
workspace's existing shared_kernel_domain::Clock port and Timestamp(i64) value object
with zero external package dependencies and zero duplicate kernel types.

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
    Purpose: Constructs a zero-sized live SystemClock kernel adapter delegating host wall
    clock observation to the locally copied StdWallClock primitive cleanly at the
    infrastructure layer boundary.

    Returns:
    Self representing the constructed live SystemClock kernel adapter.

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

impl Clock for SystemClock {
    /*
    Purpose: Reads the current host UTC wall-clock time via StdWallClock and saturates it
    into the workspace's existing shared_kernel_domain::Timestamp(i64) without introducing
    foreign domain types or panicking on pre-epoch host clocks.

    Returns:
    Timestamp representing the current UTC Unix epoch milliseconds in kernel vocabulary.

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
    fn now(&self) -> Timestamp {
        let millis = self.inner.now_unix_millis().unwrap_or(0);
        Timestamp(i64::try_from(millis).unwrap_or(i64::MAX))
    }
}

/*
Purpose: Deterministic atomic test-clock adapter wrapping locally copied FixedWallClock
and implementing the workspace's existing shared_kernel_domain::Clock trait so tests
reuse the canonical kernel Timestamp(i64) across all crates.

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
    Purpose: Constructs a deterministic FixedClock kernel adapter anchored at the supplied
    shared_kernel_domain::Timestamp value so test harnesses drive reproducible UTC time
    without touching host operating-system clocks.

    Parameters:
    - initial: Starting shared_kernel_domain::Timestamp clamped to non-negative milliseconds.

    Returns:
    Self representing the initialized deterministic FixedClock kernel adapter.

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
        let millis = if initial.0 < 0 { 0 } else { initial.0 as u64 };
        Self {
            inner: FixedWallClock::new(millis),
        }
    }

    /*
    Purpose: Advances this deterministic kernel clock monotonically by a millisecond offset
    using saturating atomic arithmetic and returns the updated shared_kernel_domain::Timestamp
    clamped safely within i64::MAX bounds.

    Parameters:
    - delta_millis: Millisecond duration added monotonically to this clock.

    Returns:
    Timestamp representing the updated simulated UTC kernel timestamp.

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
        let next = self.inner.advance_millis(delta_millis);
        Timestamp(i64::try_from(next).unwrap_or(i64::MAX))
    }
}

impl Clock for FixedClock {
    /*
    Purpose: Reads the current simulated UTC millisecond timestamp from FixedWallClock and
    returns it as the workspace's existing shared_kernel_domain::Timestamp(i64) without
    invoking operating-system clock calls.

    Returns:
    Timestamp representing the current simulated UTC kernel timestamp.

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
    fn now(&self) -> Timestamp {
        let millis = self.inner.now_unix_millis();
        Timestamp(i64::try_from(millis).unwrap_or(i64::MAX))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_kernel_adapter_reuses_shared_kernel_timestamp() {
        let live: &dyn Clock = &SystemClock::new();
        assert!(live.now().0 > 1_577_836_800_000);

        let fixed = FixedClock::new(Timestamp(20_000));
        assert_eq!(fixed.advance_millis(500), Timestamp(20_500));
        assert_eq!(fixed.now(), Timestamp(20_500));
    }
}
