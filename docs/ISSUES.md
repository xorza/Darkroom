# Open issues

- **A copy nobody edited reads changed here when a compound it places has no share recorded**
  (`crates/darkroom/src/core/document/sync_state.rs`, `SyncState::of`). A pasted compound that starts
  to follow the library, or one placed over an equal compound the document held, records its own
  share alone. Once another compound it places was published or updated on its own, the library's
  next change to the one without a share makes the outer copy read changed in both, and a follower
  gets no update.
