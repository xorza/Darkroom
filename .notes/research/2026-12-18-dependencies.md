# Dependencies of the shipped app (2026-12-18)

Third-party crates that build for the app, by `cargo tree -p darkroom-app -e normal,build` on each
target, not the lockfile.

| | macOS | Linux | Windows |
|---|---|---|---|
| Before | 280 | 340 | 284 |
| After | 227 | 276 | 235 |

Gone: `rmcp`, `sysinfo`, `futures-util` and `tokio-util` here, with features of `zip` and
`nalgebra`; `bitvec` in fits-well; `mundy` in palantir, which let `zbus` go to 6 and its `async-*`
family go.

## Looked at and kept

- **`nalgebra`**, 6 more crates: an SVD as accurate on ill-conditioned systems is not small, and
  every registration snapshot could move.
- **`resvg`**, 18 to 22: SVG icons are a public feature of palantir.
- **`ort`**, 20 to 22: nearly all of them download the runtime at build time. Without them each
  machine needs an install step.
- **`arboard`** and **`image`**: `image` stays while `arboard` builds it, and an `arboard` of our
  own is a clipboard for X11, Wayland, macOS and Windows.
