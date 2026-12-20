//! [`NodeRuntime`]: one node's cross-run lambda state.

use crate::decl::func::func_signature::FuncRef;
use crate::runtime::any_state::AnyState;
use crate::runtime::shared_any_state::SharedAnyState;

/// One node's persistent `state` and `event_state`, owned by the implementation in `owner`.
///
/// Unlike the digest-keyed cached output, this survives installs until
/// [`reown`](Self::reown) sees a different implementation.
#[derive(Debug)]
pub(crate) struct NodeRuntime {
    pub(crate) owner: FuncRef,
    pub(crate) state: AnyState,
    pub(crate) event_state: SharedAnyState,
}

impl NodeRuntime {
    pub(super) fn new(owner: FuncRef) -> Self {
        Self {
            owner,
            state: AnyState::default(),
            event_state: SharedAnyState::default(),
        }
    }

    /// Drops `state` and `event_state` when a different implementation owned them, so a changed
    /// function never inherits its predecessor's state.
    pub(super) fn reown(&mut self, owner: FuncRef) {
        if self.owner == owner {
            return;
        }
        self.owner = owner;
        self.state.clear();
        self.event_state = SharedAnyState::default();
    }
}
