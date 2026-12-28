//! [`NodeBody`]: what a fixture's node computes.

use crate::data::const_value::ConstValue;
use crate::data::dynamic_value::DynamicValue;

/// What gives a fixture node's output of its inputs: a name for each closure that does. Nothing
/// implements it by hand.
pub trait NodeBody: Fn(&[DynamicValue]) -> ConstValue + Send + Sync + 'static {}

impl<F> NodeBody for F where F: Fn(&[DynamicValue]) -> ConstValue + Send + Sync + 'static {}
