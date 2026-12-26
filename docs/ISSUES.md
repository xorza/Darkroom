# Open issues

- **A lumos test fails on a machine with 32 threads.**
  `pipeline::tests::wider::a_framing_moves_the_frame_and_not_the_stack` panics in `between_tiers`
  (`crates/lumos/src/pipeline/tests/wider.rs`) with "the larger master needs more" on every run.
  The same binary passes when held to 4, 8 or 16 of the threads, as CI's machines are smaller.
- **Selected text in a node's number editor is hard to read in the dark theme.** `ConstEditorTheme`
  (`crates/darkroom/src/gui/theme/const_editor_theme.rs`) gives the number editor the text field's selection wash, which
  is computed for the text field's fill, while the focused number editor lies on a lighter one.
- **`unsaved_work_of_a_crashed_session_is_offered_and_restored` can fail** (`crates/darkroom/src/gui/app/tests.rs`), as
  it did once in CI on Linux: it asserts that the restored copy is still held "until this session's is written", while a
  background write is already under way and may have landed.

## Decide

- **Do three workarounds for palantir go?** They were written before palantir did the same itself. Read in the code,
  not run. **Remove them (my pick):** `space_above_results` in
  `crates/darkroom/src/gui/pane/graph_ui/gesture/new_node_ui/mod.rs:223`, as a hug scroll now shrinks to what its
  siblings leave; the probe chord in `gui/format/gesture_keys.rs:30`, as `ShortcutMods` now displays itself; the port hit
  test by rect in `wire_ui/mod.rs:96,130` and `port_layer.rs:84`, as `Ui::drop_target` answers it and respects what
  lies on top. Cost: three small edits, and a look at the new-node palette and at a wire drop. **Keep them:** no work,
  and two rules for one thing.
