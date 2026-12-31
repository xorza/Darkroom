//! [`NodePalette`]: everything one new-node popup lists, and the rows and columns it records.

use std::iter;
use std::ops::Range;

use glam::Vec2;
use palantir::{
    Block, Chrome, Configure, Corners, FontWeight, MenuSeparator, Panel, PointerEvent, PointerWake,
    Response, RgbaF32, Scroll, Sense, SizeSpec, Sizing, Spacing, Text, TextEdit, TextStyle,
    TextWrap, VAlign, WidgetId, WidgetsTheme, fmt,
};
use scenarium::{
    Boundary, CompoundDecl, CompoundId, DataType, Func, GraphId, Library, Node, NodeId, Ports,
    SPECIAL_NODES, SpecialNode, Wiring,
};

use crate::core::document::Document;
use crate::core::edit::bring_in::{BroughtIn, CarriedFrom, Entered};
use crate::core::edit::graph_intent::GraphIntent;
use crate::core::shared_library::{LibraryEntry, SharedLibrary};
use crate::gui::frame::canvas_action::{CanvasAction, PaletteAction};
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::palette;
use crate::gui::pane::graph_ui::palette::Search;
use crate::gui::pane::graph_ui::palette::landing::{DroppedEnd, Landing};
use crate::gui::pane::graph_ui::palette::palette_rows::{
    Listed, Listing, PaletteRow, PaletteSources,
};
use crate::gui::theme::Theme;
use crate::gui::theme::color;
use crate::gui::ui_action::{Ui, UiAction};
use crate::gui::widgets::support;

/// One row of a category's palette list: a library `Func`, a built-in special node, or one of the
/// document's compounds. One type lets every source sort into one list.
#[derive(Clone, Copy, Debug)]
pub(super) enum PaletteEntry<'a> {
    Func(&'a Func),
    Special(SpecialNode),
    /// Whether a node places it: an unused one is marked, as the library list marks it.
    Compound {
        id: CompoundId,
        compound: &'a CompoundDecl,
        used: bool,
    },
    Library {
        entry: &'a LibraryEntry,
        shared: &'a SharedLibrary,
    },
    /// Another `Inputs` node, listed in a compound's pane alone.
    Inputs,
}

const COMPOUNDS: &str = "Compounds";
const LIBRARY: &str = "Library";
const INTERFACE: &str = "Interface";
static NO_PORTS: Ports = Ports {
    inputs: Vec::new(),
    outputs: Vec::new(),
};

impl<'a> PaletteEntry<'a> {
    /// Borrowed from the palette's sources rather than `self`, so a name outlives the row.
    pub(super) fn name(self) -> &'a str {
        match self {
            PaletteEntry::Func(f) => f.name(),
            PaletteEntry::Special(s) => s.func().name(),
            PaletteEntry::Compound { compound, .. } => &compound.name,
            PaletteEntry::Library { entry, .. } => &entry.name,
            PaletteEntry::Inputs => "Inputs",
        }
    }

    pub(super) fn category(self) -> &'a str {
        match self {
            PaletteEntry::Func(f) => f.category(),
            PaletteEntry::Special(s) => s.func().category(),
            PaletteEntry::Compound { .. } => COMPOUNDS,
            PaletteEntry::Library { .. } => LIBRARY,
            PaletteEntry::Inputs => INTERFACE,
        }
    }

    pub(super) fn description(self) -> Option<&'a str> {
        match self {
            PaletteEntry::Func(f) => f.description(),
            PaletteEntry::Special(s) => s.func().description(),
            PaletteEntry::Compound { compound, .. } => compound.description.as_deref(),
            PaletteEntry::Library { entry, shared } => {
                library_decl(entry, shared).description.as_deref()
            }
            PaletteEntry::Inputs => Some("The compound's inputs, read again where they are used."),
        }
    }

    /// What the row says beside the name: that no node places a compound, and the file of a library
    /// entry, which tells it from an entry of another file under the same id.
    pub(super) fn note(self) -> Option<&'a str> {
        match self {
            PaletteEntry::Compound { used: false, .. } => Some("unused"),
            PaletteEntry::Library { entry, shared } => shared
                .path(entry)
                .file_name()
                .and_then(|name| name.to_str()),
            PaletteEntry::Func(_)
            | PaletteEntry::Special(_)
            | PaletteEntry::Compound { .. }
            | PaletteEntry::Inputs => None,
        }
    }

    pub(super) fn ports(self) -> &'a Ports {
        match self {
            PaletteEntry::Func(f) => f.ports(),
            PaletteEntry::Special(s) => s.func().ports(),
            PaletteEntry::Compound { compound, .. } => compound.interface.ports(),
            PaletteEntry::Library { entry, shared } => {
                library_decl(entry, shared).interface.ports()
            }
            PaletteEntry::Inputs => &NO_PORTS,
        }
    }

    /// What a pick of this row adds to `document`: the node, and for a library entry the
    /// definitions it copies in first. A special node's `Func` is hardcoded rather than
    /// library-registered, so its node comes from the [`SpecialNode`].
    fn placed(self, document: &Document, library: &Library) -> Placed {
        let alone = |node| Placed {
            brought: BroughtIn::default(),
            node,
        };
        match self {
            PaletteEntry::Func(f) => alone(f.into()),
            PaletteEntry::Special(s) => alone(s.into()),
            PaletteEntry::Compound { id, .. } => alone(Node::instance(id)),
            PaletteEntry::Inputs => alone(Node::from(Boundary::Inputs)),
            PaletteEntry::Library { entry, shared } => {
                let entered = Entered::parse(
                    shared.carried(entry),
                    CarriedFrom::Library,
                    library,
                    shared.manifest(entry),
                );
                let brought = entered.bring_into(document, [entry.id]);
                let node = Node::instance(brought.id(entry.id));
                Placed { brought, node }
            }
        }
    }

    pub(super) const fn row(self) -> PaletteRow {
        match self {
            PaletteEntry::Func(f) => PaletteRow::Func(f.id()),
            PaletteEntry::Special(s) => PaletteRow::Special(s),
            PaletteEntry::Compound { id, used, .. } => PaletteRow::Compound { id, used },
            PaletteEntry::Library { entry, .. } => PaletteRow::Library {
                id: entry.id,
                digest: entry.digest,
            },
            PaletteEntry::Inputs => PaletteRow::Inputs,
        }
    }
}

fn library_decl<'a>(entry: &LibraryEntry, shared: &'a SharedLibrary) -> &'a CompoundDecl {
    let compound = shared.graphs(entry).compound(entry.id);
    compound
        .expect("an entry names a compound of its file")
        .decl
}

#[derive(Debug)]
struct Placed {
    brought: BroughtIn,
    node: Node,
}

/// What a palette pick raises, in order: the definitions it copies in, the node it adds, and the
/// dropped wire laid onto the port its row names.
#[derive(Debug)]
pub(super) struct PalettePick {
    pub(super) brought: BroughtIn,
    pub(super) add: GraphIntent,
    pub(super) wire: Option<GraphIntent>,
}

/// Everything one palette open lists, plus where a pick lands and how the frame lays it out, built
/// once per body so the helpers take one borrow.
#[derive(Debug)]
pub(super) struct NodePalette<'a> {
    pub(super) graph_ctx: GraphCtx<'a>,
    pub(super) pos: Vec2,
    /// Opened to pick a node that replaces another: library folder entries and an `Inputs` node
    /// are not listed.
    pub(super) replacing: bool,
    pub(super) dropped: Option<DroppedEnd<'a>>,
}

impl<'a> NodePalette<'a> {
    const fn sources(&self) -> PaletteSources<'a> {
        PaletteSources {
            library: self.graph_ctx.library(),
            graphs: &self.graph_ctx.document().graphs,
            shared: self.graph_ctx.shared(),
        }
    }

    /// Every row the palette can list, in no particular order: the library's funcs, the
    /// built-in specials, the document's compounds, and unless it replaces a node the library
    /// folder's and, in a compound's pane, an `Inputs` node.
    pub(super) fn entries(&self) -> impl Iterator<Item = PaletteEntry<'a>> {
        let sources = self.sources();
        let replacing = self.replacing;
        let inputs = (!replacing && matches!(self.graph_ctx.graph(), GraphId::Compound(_)))
            .then_some(PaletteEntry::Inputs);
        sources
            .library
            .iter()
            .map(PaletteEntry::Func)
            .chain(SPECIAL_NODES.iter().copied().map(PaletteEntry::Special))
            .chain(
                sources
                    .graphs
                    .compounds()
                    .map(move |(id, compound)| PaletteEntry::Compound {
                        id,
                        compound: compound.decl,
                        used: sources.graphs.uses(id).next().is_some(),
                    }),
            )
            .chain(
                sources
                    .shared
                    .entries()
                    .iter()
                    .filter(move |_| !replacing)
                    .map(move |entry| PaletteEntry::Library {
                        entry,
                        shared: sources.shared,
                    }),
            )
            .chain(inputs)
    }
}

impl NodePalette<'_> {
    /// Fill the rows of `search` with those its query matches in the category picked.
    pub(super) fn filter(&self, search: &mut Search) {
        search.rows.refilter(
            self.sources(),
            self.entries(),
            &search.folded,
            search.category.as_deref(),
            self.dropped,
        );
        search.at = self.graph_ctx.read_at();
    }

    /// The name of the category `search` lists at `idx`; `None` where it is gone.
    pub(super) fn category(&self, search: &Search, idx: usize) -> Option<String> {
        let row = search.rows.categories().get(idx)?;
        Some(row.entry(self.sources())?.category().to_owned())
    }

    /// Records the search field, the categories beside the rows `search` matches, and the focused
    /// row's description.
    pub(super) fn body(&self, ui: &mut Ui, search: &Search) {
        let graph = self.graph_ctx.graph();
        let theme = self.graph_ctx.theme();
        let palette = move |action| UiAction::Canvas {
            graph,
            action: CanvasAction::Palette(action),
        };
        self.search_row(ui, search);
        MenuSeparator::new().show(ui);
        // The search field holds the focus and its scope takes the arrow keys.
        ui.on_keys(move |press| palette(PaletteAction::Key(press.key)));
        ui.on_pointer(PointerWake::MOVE, move |event| {
            let PointerEvent::Moved(at) = event else {
                unreachable!("a wake for moves alone brings {event:?}");
            };
            palette(PaletteAction::Pointer(at))
        });
        if search.rows.len() == 0 {
            Panel::vstack()
                .id_salt("empty")
                .size(SizeSpec::FILL)
                .show(ui, |ui| no_match(ui, theme, &search.text, self.dropped));
            return;
        }
        Panel::hstack()
            .id_salt("lists")
            .size(SizeSpec::FILL)
            .gap(theme.space.sm)
            .show(ui, |ui| {
                self.category_list(ui, search);
                self.results(ui, search);
            });
        MenuSeparator::new().id_salt("foot").show(ui);
        self.description(ui, search);
    }

    /// The field on the lists' left edge, and what the keys do at the right.
    fn search_row(&self, ui: &mut Ui, search: &Search) {
        let graph = self.graph_ctx.graph();
        let theme = self.graph_ctx.theme();
        let palette = move |action| UiAction::Canvas {
            graph,
            action: CanvasAction::Palette(action),
        };
        Panel::hstack()
            .id(palette::search_row_wid())
            .size(SizeSpec::FILL_W)
            .padding((theme.space.sm, theme.space.xs))
            .gap(theme.space.md)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                TextEdit::new(search.text.as_str())
                    .id(palette::search_field_wid())
                    .autofocus(true)
                    // The field filters the palette rather than editing a value, so Esc closes
                    // the whole popup instead of blurring it.
                    .escape_falls_through(true)
                    .placeholder("Find a node")
                    .style(&theme.flat_text_edit)
                    .size((Sizing::fill(1.0), Sizing::HUG))
                    .show(ui)
                    .on_change(ui, move |query| palette(PaletteAction::Search(query)))
                    .on_end(ui, move |end| palette(PaletteAction::End(end)));
                let hint = if search.rows.len() == 0 {
                    "esc close"
                } else if self.replacing {
                    "\u{21b5} replace \u{b7} \u{2191}\u{2193} move"
                } else {
                    "\u{21b5} add \u{b7} \u{2191}\u{2193} move"
                };
                let style = support::muted_text(ui, theme, theme.font.caption);
                Text::new(hint).style(&style).show(ui);
            });
    }

    /// The categories the query matched, under All.
    fn category_list(&self, ui: &mut Ui, search: &Search) {
        let graph = self.graph_ctx.graph();
        let theme = self.graph_ctx.theme();
        let sources = self.sources();
        let picked = (search.rows.listing() == Listing::OneCategory)
            .then_some(search.category.as_deref())
            .flatten();
        let named = search
            .rows
            .categories()
            .iter()
            .enumerate()
            .filter_map(|(idx, row)| Some((Some(idx), row.entry(sources)?.category())));
        Scroll::vertical()
            .id_salt("categories")
            .size((CATEGORIES_WIDTH, Sizing::fill(1.0)))
            .show(ui, |ui| {
                Panel::vstack()
                    .id_salt("rows")
                    .size(SizeSpec::FILL_W)
                    .show(ui, |ui| {
                        for (idx, name) in iter::once((None, "All")).chain(named) {
                            let on = picked == idx.map(|_| name);
                            category_row(ui, theme, idx, name, on).on_click(ui, move |_| {
                                UiAction::Canvas {
                                    graph,
                                    action: CanvasAction::Palette(PaletteAction::Category(idx)),
                                }
                            });
                        }
                    });
            });
    }

    fn results(&self, ui: &mut Ui, search: &Search) {
        let graph = self.graph_ctx.graph();
        let theme = self.graph_ctx.theme();
        let sources = self.sources();
        let results = Scroll::vertical()
            .id(palette::results_wid())
            .size(SizeSpec::FILL);
        results.show(ui, |ui| {
            Panel::vstack()
                .id_salt("new_node_rows")
                .size(SizeSpec::FILL_W)
                .show(ui, |ui| {
                    for (start, rows) in search.rows.runs() {
                        if search.rows.listing() == Listing::Grouped
                            && let Some(first) =
                                rows.iter().find_map(|listed| listed.row.entry(sources))
                        {
                            caption(ui, theme, first.category());
                        }
                        // Indexed before the lookup, so a row's index stays the one Enter reads
                        // back through `PaletteRows::get`.
                        let entries = rows.iter().enumerate().filter_map(|(offset, listed)| {
                            Some((start + offset, listed.row.entry(sources)?, listed.landing))
                        });
                        for (idx, entry, landing) in entries {
                            let row = Row {
                                graph_ctx: self.graph_ctx,
                                entry,
                                landing: landing.zip(self.dropped).map(|(landing, dropped)| {
                                    dropped.landing_name(entry.ports(), landing)
                                }),
                                idx,
                                focused: idx == search.focused,
                                query_lc: &search.folded,
                                categorized: search.rows.listing() == Listing::Ranked,
                            };
                            row.show(ui)
                                .on_click(ui, move |_| UiAction::Canvas {
                                    graph,
                                    action: CanvasAction::Palette(PaletteAction::Pick(idx)),
                                })
                                .closes_overlay(ui);
                        }
                    }
                });
        });
    }

    /// The focused row's whole description, in a strip of one height, so the rows stay put as the
    /// focus moves; a longer one scrolls.
    fn description(&self, ui: &mut Ui, search: &Search) {
        let theme = self.graph_ctx.theme();
        let style = support::sized_text(ui, theme.font.caption);
        let height = style.block_height(DESCRIPTION_LINES);
        let focused = search.rows.get(search.focused);
        let text = focused
            .and_then(|listed| listed.row.entry(self.sources()))
            .and_then(PaletteEntry::description);
        Scroll::vertical()
            .id(palette::description_wid())
            .size((Sizing::fill(1.0), height))
            .margin((theme.space.sm, theme.space.xs))
            .show(ui, |ui| {
                if let Some(text) = text {
                    Text::new(text)
                        .style(&style)
                        .text_wrap(TextWrap::Wrap)
                        .size(SizeSpec::FILL_W)
                        .show(ui);
                }
            });
    }

    /// What a pick of `listed` raises; `None` where its entry is gone.
    pub(super) fn pick(&self, listed: Listed) -> Option<PalettePick> {
        let entry = listed.row.entry(self.sources())?;
        Some(self.add(entry, listed.landing))
    }

    /// What a pick of `entry` raises: the definitions a library entry copies in, then the
    /// `AddNode` with the entry's port defaults, then the dropped wire onto `landing`. A wire
    /// whose source an undo took since the drop is laid nowhere.
    pub(super) fn add(&self, entry: PaletteEntry<'_>, landing: Option<Landing>) -> PalettePick {
        let node_id = NodeId::unique();
        let Placed { brought, node } =
            entry.placed(self.graph_ctx.document(), self.graph_ctx.library());
        PalettePick {
            brought,
            add: GraphIntent::AddNode {
                pos: self.pos,
                node_id,
                node,
                bindings: Wiring::defaults(node_id, entry.ports()),
            },
            wire: landing
                .zip(self.dropped)
                .map(|(landing, dropped)| dropped.wire(node_id, landing)),
        }
    }
}

/// Room for the longest built-in category.
const CATEGORIES_WIDTH: f32 = 140.0;

/// The longest built-in description, 353 characters, takes this many lines at the palette's width.
const DESCRIPTION_LINES: usize = 4;

/// One row of the list: the name with the matched part in the accent ink, and at the right its
/// note, its category while a query ranks them all, and the types it takes and gives. The name is
/// its own text, which a text locator names the row by.
#[derive(Debug)]
struct Row<'a> {
    graph_ctx: GraphCtx<'a>,
    entry: PaletteEntry<'a>,
    /// The name of the port of the new node a dropped wire lands on.
    landing: Option<&'a str>,
    idx: usize,
    focused: bool,
    query_lc: &'a str,
    categorized: bool,
}

impl Row<'_> {
    fn show(self, ui: &mut Ui) -> Response {
        let theme = self.graph_ctx.theme();
        let mut chrome = Chrome {
            corners: Corners::all(theme.radius.control),
            ..Chrome::default()
        };
        if self.focused {
            chrome.paint.fill = focus_fill(theme).into();
        }
        // On a lit row the secondary text takes the full ink, as VS Code's quick pick gives its
        // focused row's description `list.activeSelectionForeground`: the muted ink falls under
        // 4.5:1 on any fill above the panel's.
        let secondary = if self.focused {
            support::sized_text(ui, theme.font.caption)
        } else {
            support::muted_text(ui, theme, theme.font.caption)
        };
        let category = self.categorized.then(|| self.entry.category());
        Panel::hstack()
            .id(row_wid(self.idx))
            .size(SizeSpec::FILL_W)
            .child_align(VAlign::Stretch)
            .sense(Sense::CLICK)
            .chrome(chrome)
            .show(ui, |ui| {
                let bar = if self.focused {
                    theme.colors.accent
                } else {
                    RgbaF32::TRANSPARENT
                };
                Block::new()
                    .id_salt("focus_bar")
                    .size((theme.stroke.line, Sizing::HUG))
                    .chrome(Chrome::new(bar))
                    .show(ui);
                Panel::hstack()
                    .id_salt("line")
                    .size(SizeSpec::FILL_W)
                    .padding(Spacing::new(
                        theme.space.sm - theme.stroke.line,
                        theme.space.xs,
                        theme.space.sm,
                        theme.space.xs,
                    ))
                    .gap(theme.space.sm)
                    .child_align(VAlign::Center)
                    .show(ui, |ui| {
                        Panel::hstack()
                            .id_salt("title")
                            .size(SizeSpec::HUG)
                            .show(ui, |ui| {
                                name(ui, theme, self.entry.name(), self.query_lc, self.focused);
                                if let Some(port) = self.landing {
                                    let style = support::body_text(ui, theme);
                                    Text::new(fmt!(ui, " \u{25b8} {port}"))
                                        .id_salt("landing")
                                        .style(&style)
                                        .show(ui);
                                }
                            });
                        support::hspacer(ui, "spacer");
                        for (salt, text) in [("note", self.entry.note()), ("category", category)] {
                            if let Some(text) = text {
                                Text::new(text).id_salt(salt).style(&secondary).show(ui);
                            }
                        }
                        types(ui, self.graph_ctx, self.entry.ports());
                    });
            })
            .response
    }
}

/// The types a node of `ports` takes, a dash, and those it gives: a dot for each distinct hue of a
/// side, in declared order, as its ports paint it.
fn types(ui: &mut Ui, graph_ctx: GraphCtx<'_>, ports: &Ports) {
    let theme = graph_ctx.theme();
    let taken = ports.inputs.iter().map(|input| input.data_type);
    let given = ports.outputs.iter().map(|output| output.data_type);
    if ports.inputs.is_empty() && ports.outputs.is_empty() {
        return;
    }
    Panel::hstack()
        .id_salt("types")
        .size(SizeSpec::HUG)
        .gap(theme.space.xs)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            dots(ui, graph_ctx, "taken", taken);
            // Drawn rather than written, so the row's text stays its name.
            Block::new()
                .id_salt("dash")
                .size((theme.icon.dot, theme.stroke.hairline))
                .chrome(Chrome::new(theme.ink.muted))
                .show(ui);
            dots(ui, graph_ctx, "given", given);
        });
}

fn dots(
    ui: &mut Ui,
    graph_ctx: GraphCtx<'_>,
    side: &'static str,
    types: impl Iterator<Item = DataType> + Clone,
) {
    let theme = graph_ctx.theme();
    let hues = types.map(|data_type| graph_ctx.port_color(data_type));
    // The hues are the theme's few, so a scan of the ports before finds one shown already.
    for (idx, hue) in hues.clone().enumerate() {
        if !hues.clone().take(idx).any(|shown| shown == hue) {
            Block::new()
                .id_salt((side, idx))
                .size(theme.icon.dot)
                .chrome(Chrome::rounded(hue, theme.icon.dot * 0.5))
                .show(ui);
        }
    }
}

/// A category at the palette's left, filled while its rows are the ones listed.
fn category_row(ui: &mut Ui, theme: &Theme, idx: Option<usize>, name: &str, on: bool) -> Response {
    let wid = category_wid(idx);
    let lit = ui.response_for(wid).is_hovered() || on;
    let mut chrome = if lit {
        let item = &ui.theme_part::<WidgetsTheme>().menu.item;
        item.unselected.hovered.chrome.clone()
    } else {
        Chrome::default()
    };
    chrome.corners = Corners::all(theme.radius.control);
    let style = if lit {
        support::body_text(ui, theme)
    } else {
        support::muted_text(ui, theme, theme.font.body)
    };
    Panel::hstack()
        .id(wid)
        .size(SizeSpec::FILL_W)
        .padding((theme.space.sm, theme.space.xs))
        .sense(Sense::CLICK)
        .chrome(chrome)
        .show(ui, |ui| {
            Text::new(name)
                .style(&style)
                .text_wrap(TextWrap::Ellipsis)
                .size(SizeSpec::FILL_W)
                .show(ui);
        })
        .response
}

pub(super) fn category_wid(idx: Option<usize>) -> WidgetId {
    WidgetId::from_hash(("darkroom.palette.category", idx))
}

/// The focused row's fill: a soft wash of the selection's hue over the popup, with an accent bar
/// on its left edge where the tint is faint.
pub(super) fn focus_fill(theme: &Theme) -> RgbaF32 {
    color::wash(theme.colors.accent, theme.tint.soft, theme.card.fill)
}

pub(super) fn row_wid(idx: usize) -> WidgetId {
    WidgetId::from_hash(("darkroom.palette.row", idx))
}

/// `text` with the first stretch that matches `query_lc` in semibold, in the accent ink on a
/// resting row and the body ink on a `lit` one, where the accent falls under 4.5:1. A name whose
/// fold changes its length draws plain.
fn name(ui: &mut Ui, theme: &Theme, text: &str, query_lc: &str, lit: bool) {
    let plain = support::body_text(ui, theme);
    let matched = TextStyle {
        weight: FontWeight::SEMI_BOLD,
        color: if lit {
            plain.color
        } else {
            theme.colors.accent
        },
        ..plain
    };
    let span = match_span(text, query_lc);
    Panel::hstack()
        .id_salt("name")
        .size(SizeSpec::HUG)
        .show(ui, |ui| match span {
            Some(span) => {
                for (part, style) in [
                    (&text[..span.start], &plain),
                    (&text[span.clone()], &matched),
                    (&text[span.end..], &plain),
                ] {
                    if !part.is_empty() {
                        Text::new(part).style(style).show(ui);
                    }
                }
            }
            None => {
                Text::new(text).style(&plain).show(ui);
            }
        });
}

/// The byte range of `name` that the folded `query_lc` matches first, when folding keeps the
/// name's length, as it does for every ASCII name.
fn match_span(name: &str, query_lc: &str) -> Option<Range<usize>> {
    if query_lc.is_empty() || !name.is_ascii() || !query_lc.is_ascii() {
        return None;
    }
    let start = name
        .as_bytes()
        .windows(query_lc.len())
        .position(|window| window.eq_ignore_ascii_case(query_lc.as_bytes()))?;
    Some(start..start + query_lc.len())
}

fn caption(ui: &mut Ui, theme: &Theme, category: &str) {
    let style = support::caption_text(ui, theme);
    Text::new(category)
        .style(&style)
        .margin(Spacing::new(
            theme.space.sm,
            theme.space.sm,
            0.0,
            theme.space.xs,
        ))
        .show(ui);
}

/// Why the palette lists no row: `query` matches none, or with no query, the `dropped` wire fits
/// none.
fn no_match(ui: &mut Ui, theme: &Theme, query: &str, dropped: Option<DroppedEnd<'_>>) {
    let body = support::body_text(ui, theme);
    let hint = support::muted_text(ui, theme, theme.font.caption);
    Panel::vstack()
        .id_salt("no_match")
        .size(SizeSpec::FILL_W)
        .padding(theme.space.sm)
        .gap(theme.space.xs)
        .show(ui, |ui| {
            if query.is_empty() && dropped.is_some() {
                Text::new("No function takes this wire.")
                    .style(&body)
                    .show(ui);
                return;
            }
            Text::new(fmt!(ui, "No function matches \u{201c}{query}\u{201d}."))
                .style(&body)
                .show(ui);
            Text::new("Try another word.").style(&hint).show(ui);
        });
}
