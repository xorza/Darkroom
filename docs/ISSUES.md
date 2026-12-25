# Open issues

## Decide

- **Do three workarounds for palantir go?** They were written before palantir did the same itself. Read in the code,
  not run. **Remove them (my pick):** `space_above_results` in
  `crates/darkroom/src/gui/pane/graph_ui/gesture/new_node_ui/mod.rs:223`, as a hug scroll now shrinks to what its
  siblings leave; the probe chord in `gui/format/gesture_keys.rs:30`, as `ShortcutMods` now displays itself; the port hit
  test by rect in `wire_ui/mod.rs:96,130` and `port_layer.rs:84`, as `Ui::drop_target` answers it and respects what
  lies on top. Cost: three small edits, and a look at the new-node palette and at a wire drop. **Keep them:** no work,
  and two rules for one thing.
