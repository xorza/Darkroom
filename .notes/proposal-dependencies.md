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
| 1. Feature cuts | all | 5 / 5 / 5, and 3 more from bench and test builds |
| 2. `bitvec` | fits-well | 5 / 5 / 5 |
| 3. `mundy`, then `zbus` 6 | palantir | 5 / 2 / 5, and most of the `async-*` family on Linux |
| 4. `sysinfo` | Darkroom | 2 / 1 / 3 |
| 5. `rmcp`, `futures-util`, `tokio-util` | Darkroom | 26 / 25 / 26 |

Items share crates, so the rows do not add up to the totals.

## New direct dependencies

- **Four crates a manifest starts to name, none new to the build:** `serde_json` in `app`, today
  through `rmcp`; `objc2-core-foundation` in `common` on macOS, through `notify`; `objc2-app-kit` in
  palantir on macOS, through `arboard`; `libc` in `common`, optional for benches today, always on
  for Unix. Refused: hand-declared C functions and Objective-C messages for the Apple crates, unsafe
  code no compiler checks against the system's headers; a JSON parser of our own, which would take out
  `serde_json` and `zmij`, the two crates that only `app` then keeps in the build.

## 1. Feature cuts

- **`zip` takes `deflate-flate2-zlib-rs` in place of `deflate`.** `deflate` adds `zopfli` and
  `bumpalo`, which run only above compression level 9; a document is written at the default level.
- **`nalgebra` takes `alloc` in place of `std`.** `std` adds `matrixmultiply`, `rawpointer` and
  `wide`. QR, SVD, LU and a matrix product over four random sizes, 9 × 9 to 400 × 20, gave the same
  bits with each feature set on one aarch64 machine, and every lumos library test passes there with
  it, the snapshots included. CI shows the same for x86-64.
- **fits-well takes `criterion` without default features**, as the other crates do. Its defaults
  put three `plotters` crates in every bench and test build of the workspace.

## 2. `bitvec` in fits-well

`bitvec` types are in the public API: `ColumnData::Bit`, `ColumnView::Bit`, `as_bit`,
`BitColumn::row` and `WriteColumn::bits`. Lumos reads no bit column.

- **A decoded `X` column stays packed, in a `BitVec` of our own**, eight bits a byte, most
  significant first. `BitView` is its borrowed twin, a copyable view of bytes, a start bit and a bit
  count, as Arrow's
  [`BooleanBuffer`](https://docs.rs/arrow-buffer/latest/arrow_buffer/buffer/struct.BooleanBuffer.html)
  is a buffer with an offset and a length in bits. They take the place of `bitvec`'s two types in
  `ColumnData`, `ColumnView`, `as_bit` and the two conversions, each in a file of its own. Refused:
  `Vec<bool>`, as astropy
  ([`_convert_x`](https://github.com/astropy/astropy/blob/main/astropy/io/fits/fitsrec.py)) and
  cfitsio ([`ffgcx`](https://heasarc.gsfc.nasa.gov/docs/software/fitsio/c/c_user/node82.html))
  decode it, which takes eight times the memory; keeping `bitvec`, five crates for this one column.
- **The unused low bits of a `BitVec`'s last byte are zero**, which every way to build one keeps, so
  its equality is its bytes' and length's, as `bit-vec` holds its last word
  ([source](https://docs.rs/bit-vec/latest/src/bit_vec/lib.rs.html)). A `BitView` lies over a file's
  bytes, which may break that, so its equality compares the bits it covers.
- **Unaligned bits are handled in two places:** a view's bytes read realigned to its start, the last
  one masked, and a `BitVec`'s append, which shifts each such byte onto its tail. A copy, an
  equality, a cell written to a table and a decoded row all go through them, with a straight byte
  copy when both sides start on a byte.
- **The surface is what the crate and its tests use.** Both have `len`, `is_empty`, `get`, an index
  and an iterator; a view also slices, and a `BitVec` also collects from `bool`s and appends a view.
  Refused: `bitvec`'s whole slice interface, `count_ones` and the bit operators included, which an
  iterator gives.
- **`BitColumn::row` returns a `BitView`,** read in place as now, always from a byte's first bit
  (FITS 4.0 §7.3.2).
- **`WriteColumn::bits` takes each row as anything that gives `bool`s**, so an array, a `Vec<bool>`
  and a `BitView` all do. A caller with a packed column passes `ColumnData::Bit` to `fixed`.
- **`BitColumn[row]` goes; `row(r)` stays.** An index returns a reference, which a view made on the
  spot cannot be. `BitColumn[(row, col)]` stays.
- **It breaks the public API**, so the next release is a new minor version. `cargo drive surface`
  runs with the change, and the README and the design document's "No re-export of another crate's
  items" stop naming `bitvec`.

Tests: the existing fixed, `PX` and `QX` round trips; a view at each start bit from 0 to 7 and of 0,
1, 7, 8, 9 and 17 bits, copied, compared and appended onto a tail of each length, against the same
bits as `bool`s; a view over bytes whose unused bits are set equal to one whose are not; unused low
bits written as zero.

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

## 4. `sysinfo` in common

Three figures come from it: the memory available, this process's memory, and on Unix a volume's free
space. The Windows file already asks the system for its free space.

- **Available memory, macOS:** active, inactive and free pages from `host_statistics64`, the formula
  `sysinfo` takes from
  [XNU's documentation](https://github.com/apple-oss-distributions/xnu/blob/main/doc/vm/memorystatus_notify.md).
  The fallback for a figure of zero goes: it covered an older formula that subtracted compressed
  pages. The host port is released after each read.
- **Available memory, Linux and Windows:** `MemAvailable` of `/proc/meminfo`, and `ullAvailPhys` of
  `GlobalMemoryStatusEx`. The control-group and job-object limits stay as they are. Refused:
  `sysinfo`'s estimate for a kernel older than 3.14, which has no `MemAvailable`. A system that
  gives no figure panics with what was missing, as `SystemMemory::available` documents now: a zero
  would read as a full machine.
- **This process's memory is its private memory, on every system**, the sum Chromium reports as its
  private footprint
  ([`CalculatePrivateFootprintKb`](https://chromium.googlesource.com/chromium/src/+/HEAD/services/resource_coordinator/memory_instrumentation/queued_request_dispatcher.cc)):
  `ri_phys_footprint` of `proc_pid_rusage` on macOS, `RssAnon` and `VmSwap` of `/proc/self/status`
  on Linux, `PrivateUsage` of `GetProcessMemoryInfo` on Windows. Chromium also subtracts what its
  processes share on macOS; this app is one process. The resident set read today also counts the
  pages of every mapped file, which lumos's frame store makes of every spilled stack and the system
  drops at will, and leaves out what was compressed or swapped. Refused: the resident set, as now;
  the footprint on macOS alone, one label with two meanings. Cost: the number changes for the same
  load, and on Windows it is the commit charge. `status` is as inexact as `statm` by a few pages a
  thread ([proc_pid_statm(5)](https://man7.org/linux/man-pages/man5/proc_pid_statm.5.html));
  refused: `smaps_rollup`, exact and "much slower".
- **`ProcessMemory::used()` replaces `ResidentMemory`,** with no state, as
  `SystemMemory::available()`: what it kept was `sysinfo`'s. Darkroom's once-a-second sampler, named
  `ProcessMemory` today, becomes `MemorySampler`, as a type name has one meaning in the workspace.
  Its doc comment stops saying that Activity Monitor and Task Manager show the same figure, which no
  page of Apple's or Microsoft's found says.
- **Free space, Linux: `statvfs`,** `f_bavail × f_frsize`, with `None` for a file system of no
  blocks, as `/proc`. It also answers for a network share or a tmpfs, which the disk list leaves out
  today, so a spill to a share with too little room is refused at the start, where today it fails
  when the share fills.
- **Free space, macOS: `volumeAvailableCapacityForImportantUsage`,** falling back to
  `volumeAvailableCapacity` at zero, as `sysinfo` does. It counts what the system would clear to
  make room, such as purgeable files; Apple gives it for data "based on a user request"
  ([checking volume storage capacity](https://developer.apple.com/documentation/foundation/checking-volume-storage-capacity)).
  Refused: `statvfs` there too, which leaves that space out and would refuse a stack that fits.

Tests: the existing ones for each figure, the Linux parsers on fixed text, and a missing path; the
private memory grows by at least the size of a buffer once it is written. Before `sysinfo` goes, its
available memory and free space are compared with ours once on each system.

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

1. The feature cuts, in fits-well and Darkroom.
2. `bitvec`, in fits-well.
3. `sysinfo`.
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
