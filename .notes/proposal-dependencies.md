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
| 5. `rmcp`, `futures-util`, `tokio-util` | Darkroom | 26 / 25 / 26 |

Items share crates, so the rows do not add up to the totals.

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

## 5. `rmcp` in the app

`app/src/mcp` serves six tools over stdio. Two parts of `rmcp` do work for us: the protocol, and the
JSON Schema of each tool's input.

- **Serve both generations of the protocol.** The current revision, 2026-07-28, removed the
  `initialize` handshake: each request carries its version in `_meta`, and a server must answer
  `server/discover` ([changelog](https://modelcontextprotocol.io/specification/2026-07-28/changelog)).
  Clients of 2025-11-25 and earlier still open with `initialize`. The specification lets a server do
  both and says how to tell them apart
  ([versioning](https://modelcontextprotocol.io/specification/2026-07-28/basic/lifecycle)); `rmcp`
  3.16 does both today. Refused: one generation alone, which ties the server to one client version.
- **`initialize` picks the older generation for the process**, as the specification says. Before
  one, a request with no version in `_meta` is `-32602`, and one with a version we do not serve is
  `-32022` with the list of those we do. The older results leave out the fields that came with the
  new revision. The time to live and the cache scope of `tools/list` stay what `rmcp` sends.
- **Nothing the tools do not use.** The methods are `initialize`, `ping`, `server/discover`,
  `tools/list` and `tools/call`, with the `initialized` and `cancelled` notifications. Any other
  method is `-32601`. A bad argument is a tool result with `isError`, so the agent reads it
  ([tools](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)); an unknown tool is
  `-32602`.
- **Threads, and no async runtime.** One thread reads stdin and answers everything but a tool call;
  the editor's thread runs the calls in turn, as now; one thread writes stdout; the thread that
  started them waits for the client or the session to end. Nothing here waits on two things at once,
  so `tokio` leaves the app's manifest. Refused: tokio's stdin, which is an ordinary blocking read
  on a thread of its own, cannot be cancelled and can hang the runtime's shutdown
  ([`Stdin`](https://docs.rs/tokio/latest/tokio/io/struct.Stdin.html)).
- **One bound: the requests not yet answered.** The reader takes one of 16 permits for each and
  waits when none is left, so the client's pipe holds the rest; the permit comes back when the
  answer is written or dropped. Both queues hold as many as there are permits, so a send never
  waits, and a client that stops reading cannot block the editor's thread or the close of its
  window. A line past 1 MiB, far over any tool's input, is skipped to its end and answered with
  `-32700`. Refused: an error past the bound, which loses a request a moment's wait would serve.
- **Cancelled means not answered.** The calls in flight are a set of ids, and a cancel takes its id
  out. The editor's thread runs a call only if its id is still there, and answers it only if it
  still is. An id already in flight is `-32600`.
- **The end.** When stdin ends or a write fails, the client has left: the waiting calls drop and the
  one that runs finishes, as the editor is one thread. When the session ends, the calls that wait
  get the error that says why, each answer is written, and the server ends.
- **`Tool` is an enum of the six tools**, which gives each its name, description and schema and
  turns a name with its arguments into a job. A job answers with `Content`, a text or a PNG, and
  base64 is a short function of our own that runs as the answer is written. The parts are `protocol`
  (both generations, no I/O), `connection` (the threads, the permits, the ids), `tool`, `content`,
  and `params` and `session_thread` as they are. `serde_json` stays, as a direct dependency.
- **A `JsonSchema` derive in `common-derive`, behind a feature of its own**, reads the `serde`
  attributes and doc comments the parameter types already carry. It refuses a `serde` attribute it
  does not know, so a schema never differs from what is parsed without an error at compile time. Its
  trait sits in `common`, as `Introspect`'s does. Refused: `schemars` as a direct dependency, which
  keeps six crates for fourteen small types; schemas written by hand, a second copy of each type and
  its docs that drifts; extending `Introspect`, whose fields have no nested or recursive types,
  which a locator is.
- **`futures-util` goes from scenarium: an event's future sits in a `Pin<Box<Option<Fut>>>`**, which
  std alone refills and polls in safe code. A loop start then makes two allocations, not one, and a
  fire still none. Refused: `pin-project-lite`, a dependency to save one allocation for each loop
  start; an unsafe projection.
- **`tokio-util` goes from scenarium: `Worker` aborts its task in its own `Drop`.** `exit` then
  waits on the handle in place and clears it once the task is done, so an `exit` dropped halfway
  still leaves the handle for `Drop` to abort. A `JoinHandle` taken out of the worker, as the
  wrapped one is today, would leave the task running.
- **Cost: the protocol is ours to follow.** The last revision broke the handshake, and the next may
  break something else. The server can stay on the two generations it knows until a client drops
  them.

Tests: the present ones, on a client of a few lines that writes JSON, run for both generations, over
`std::io::pipe`; a version not supported and a missing one; a malformed line, a line too long, an
unknown method, an unknown tool, an id in flight twice; a cancel of a waiting call and of a running
one; a ping answered while a call runs; more requests than permits, all answered; a client that
stops reading while the session closes; the end of input while a call runs; the derive on one type
with every shape it accepts; the two allocations of a loop start; a worker whose `exit` is dropped.
The `tools/list` answer of `rmcp` is saved before it goes, and the new one is compared with it.
Last, the client that `.mcp.json` serves opens a project and takes a shot.

## Order

Each step is a commit of its own with its project's gate green, steps 4 and 5 one for each part, and
a submodule lands before Darkroom takes it.

4. `futures-util` and `tokio-util` in scenarium, then `rmcp` in the app. The first two leave the
   build only with `rmcp`.
5. `mundy`, then `zbus` 6, in palantir. Last, as it needs a check by hand on three systems.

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
