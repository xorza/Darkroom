# Open issues

- **A copy nobody edited reads changed here once a compound it places was published or updated on
  its own** (`crates/darkroom/src/core/document/sync_state.rs`, `SyncState::of`). The outer copy
  reads in sync by equality alone, as its last share holds digests over the inner one's older form;
  at the library's next change to the outer one it reads changed in both, and a copy that follows
  the library gets no update.
