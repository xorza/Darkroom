# Darkroom

A node-graph editor for image and data pipelines: a graph compiles → plans →
executes on a background worker; the editor is a native desktop app on
Palantir.

## Crates

Workspace members, each in `crates/` under its own name, after the crates it
uses:

- **`common`** — the shared base: ids, serialization, cancellation, the 2D
  grid, the logger, and every I/O and thread call. A leaf: in-tree it uses
  only its own derive crate.
- **`simd`** — every vector instruction of the workspace: the vector types,
  their ops specified to the bit, and the kernel dispatch. A leaf.
  `crates/simd/AGENTS.md` holds its decisions.
- **`scenarium`** — the node-graph framework: the authoring model and the
  compile → plan → execute pipeline.
- **`imaginarium`** — pixels in both layouts, interleaved and planar, with
  their codecs and ops, on the CPU and, behind a feature, the GPU.
- **`libraw`** — a safe wrapper over LibRaw: LibRaw built statically from its
  submodule, every `unsafe` call into it, and LibRaw's state read as plain
  Rust values.
- **`lumos`** — the astronomical image-processing pipeline.
- **`lens`** — the node-function library: application nodes and adapters from
  `imaginarium` and `lumos`.
- **`darkroom`** — the editor's library: its core, its GUI and the driver that
  plays input into it; editor work may need a matching Palantir change.
  `crates/darkroom/AGENTS.md` holds its decisions, the editor harness, the
  document file and wire ties among them.
- **`darkroom-app`** — the `darkroom` binary: the window, and with
  `--mcp --headless` the editor as an MCP server over stdio, for an agent to
  open projects in, click through and look at. `packaging/` makes its bundles.

**`crates/` is flat, and a folder is named as its crate**, a derive crate too:
adding or splitting a crate asks for no place in a tree, and `crates/*` lists
the members ([Large Rust Workspaces](https://matklad.github.io/2021/08/22/large-rust-workspaces.html)).
Refused: folders that group crates by topic, which drift from what the crates
use; the crates at the root, among what is not one.

The submodules `palantir` (GUI) and `fits-well` (FITS) are standalone
projects, `exclude`d from this workspace with their own lockfiles and
profiles. Run cargo for them from their own directory, and keep their
`Cargo.toml` valid in a standalone checkout — never inherit from this
workspace.

`crates/libraw/LibRaw` is upstream LibRaw at a release tag; never edit it. Its
FFI bindings are committed in `crates/libraw/src/sys/bindings.rs`, so no build
needs libclang; when the submodule moves, `cargo run --manifest-path
crates/libraw/bindgen/Cargo.toml` regenerates them, which needs libclang: Xcode
tools on macOS, `winget install LLVM.LLVM` on Windows, `libclang-dev` on
Linux.

## Verification

The gate is one chain of plain cargo commands, run from the root. Each is an
alias in `.cargo/config.toml`, and the chain stops at the first that fails:

```
cargo fmt --all && cargo gate-lint && cargo gate-lint-nogpu && cargo gate-ship && cargo gate-doc && cargo gate-test && cargo gate-doctest
```

Each command reports every error it finds, through `--keep-going` and
`--no-fail-fast`, so one failed run shows all of its own. `fmt --all` also
formats the submodules, each by its own `rustfmt.toml`. **Run the gate once
the work asked for is done, after its last edit, and before each push**:
master takes direct pushes, and CI runs the same lanes on three OSes.

A filtered `cargo gate-test <name>` is the cheapest way to see an edit work: it
builds the gate's own test shape, so the gate finds that build fresh. A change
in `palantir` or `fits-well` also runs that submodule's own gate, from its
folder, as its `AGENTS.md` says.

`cargo real-data [filter]` runs the tests that read the gitignored dataset. A
change in `simd` also lints the other architecture, with `cargo lint-x86` or
`cargo lint-aarch64`.

An agent sees the editor through the `darkroom` MCP server: `cargo mcp`
builds it, and Claude Code starts it, `darkroom --mcp --headless`, from
`.mcp.json` on its next launch. Then
`darkroom_open {"project": "crates/darkroom/sample/sample.darkroom", "copy": true}` and
`darkroom_shot {}`. A project opens in place, so leave out `copy` only to edit the
file itself.

CI runs on [`xorza/rust-ci`](https://github.com/xorza/rust-ci), as `palantir` and `fits-well` do: the same lane on
every OS, `.github/workflows/gate.yml`, and a failure that names its crashes and failed tests. macOS
is a run of its own, and one that no Mac took is a warning. Its README holds the decisions
the three share. A push names a submodule commit that is on GitHub: `git config
push.recurseSubmodules check`, once in each clone, has git refuse one that is not.
`rust-toolchain.toml` pins the compiler, so rustup installs that version on the first use in each of
the three folders.

## Test code

`internals` is the one feature for what only tests and benches build. Every
alias that builds a test, a bench or an example turns it on, by
`--all-features` or `--features internals`, and every dev-dependency on such a
crate turns it on, so every test, bench and example build has it. No crate
dev-depends on itself: the edge made cargo build each crate's unit tests after
its library, 4 s of a 29 s build in a measurement of a larger workspace. Code a bench
or another crate's test reaches is gated `#[cfg(feature = "internals")]`; a
reach-in only the crate's own tests call is gated `#[cfg(test)]`. The gate
stands on the module, and the module's name says who may call what it holds:

- `internals`, under the feature: a bench or another crate's test.
- `test_internals`, under `#[cfg(test)]`: tests of other files of the crate.
- `tests`, private: the file's own tests alone.

The methods of a helper type stay together, unless one needs the other gate.
Refused: one module with a gate on each test-only item, which puts one on each
`use` behind it too; one `internals` under the feature for both, as a helper that reads what only a test build keeps, like a
`TestOnly` counter of palantir, does not compile in a bench build; every helper
in `tests`, which opens it to the crate and leaves files a `tests` that holds
no test. Never `any(test, feature = "internals")`: a wrong gate shows as dead
code in a `--features internals` build. The one exception is a test-fixture
tree: it compiles whole under `internals`, and an `expect(dead_code)` outside
tests on its root covers what benches leave unused.

## Benches

A crate with benches has one target, `benches/<crate>.rs`, whose one group
runs `bench::run`; each driver sits in a `bench.rs` beside the code it
measures. An `atomic` case times one operation on the unit production hands
it; an `integration` case times a pipeline stage, a frame or a public entry
point end to end on a scene. An id is `<kind>/<group>/<case>`, and criterion's
filter selects by it; a crate with GPU cases puts the backend first in every
case, so `'/cpu/'` opens no device. An `atomic` case of a vector kernel runs
for the scalar reference and each tier the CPU has. `cargo bench-all` runs
every bench of the workspace and `cargo bench-once` each case once, criterion's
arguments after a `--`; each submodule runs its own.

## Conventions

- **I/O and thread creation go through `common`**; `clippy.toml` refuses the
  direct calls elsewhere, tests included. A task on a running pool or runtime
  is not a thread and stays as it is.
- **Every thread the program starts is stated**: each has a name of at most 15 bytes, what Linux
  keeps of one, the owner of a tokio runtime states its thread counts, and `main` starts the one
  rayon pool through `common::par::start`, as Bevy sizes its pools in one place
  ([`TaskPoolOptions`](https://docs.rs/bevy/latest/bevy/app/struct.TaskPoolOptions.html)).
  `common::internals::running_threads` counts the process's threads by name, and a test in
  `darkroom-app` holds the served editor to exactly its own, so a new one is a decision. It reads
  the system's list.
  Refused: a register of the threads `common` spawns, which misses those a library, a driver or the
  system starts; tokio's defaults, a worker a core and 512 blocking threads
  ([`Builder`](https://docs.rs/tokio/latest/tokio/runtime/struct.Builder.html)), where one task
  runs.
- **A library takes bytes, readers and writers, never paths**; the caller
  opens through `common::fs`. The submodules and imaginarium's codecs are
  such libraries.
- **A poisoned lock is a logic error.** Locks go through `common::MutexExt` and `CondvarExt`,
  which panic on poison; `clippy.toml` refuses the direct calls. Refused: recovering, which lets
  a test pass over data a panic left half-changed; `parking_lot`, whose guard turns `Send`
  build-wide under `send_guard`.
- **Parallel loops do not nest.** `common::par` refuses a loop started inside
  another: rayon has no work isolation, so a worker that waits in an inner loop
  runs other jobs on its stack, and a per-thread scratch is not its own.
  `common::par`'s module doc gives the sources.
- **Arch code lives in `simd` alone.** No other crate holds `std::arch`,
  `#[target_feature]` or a `cfg(target_arch)`; `clippy.toml` refuses the
  register types elsewhere. A kernel is generic over `simd::Isa`.
- **A transcendental float function goes through `common::Libm`, and on a per-pixel or
  per-sample path through `simd::Math`**: `clippy.toml` refuses std's `sin`, `powf`, `ln` and the
  rest, whose precision the [Rust docs](https://doc.rust-lang.org/std/primitive.f64.html#method.sin)
  leave to the platform, the Rust version and even the call, so a result has the same bits on
  every system, and the snapshots of `lumos` hold each lane to them. As `bevy_math::ops` routes
  them. `libm` runs several times slower than a system's libm on `powf` and f32 `exp`, so a hot
  loop takes `simd::Math`'s own functions, eight lanes at a time with their accuracy stated and
  tested, as Box2D writes its own for determinism and speed
  ([Catto](https://box2d.org/posts/2024/08/determinism/)). Refused: std's, which gives each
  system its own bits; a function of our own for every call, each needing its own accuracy
  tests. `palantir` and `fits-well` hold their own, as a submodule stays standalone. Outside this
  rule: LibRaw and ONNX Runtime call their own, and `statrs` checks `lumos`'s distributions in its
  tests alone.
- **Every vector kernel is bit-identical to its scalar reference** on one
  architecture (`crates/simd/AGENTS.md` holds the NaN limit across two), and a test
  holds each tier the CPU has to it, the special values of its inputs
  included.
- **A closure bound that comes back has a name**, `impl SlotJob<S, R, E>` for a job of `par::slots`:
  a trait over the `Fn` it stands for, with one blanket impl, as stable Rust has no alias for a
  bound ([RFC 1733](https://rust-lang.github.io/rfcs/1733-trait-alias.html)), and as palantir names
  its handlers. Refused: a name for a short closure of one place, which reads as itself.
- **`From` and `TryFrom` are lossless.** A conversion that loses data is a
  named method each caller names, as `InterleavedImage::without_alpha`.
- **Errors are cases, each in its domain**, a foreign error kept as its own
  type. A type valid by construction has a `checked` that returns the error
  and a `new` that is sugar over it and panics on that error. Refused: one
  `Error` of messages, which no caller can match on.
- **An error names its cause in `source` alone**, and every report prints it
  through `common::ErrorChain`, which walks the chain. Refused: the cause in
  `Display` too, which a chain prints twice; the cause in `Display` alone,
  which no caller can walk to
  ([error-handling project group](https://blog.rust-lang.org/inside-rust/2021/07/01/What-the-error-handling-project-group-is-working-towards.html)).
- **One behavior in every build.** Refused: a diagnostic on in debug alone.
- **One behavior on every platform is the direction, not a strict rule**: of two designs, take the
  one that behaves alike on more systems, and close a gap where that can be done well. One that
  stays says why where it is decided: it is speed alone, the system decides it (a person's
  settings, what a device can hold), or closing it costs more than it gives. The bits a computation
  gives stay a rule, as the entries on `common::Libm` and the vector kernels say.
- **No backward compatibility.** Change serialized shapes and the workspace
  crates' APIs freely: no migrations, compat shims, legacy deserializers or
  legacy-format tests. `palantir`'s public API waits for a go-ahead, as its
  `AGENTS.md` says.
- **New ids come from `uuidgen | tr 'A-Z' 'a-z'`** — every new `common::Id`
  UUID, never hand-typed or invented, which can collide; `rg` it to confirm it
  is unique. A shipped id never changes: saved graphs bind to it. A func whose
  result changes keeps its id and raises its revision, which keys the values kept
  of it; `crates/lens/snapshots/func_outputs.ron` holds the output of each cached
  func to that. A func's port
  ids are the numbers it gives its ports, unique on each side: one shipped is
  never changed or given to another port, as a protobuf field number
  ([field numbers](https://protobuf.dev/programming-guides/proto3/#assigning)).
- **Decisions live in the `AGENTS.md` files and in doc comments**, each with
  its reason and source: a link or the practice it follows. A file holds what
  stays true as the code changes, the direction, the rules and what was
  refused, not measurements, history or what the code already states; a
  crate's sit in its own `AGENTS.md`.
- **`docs/` holds what is not a decision**: `ISSUES.md` the open issues,
  `TODO.md` the work ahead, `PERF.md` the performance journal, `research/` the
  dated facts and measurements a decision cites, and a `review-*.md` until its
  work lands, as `palantir` and `fits-well` keep theirs. Refused: a hidden
  folder beside it, which `rg` and file browsers skip by default while code
  cites what it holds.
- **A document is parsed once, at load.** The load handles each inconsistency
  with the library and reports it; the edit gate keeps the document
  consistent after that. At run time and in each frame, code asserts the
  document is valid and does not check it again or fall back.
- **A type a text file holds refuses a field it does not hold**, and a field every write writes
  takes no `default`: each named-field type of a document, a clip or a palette carries
  `#[serde(deny_unknown_fields)]`, on the type it reads through when it reads through another,
  so a file of another shape fails on the field it names. Refused: serde's default, which skips
  an unknown field ([container attributes](https://serde.rs/container-attrs.html#deny_unknown_fields)),
  so a field renamed or moved loads as absent and a save writes the loss back, as a document saved
  before `wiring` opened with every wire gone. The preferences file stays lenient, a partial one
  loading on defaults.
- **No value held by shared ownership is serialized.** A write copies the value once per
  holder and a read gives each holder its own, so the sharing the type states is gone; a serialized
  type holds the value itself, or an id into a table written once. Refused: serde's `rc` feature,
  which "does not preserve identity and may result in multiple copies of the same data"
  ([feature flags](https://serde.rs/feature-flags.html#rc)) and which Cargo's feature unification
  turns on for every `Rc` and `Arc` in every crate; `#[serde(with)]` through the pointer, which
  leaves a heap value inside a type.
- **Raw bytes are lowercase hex in text.** A serialized field of bytes, a
  digest or a byte string, takes `#[serde(with = "common::hex_bytes")]`: a
  text format writes two hex digits a byte, as blake3, git and `Cargo.lock`
  write a digest, and a binary format the bytes as the type holds them, so a
  binary layout does not move. Refused: serde's own form, a tuple of numbers
  four times as long in a document; base64, a third shorter, which mixes case
  and reads worse.
- **A manifest follows the Rust style guide's
  [Cargo.toml conventions](https://doc.rust-lang.org/nightly/style-guide/cargo.html)**: keys
  version-sorted in each section, `[package]`'s `name` and `version` first and `description` last,
  no blank line inside a section, and an array or inline table on its key's line when it fits in
  100 columns, else an array one item a line and a table a section of its own. Sections run in the
  [Cargo reference](https://doc.rust-lang.org/cargo/reference/manifest.html)'s order, `[workspace]`
  leading a virtual manifest as `[package]` leads the rest. Refused: dependencies grouped by blank
  lines or by origin, an order no tool holds and each edit drifts from.

## Names

One word, one meaning, in the workspace crates; the submodules keep their own.

- **A wire joins an output to an input.** `Binding` is what an input holds,
  `Const` or `Wire`; the GUI draws a wire and an event subscription alike as
  wires. Refused: edge, connection and link for it — "edge" is the graph's
  general word for a wire or a subscription, and "link" a text hyperlink.
- **A subscription joins an event to a trigger**, as a wire joins an output to an input: an
  *event* is what a node fires, a *trigger* where a node is triggered, a sink's or a triggered
  instance's own on its header row, or the `Outputs` node's, one per interface event. The
  *emitter* fires and the *subscriber* is triggered; the GUI draws a subscription as an *event
  wire*. As Unity's trigger ports, a Unity subgraph's Input node with a trigger output and its
  Output node a trigger input
  ([nodes](https://docs.unity3d.com/Packages/com.unity.visualscripting@1.9/manual/vs-nodes.html)).
  Refused: pin, which stays keep-in-place, the inspector's Pin and a tie's pinned angle;
  listener, a code term the canvas does not show; "subscription wire" beside "event wire".
- **Fixed short forms.** `idx`, `pos`, `ctx`/`Ctx`, `dir`, `bg`, `col`,
  `exec`, `desc`, `decl` (a declaration), `cur`, `prev`, `wid` (a palantir
  `WidgetId`), and their plurals with `s` (`idxs`, `poss`), in every name;
  prose and test names keep whole words. A name a foreign API sets keeps its
  own form, as `Iterator::position` and `std::task::Context`; a term of
  another meaning keeps its own, as a sensor's dark current and palantir's
  `ContextMenu`.
- **`count` is a count, `len` a count of elements or bytes, `length` a
  geometric length.** `*_count`, as std's `Iterator::count`; `len` as std's
  `len()`. Refused: `num_*` and `n_*` for a count — `SmallN` is the statistics
  term — and `length` for bytes.
- **`*Config` is what a caller sets, `*Params` what a stage derives** from a
  config and reads. Refused: `*Options` and `*Settings`.
- **An acronym is one word,** as the Rust API Guidelines case it: `GraphUi`,
  `LmModel`.
- **A type name keeps one meaning in the workspace.** Where two crates would
  declare one name past its module, the narrower use takes a qualified one, as
  `imaginarium::AffineWarp` beside `lumos::Transform`; an error and its alias
  carry their domain, as `ExecError` and `ExecResult`.
- **A data type a person reads is named in Title Case**, the built-ins `Integer` and `Boolean`,
  as node names, port names and variant labels are, as Blender gives its labels MLA title case
  ([commit](https://developer.blender.org/rB2917f550caa9e7a3724c7597bdeaec989a339138)) and names
  its sockets `Integer` and `Boolean`; a derived type takes its identifier's words, and an
  acronym written as a word (`Hdr`) its own `name`. A test over darkroom's composed library holds
  every name to it. Refused: lower case, which turns `ONNX` and `RAW` into code words; `Int` and
  `Bool`, programmer short forms.
- **One channel is `mono`.** `luma` is the Rec. 709 weighted sum of encoded
  samples, and an RGB value with `R = G = B` a neutral. Refused: `L`, the PIL
  mode name; `gray` and `grey`, which the crates spelled both ways.
- **A descriptor is a `desc`, a `USize2` a `size`.** Refused: `dimensions`,
  which named both.
- **Bytes are KiB, MiB and GiB**, 1024-based as RAM is sized, the IEC 80000-13 names. Refused:
  SI kB at 1000, and KB at 1024, which the standard reads as 1000
  ([Ubuntu units policy](https://wiki.ubuntu.com/UnitsPolicy)).
- **A run time under 1 µs reads in ns**, and one above 0 that prints as `0ns` reads `<1ns`, so
  time taken never reads as none.
- **A compound is a graph with an interface, held by a document**, and a node of it an
  *instance*. Its *boundary nodes*, `Inputs` and `Outputs`, show its *interface*, the ports it
  has. The main graph and the compounds are the *graph set*. As Bifrost's compounds, made from a
  selection whose outside connections become its ports, exploded back into nodes and published
  to share
  ([menu reference](https://help.autodesk.com/cloudhelp/ENU/Bifrost-Common/files/build-a-graph/Bifrost_Common_build_a_graph_menu_reference_html.html)).
  Refused: "subgraph", which names it a part of another graph, as a library definition placed
  nowhere is not; "group", which stays free for visual node groups; "function", as a `Func` is a
  library declaration with a lambda; "macro", a reserved Rust keyword that no variable can take.
- **A declaration is what a node resolves to**: a func, a compound for its instance, or a
  compound for one of its boundary nodes; its *ports* are the inputs and outputs it shows.
- **A program node is a node of the compiled program**, and an authored node inside a compound
  makes one per instance; an *instance path* is the instances from the main graph down to a graph.
- **A ghost is what a graph keeps and cannot hold**: a *ghost node*, a node its scope refuses;
  a *ghost wire*, *ghost constant* or *ghost subscription*, wiring the scope refuses or that
  touches a ghost node; a *ghost port*, a port such wiring names that its node no longer
  declares. Refused: "stub" for the node, which stays the word for a test double
  (`internals::stub_func`), beside "ghost" for its wiring.
- **A side is what the editor keeps beside one compound**: its view, the instance its pane shows
  it through, and its place in the library. The *active graph* is the one the window's commands
  act on; a *fragment* is a set of nodes as Duplicate, Copy, Paste, Collapse and Expand move it.
- **The library folder holds what documents share**; `Library` stays scenarium's registry of
  funcs and types, and a *file kind* is a registered set of file extensions under a name.
- **The surround is the editor's menu bar, tab strip and status bar**;
  `chrome` is palantir's `Chrome` alone, a widget's fill, border, radii and
  shadow. Refused: chrome for the surround, and frame, which is one pass of the
  render loop.
