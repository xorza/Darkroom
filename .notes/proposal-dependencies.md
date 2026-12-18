# Proposal: dependencies to drop, in Darkroom, palantir and fits-well

Temporary: as each item lands, its lasting decisions fold into the `AGENTS.md` or design document of
the project it governs, and this file goes when the last one does.

Counted are the third-party crates that build for the shipped app (`cargo tree -p darkroom-app -e
normal,build` per target), not the lockfile. 2026-12-18, Darkroom at `2f6532519`.

| | macOS | Linux | Windows |
|---|---|---|---|
| Today | 280 | 340 | 284 |
| All items landed | 227 | 276 | 235 |

The second row comes from a copy of the manifests with every item applied, resolved by cargo and not
compiled. Compile time is not measured.

| Item | Project | Crates gone (macOS / Linux / Windows) |
|---|---|---|
| 3. `mundy`, then `zbus` 6 | palantir | 5 / 2 / 5, and most of the `async-*` family on Linux |

Items share crates, so the rows do not add up to the totals.

## Decisions

- **The protocol's generation is each request's own**: one whose `_meta` names 2026-07-28 is served
  as such, also after an `initialize`, and one that names none is an older one once an `initialize`
  came ([versioning](https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle)).
- **`ping` answers the older generation alone**, as 2026-07-28 removed it
  ([changelog](https://modelcontextprotocol.io/specification/2026-07-28/changelog)).
- **`serde_json` is a dev-dependency of `common`**, whose tests hold a schema to what `serde`
  parses. It was in the build already.
- **A schema states no `default`**: the one `rmcp` gave, `false` for `copy`, is in the field's own
  words. The rest of `tools/list` is the same, word for word.

## New direct dependencies

- **Two crates a manifest starts to name, neither new to the build:** `serde_json` in `app`, today
  through `rmcp`; `objc2-app-kit` in palantir on macOS, through `arboard`. Refused: hand-declared C functions and Objective-C messages for the Apple crates, unsafe
  code no compiler checks against the system's headers; a JSON parser of our own, which would take out
  `serde_json` and `zmij`, the two crates that only `app` then keeps in the build.

## 3. `mundy` in palantir

palantir reads four settings through `mundy`: the color scheme, the double-click time, reduced
motion and reduced transparency. It already follows the power-saver mode itself, with a file for
each system. This reverses `AGENTS.md`, "A crate stays for what palantir should not write", for the
system's settings, and that line changes with it.

- **One `SystemWatch` for each platform, in place of `PowerSaverWatch`.** It follows every setting
  and sends a `SystemReport`, the desktop's settings or the power-saver mode; how many threads that
  takes is the platform file's own matter. `SystemReport::Desktop` holds a `DesktopSettings` of
  palantir's own types: the scheme, the double-click time, the motion and the transparency. Refused:
  a second watch beside `PowerSaverWatch`, which gives Windows two windows and two threads for
  messages that one window gets.
- **The watch's first report is the first read.** `SystemFollow::start` moves ahead of the first
  window and waits at most `FIRST_READ_TIMEOUT` for a `Desktop` report; a watch that ends without
  one, as with no session bus, ends the wait at once. Every report, the first included, also goes to
  the event loop, where one that moves nothing does nothing. The wait is written once, in the shared
  file. Refused: today's read and then a subscription, which reads twice.
- **Linux: the Settings portal's `ReadAll`, on a `PortalThread`.** One call gives the three
  namespaces we read, and a key the desktop lacks is simply absent
  ([Settings](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Settings.html)).
  The thread subscribes to `SettingChanged` first, then reads, and reads all again when one of those
  namespaces changes, so one function turns the answer into a `DesktopSettings`. A missing
  `reduced-motion` falls back to GNOME's `enable-animations`, as in `mundy`, and no transparency
  setting is read, as the portal has none. Refused: `Read`, which the portal deprecates and which
  takes a call for each key; applying each signal's own value, a second path to the same settings.
- **macOS: one observer, added and removed on the main thread.** It takes
  `NSApplication.effectiveAppearance` by key-value observing, the new value from the change itself,
  and `NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification` for motion and transparency.
  Each replaces its own part of the settings the observer holds under a lock, so neither needs the
  thread the other came on. The double-click time is read once, as now. Low Power Mode keeps its
  joining thread.
- **Windows: `UISettings` and `GetDoubleClickTime`, read again at `WM_SETTINGCHANGE`,
  `WM_SYSCOLORCHANGE` and `WM_THEMECHANGED`**, the messages `mundy` reads at. `UISettings` is
  Microsoft's route for a Win32 app to learn the color mode ([apply Windows
  themes](https://learn.microsoft.com/en-us/windows/apps/desktop/modernize/ui/apply-windows-themes)).
  The power-saver window takes them, and becomes a hidden top-level one, as a message-only window
  "[does not receive broadcast
  messages](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features)". A broadcast is
  sent, not posted, so the window procedure posts it back to its own loop, as it does a power
  setting. Refused: the `UISettings` events, where `AnimationsEnabledChanged` needs Windows 10 2004
  and no event covers the double-click time; `mundy`'s `WH_CALLWNDPROC` hook, which sees every
  message sent to the app's windows.
- **`zbus` goes to 6 in a commit of its own**, as `mundy` was the only crate that held it at 5. The
  proxy builder's setters stop returning a `Result`, `OwnedValue` becomes `OwnedVariant`, and the
  `default-rt` and `proxy` features replace `async-io` and `blocking-api`
  ([upgrading to 6](https://z-galaxy.github.io/zbus/upgrading-to-6.html)). `windows` stays at 0.62,
  where `wgpu-hal` holds it.

Tests: a `ReadAll` answer with each value, with none, with one of the wrong type, and with
`enable-animations` alone; the fold of each report, as now; a start whose watch reports, one whose
watch ends without a report, and one whose watch stays silent. By hand, on each system: each setting
switched while the showcase runs, and the watch dropped while the app runs.

Risk: this is the item with the most code that only a real desktop proves. CI cannot switch a system
setting.

## Order

Each step is a commit of its own with its project's gate green, step 5 one for each part, and
a submodule lands before Darkroom takes it.

4. `mundy`, then `zbus` 6, in palantir. Last, as it needs a check by hand on three systems.

## Kept

- **`nalgebra`**, 6 more crates: an SVD as accurate on ill-conditioned systems is not small, and
  every registration snapshot could move.
- **`resvg`**, 18 to 22: SVG icons are a public feature of palantir.
- **`ort`**, 20 to 22: nearly all of them download the runtime at build time. Without them each
  machine needs an install step.
- **`arboard`** and **`image`**: `image` stays while `arboard` builds it, and an `arboard` of our
  own is a clipboard for X11, Wayland, macOS and Windows.
- **`wgpu`**, **`winit`**, **`cosmic-text`**, **`notify`**, **`rfd`**, **`zip`**, **`blake3`**,
  **`ron`**, **`bitcode`**, **`libz-sys`**, **`rayon`**, **`tokio`**: each does work we should not.
