//! Compare live implementation evidence with one immutable architecture snapshot.
use super::trace::{Source, module_matches, separate_layer_dirs, under};
use super::*;
use contracts::{FeatureScope, PRODUCT};

mod inspection;
mod report;
mod structure;
mod upgrade;

pub use inspection::{audit_cli, audit_summary};
use report::Report;
