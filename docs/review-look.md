# Darkroom's look and use, redrawn

The picture is why anyone opens the editor, and today it is the smallest thing in the window. This
proposal gives it the room, lets the viewer show any node, and quiets the rest: a node's
controls appear under the pointer, its numbers step back, and glass is kept for what floats.

The screens, with today's below them: [Darkroom redesign](https://claude.ai/artifact/RzbXb6fiyc9pZtg5aCCyJy).

## What is wrong

- **The picture is small, and covered.** A preview card shows about 150 px of it. The viewer is 450 px
  wide, and three toolbars lie over its edges.
- **Only a Preview node can be viewed.** To look at a step you add a node, wire it and press it. Seven
  of the sample's 17 nodes are there only for that.
- **Every node shouts.** Each carries three to five icon buttons, a rule, and a dark footer whose green
  `166ns` weighs as much as the node's name.
- **Three bands stand above the canvas**, 125 px together: menus, tabs, then a row of pills. The run
  controls repeat in each graph pane, though they act on the whole window.
- **Lime means everything**: the tab, the selection, links, toggles, arrows, slider fills. The
  selected node is one lime thing among ten. A slider's olive fill also reads as the Float type.
- **Glass shows nothing.** The popups are frosted, but gray lies behind them, so they read as gray.
- **The node palette hides the graph and shows eight rows**, each with a description cut short.
- **Preferences and the keyboard page replace the graph.** Most of the pane stays empty, a hint
  wraps under itself, and two gestures are listed twice.
- **The interface editor is crowded**: two rows a port, with loose `default` and `clear` between them.
- **An empty document offers one line of gray text**, and no way to open a picture.
- **A preview says "No value yet" beside a green check** while its thumbnail is being made.

## Decisions

**The ground stays neutral.** First Light puts its picture behind everything, and an editor must not:
color beside a picture changes how the picture is judged, which is why the surround is gray today.
Beauty comes from the picture itself, larger and uncovered. Refused: a tinted or blurred picture as
the canvas; colored nodes.

**Glass is for what floats over content.** That is the viewer's toolbar, the zoom, the breadcrumbs, the
node palette, menus and messages. Nodes stay solid: a graph draws dozens, each would cost a blur, and
text on them must hold over any wire. Over a picture the glass is dark in both schemes, as a picture
has no scheme.

**The viewer shows any node.** An eye in a node's header, or V, shows its first image output; the node
keeps the eye while it is shown. The view is not the selection, so you can tune an early step while
watching the last one. Substance shows a node's output in its 2D view on a double-click ([graph
view](https://experienceleague.adobe.com/en/docs/substance-3d-designer/using/workspace/graph-view/the-graph-view)),
and Nuke connects its viewer to the selected node on a number key ([viewers](https://learn.foundry.com/nuke/15.2/content/getting_started/using_interface/viewers.html)).
A double-click here stays with rename and with entering a compound. Preview nodes stay, for a picture
that belongs on the canvas.

**A pane can fill the window.** Shift+Space gives the pane under the pointer the whole window, and
Shift+Space or Esc returns it. The dock keeps its shape and the document records nothing. Refused: Space
alone, which presses the focused button; the viewer above the graph, refused before, as it halves the
graph's height.

**A node at rest is its name, its ports, its values and a quiet footer.** Eye, keep and inspect appear
while the pointer is over it or it is selected; running up to it stays in its menu. A mark stays only where
it says something: the result is kept, the node is shown, it is off. A running node draws a thin line under
its name.

**The footer keeps every figure and loses its weight.** Time, memory, a preview's facts and a failure's
reason stay where they are, so no card changes height. The dark band goes, and a good run's time is muted
ink. Color is left for a failure and a ghost.

**A preview's picture runs edge to edge.** Its input sits on the title row, and Display comes over the
picture under the pointer. While the thumbnail is made it says so.

**One bar on top.** Menus at the left, the document's name in the middle, and at the right the run
controls and memory. A graph pane keeps its zoom and, in a compound, its breadcrumbs.

**The status bar goes.** A message becomes a glass note at the window's lower left. An error stays until
closed, and others leave by themselves. A running job shows beside Run, so neither hides the other. The
gesture hints live in the keyboard sheet.

**Lime marks the selection, the focus, a checked box and the one main action.** Links, arrows and a pressed
toggle take the text ink, and a slider's fill is neutral.

**Preferences and the keyboard page are sheets** over the blurred window, closed by Esc or a press
outside. A sheet is solid, as the modal is today: it is read, not looked through.

**An empty document starts something**: Open Image, which adds the loader for that file and shows it, Open
Project, Add a Node, and the recent projects.

## What it reopens

Three recorded decisions change, and their entries in `crates/darkroom/AGENTS.md` and the doc comments
change with them:

| Today | Proposed | Why |
|---|---|---|
| A pill has no blur, as five cost 0.72 ms of a 1.76 ms frame | Glass, at most three in the default window | By the same figures about 0.14 ms each, so near 0.43 ms. An estimate: step 1 measures it, and over 0.5 ms the pills stay solid |
| A viewer shows Preview nodes | Any node | Looking should not edit the graph |
| Preferences and Keyboard are dock tabs | Sheets | Neither is worked in beside a graph |

The drawings also use a node fill one step darker, `#2b2b2b` for `#383838`, and rounder corners: 10 px
for a card, 14 for a popup. The fill is a role of ayu-graphite, so it changes there first. The corners are
the editor's own scale.

## The code

**The editor's state gains a field**, not saved:

```rust
// The window: which sheet is open.
sheet: Option<Sheet>,      // enum Sheet { Preferences, Keyboard }
```

```
MainWindow
├─ TopBar          new: menus, name, run controls, memory
├─ DockPanes       the graph, viewer and inspector panes, or the filled one alone
├─ Notes           new: reads StatusLog
└─ Sheet           Preferences or Keyboard, over the scrim
```

- **New files:** `main_window/{top_bar,notes,sheet}.rs`, and `graph_ui/start.rs` in place of `empty_hint.rs`.
- **Deleted:** `status_bar/`, two variants of `PaneKind`, and the run controls in `pane_header/`.
- **Each part stays a plain function or a struct with a `show`.** No new trait, macro or type parameter.

## Order of work

Each step leaves the gate green and the editor whole.

8. The sheets, then the start screen.
9. The lasting decisions move into `crates/darkroom/AGENTS.md`, and this file goes.


## Decided

- **The viewer shows any node, as a trial.** Refused: adding a Preview node on a press, which makes
  looking an edit with an undo step.
- **The footer stays on every node.** Refused: its figures in the inspector alone.
- **The status bar goes**, and with it the node and selection counts.
- **The floating bars turn to glass if step 1 measures them under 0.5 ms**, else they stay solid and only
  merge.

## Decisions

- **A port added from the table takes any type**, named "input", "output" or "event" with the next free
  number, till one is picked. A wire dropped on a boundary node stays the way that takes the type along.
- **The pointer and the arrow keys move one mark in the palette**, so the description below always belongs
  to the row Enter picks. The pointer takes it only by moving, not when a scroll brings a row under it.
- **A category has no key of its own**: typing its name lists its rows, as the search reads categories.
- **The bars are glass.** Measured at 0.15 ms a bar while panning, so 0.45 ms for three
  (`docs/research/2026-12-31-glass-bars.md`), under the 0.5 ms agreed.
- **A value's box is a well on the surround color**, one look whether or not the pointer is over its
  node, so the second, revealed look is gone.
- **The darker node and the neutral link are ayu-graphite's roles**, changed in its generator and
  copied here. That repository's edit waits, uncommitted, for its owner.

- **A good run leaves no note.** With Run on Change one lands at every step of a slider, and its nodes
  show what they did. A failure is always told; a missing input, or nothing to run, only of a run a
  person asked for, so the engine's run summary now says who asked.
- **A warning leaves after ten seconds, and the pointer over a note holds it.** At most three notes
  show, the latest.
- **Only a compound's pane keeps a band on top.** The zoom stands at each pane's lower right with Zoom
  to Fit beside it, as the drawing has it, and the main graph's name is its tab alone.
- **Under 960 px the run chips lose their words and the memory leaves**, so the document's name keeps
  its room.

- **A control keeps its place while hidden**, so nothing on a node moves under the pointer. The two that
  can stand as marks, off and kept, end the row, with inspect before them.
- **The kind mark leaves the node and stays in the inspector.** The compound mark stays on an instance,
  as a press on it opens the compound.
- **A preview's trigger hangs on its footer row**, as its input took the title row where a sink's
  trigger hangs.
- **A picture on a preview is shown whole**, its area 3:2, so a camera's frame fills it and another shape
  stands on the canvas's ground. Refused: a crop to fill.
- **Display over the picture is the value's own box, not glass**, so a graph of previews adds no blur.
- **A run that reports no steps shows an empty line** and its spinner. Refused: a moving line, which
  repaints every frame to say what the spinner says.
- **The eye stands before the cache mark**, which more nodes show at rest, so that one keeps the corner.
- **Looking runs the node in Manual too**, alone with what it takes, as a person asked for it. In On
  Change it is one more thing the refresh keeps up to date.
- **A viewed node keeps its own stretch, in the document's view state.** A preview node's is its Display
  input. Refused: one switch for every viewer, refused before, as it stretches a JPEG with the FITS beside it.
- **A viewed node's picture lives while a viewer shows it**, and a viewer opened again computes it anew.
  A preview node keeps its own, as its card shows it.
- **The viewer's bar keeps the node's name whole**: the size and format join it from 640 px, and stand in
  its tooltip under that. The zoom itself goes to 100 % on a press, and the backdrops are a list.
- **The pixel under the pointer reads in the upper left corner**, where it covers neither the bar nor
  moves it.
- **Only a graph and a viewer fill the window**, and a press elsewhere fills it with the focused pane.
  What brings another tab into view gives it back, and a compound entered from a filled graph takes its
  place.
- **The info status goes**, as "Cached" reads in muted ink like a good run's time.

## Changed

- **The inspector keeps its status chip and a caption over its ports.** The drawing had a bare time, but a
  chip also says why a node did not run.
- **Removing a port is a bin and clearing its default a cross**, as one cross for both in one row would
  be pressed for the other.
- **The palette's marked row keeps its faint wash and its type dots**, where the drawing put a solid lime
  row that said Enter in their place: the types matter most on the row about to be picked.
- **The filled pane is the document's unsaved view state, not the window's.** Commands, the preview store
  and the driver ask the document what is on screen, and a second answer in the window would let Delete
  act on a graph the filled pane hides.
- **Any node in the viewer: a hidden view tap in place of the engine's `SetShown` and `Output`.** The
  compile of a run wires a hidden preview to the output shown, so the engine is untouched, and a compound
  and a node inside one are shown by the same means.

Left out, each its own work: node groups, arranging a graph by itself, dropping a file on the canvas.
