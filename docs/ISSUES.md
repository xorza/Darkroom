# Open issues

- **`Scope::title` and `GraphSet::manifest` pass over a live node that does not resolve.** `title`
  reads empty and `manifest` leaves the node's func out, though a graph holds only nodes that
  resolve and `Scope::decl` panics on another. Ten of darkroom's tests save or show a document whose
  nodes the library they pass does not hold, so they rest on it.
