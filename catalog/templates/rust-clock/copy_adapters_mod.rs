//! Purpose: Groups the copied provider primitives and concrete adapter submodules inside
//! the declared adapters directory so composition roots wire live and deterministic clocks
//! cleanly under strict Hexagonal DDD boundaries.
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
Purpose: Declares the facade submodule implementing this workspace's domain clock port
on top of the locally copied StdWallClock, FixedWallClock, and FixedSignedWallClock provider
primitives while keeping operating-system calls isolated inside infrastructure.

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

/*
Purpose: Declares the provider submodule copied from the verified hachi-clock release
holding raw StdWallClock, FixedWallClock, FixedSignedWallClock, and StdClockError
host-time primitives so adapters bridge wall-clock reads without external dependencies.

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
pub mod provider;

pub use facade::{FixedClock, SystemClock};
