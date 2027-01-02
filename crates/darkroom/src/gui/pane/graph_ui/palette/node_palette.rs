//! [`NodePalette`]: everything one new-node popup lists, and the rows and columns it records.

use std::iter;
use std::ops::Range;

use glam::Vec2;
use palantir::widget::Recorder;
use palantir::{
    Block, Chrome, Configure, Corners, FontWeight, MenuSeparator, Panel, PointerEvent, PointerWake,
    Response, RgbaF32, Scroll, Sizing, Spacing, Text, TextEdit, TextStyle, TextWrap, VAlign,
    WidgetId, WidgetsTheme, fmt,
};
use scenarium::{DataType, GraphId, NodeId, PortId, Ports, SPECIAL_NODES, Wiring};

use crate::core::edit::graph_intent::GraphIntent;
use crate::core::edit::plan::Plan;
use crate::gui::frame::canvas_action::PaletteAction;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::palette;
use crate::gui::pane::graph_ui::palette::Search;
use crate::gui::pane::graph_ui::palette::dropped_end::DroppedEnd;
use crate::gui::pane::graph_ui::palette::palette_row::{
    PaletteEntry, PaletteRow, PaletteSources, Placed,
};
use crate::gui::pane::graph_ui::palette::palette_rows::Listing;
use crate::gui::theme::Theme;
use crate::gui::theme::color;
use crate::gui::widgets::support;

type Ui = palantir::Ui<PaletteAction>;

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
            library: self.graph_ctx.app.library,
            graphs: &self.graph_ctx.document().graphs,
            shared: self.graph_ctx.app.shared,
        }
    }

    /// Every row the palette offers, in no particular order: the library's funcs, the
    /// built-in specials, the document's compounds, and unless it replaces a node the library
    /// folder's and, in a compound's pane, an `Inputs` node.
    pub(super) fn offered(&self) -> impl Iterator<Item = PaletteRow> {
        let sources = self.sources();
        let replacing = self.replacing;
        let funcs = sources
            .library
            .iter()
            .map(|func| PaletteRow::Func(func.id()));
        let specials = SPECIAL_NODES.iter().copied().map(PaletteRow::Special);
        let graphs = sources.graphs;
        let compounds = graphs.compounds().map(|(id, _)| PaletteRow::Compound {
            id,
            used: graphs.uses(id).next().is_some(),
        });
        let listed = sources.shared.entries().iter().filter(move |_| !replacing);
        let library = listed.map(|entry| PaletteRow::Library {
            id: entry.id,
            digest: entry.digest,
        });
        let inputs = (!replacing && matches!(self.graph_ctx.graph(), GraphId::Compound(_)))
            .then_some(PaletteRow::Inputs);
        funcs
            .chain(specials)
            .chain(compounds)
            .chain(library)
            .chain(inputs)
    }
}

impl<'a> NodePalette<'a> {
    /// Fill the rows of `search` with those its query matches in the category picked.
    pub(super) fn filter(&self, search: &mut Search) {
        search.rows.refilter(
            self.sources(),
            self.offered(),
            &search.folded,
            search.category.as_deref(),
            self.dropped,
        );
        search.at = self.graph_ctx.read_at();
    }

    /// The name of the category `search` lists at `idx`; `None` where it is gone.
    pub(super) fn category(&self, search: &Search, idx: usize) -> Option<String> {
        let row = search.rows.categories().get(idx)?;
        Some(row.entry(self.sources())?.category.to_owned())
    }

    /// Records the search field, the categories beside the rows `search` matches, and the focused
    /// row's description.
    pub(super) fn body(&self, ui: &mut Ui, search: &Search) {
        let theme = self.graph_ctx.app.theme;
        self.search_row(ui, search);
        MenuSeparator::new().show(ui);
        // The search field holds the focus and its scope takes the arrow keys.
        ui.on_keys(|press| PaletteAction::Key(press.key));
        ui.on_pointer(PointerWake::MOVE, |event| {
            let PointerEvent::Moved(at) = event else {
                unreachable!("a wake for moves alone brings {event:?}");
            };
            PaletteAction::Pointer(at)
        });
        if search.rows.len() == 0 {
            Panel::vstack()
                .size(Sizing::FILL)
                .show(ui, |ui| no_match(ui, theme, &search.text, self.dropped));
            return;
        }
        Panel::hstack()
            .size(Sizing::FILL)
            .gap(theme.space.sm)
            .show(ui, |ui| {
                self.category_list(ui, search);
                self.results(ui, search);
            });
        MenuSeparator::new().show(ui);
        self.description(ui, search);
    }

    /// The field on the lists' left edge, and what the keys do at the right.
    fn search_row(&self, ui: &mut Ui, search: &Search) {
        let theme = self.graph_ctx.app.theme;
        Panel::hstack()
            .id(palette::SEARCH_ROW_WID)
            .width(Sizing::FILL)
            .padding((theme.space.sm, theme.space.xs))
            .gap(theme.space.md)
            .child_align(VAlign::Center)
            .show(ui, |ui| {
                TextEdit::new(search.text.as_str())
                    .id(palette::SEARCH_FIELD_WID)
                    .autofocus(true)
                    // The field filters the palette rather than editing a value, so Esc closes
                    // the whole popup instead of blurring it.
                    .escape_falls_through(true)
                    .placeholder("Find a node")
                    .style(&theme.flat_text_edit)
                    .width(Sizing::fill(1.0))
                    .show(ui)
                    .on_change(ui, PaletteAction::Search)
                    .on_end(ui, PaletteAction::End);
                let hint = if search.rows.len() == 0 {
                    "esc close"
                } else if self.replacing {
                    "\u{21b5} replace \u{b7} \u{2191}\u{2193} move"
                } else {
                    "\u{21b5} add \u{b7} \u{2191}\u{2193} move"
                };
                Text::new(hint).style(&theme.text.small_muted).show(ui);
            });
    }

    /// The categories the query matched, under All.
    fn category_list(&self, ui: &mut Ui, search: &Search) {
        let theme = self.graph_ctx.app.theme;
        let sources = self.sources();
        let picked = (search.rows.listing() == Listing::OneCategory)
            .then_some(search.category.as_deref())
            .flatten();
        let named = search
            .rows
            .categories()
            .iter()
            .enumerate()
            .filter_map(|(idx, row)| Some((Some(idx), row.entry(sources)?.category)));
        Scroll::vertical()
            .size((CATEGORIES_WIDTH, Sizing::fill(1.0)))
            .show(ui, |ui| {
                Panel::vstack().width(Sizing::FILL).show(ui, |ui| {
                    for (idx, name) in iter::once((None, "All")).chain(named) {
                        let on = picked == idx.map(|_| name);
                        category_row(ui, theme, idx, name, on)
                            .on_click(ui, move |_| PaletteAction::Category(idx));
                    }
                });
            });
    }

    fn results(&self, ui: &mut Ui, search: &Search) {
        let theme = self.graph_ctx.app.theme;
        let sources = self.sources();
        let results = Scroll::vertical()
            .id(palette::RESULTS_WID)
            .size(Sizing::FILL);
        results.show(ui, |ui| {
            Panel::vstack().width(Sizing::FILL).show(ui, |ui| {
                for (start, rows) in search.rows.runs() {
                    if search.rows.listing() == Listing::Grouped
                        && let Some(first) =
                            rows.iter().find_map(|listed| listed.row.entry(sources))
                    {
                        caption(ui, theme, first.category);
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
                                dropped.landing_name(entry.ports, landing)
                            }),
                            idx,
                            focused: idx == search.focused,
                            query_lc: &search.folded,
                            categorized: search.rows.listing() == Listing::Ranked,
                        };
                        row.show(ui)
                            .on_click(ui, move |_| PaletteAction::Pick(idx))
                            .closes_overlay(ui);
                    }
                }
            });
        });
    }

    /// The focused row's whole description, in a strip of one height, so the rows stay put as the
    /// focus moves; a longer one scrolls.
    fn description(&self, ui: &mut Recorder, search: &Search) {
        let theme = self.graph_ctx.app.theme;
        let height = theme.text.small.block_height(DESCRIPTION_LINES);
        let focused = search.rows.get(search.focused);
        let text = focused
            .and_then(|listed| listed.row.entry(self.sources()))
            .and_then(|entry| entry.description);
        Scroll::vertical()
            .id(palette::DESCRIPTION_WID)
            .size((Sizing::fill(1.0), height))
            .margin((theme.space.sm, theme.space.xs))
            .show(ui, |ui| {
                if let Some(text) = text {
                    Text::new(text)
                        .style(&theme.text.small)
                        .text_wrap(TextWrap::Wrap)
                        .width(Sizing::FILL)
                        .show(ui);
                }
            });
    }

    /// What a pick of `row` puts in the document; `None` where what it lists is gone.
    pub(super) fn placed(&self, row: PaletteRow) -> Option<Placed<'a>> {
        row.placed(self.sources(), self.graph_ctx.document())
    }

    /// The plan that adds `placed`: the definitions it copies in, the `AddNode` with its ports'
    /// defaults, then the dropped wire onto `landing`. A wire whose source an undo took since the
    /// drop is laid nowhere.
    pub(super) fn add(&self, placed: Placed<'_>, landing: Option<PortId>) -> Plan {
        let Placed {
            brought,
            node,
            ports,
        } = placed;
        let node_id = NodeId::unique();
        let add = GraphIntent::AddNode {
            pos: self.pos,
            node_id,
            node,
            bindings: Wiring::defaults(node_id, ports),
        };
        let wire = landing
            .zip(self.dropped)
            .map(|(landing, dropped)| dropped.wire(node_id, landing));
        let mut plan = Plan::default();
        plan.bring(brought);
        plan.graph(self.graph_ctx.graph(), iter::once(add).chain(wire));
        plan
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
    fn show(self, ui: &mut Recorder) -> Response {
        let theme = self.graph_ctx.app.theme;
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
            theme.text.small
        } else {
            theme.text.small_muted
        };
        let category = self.categorized.then_some(self.entry.category);
        Panel::hstack()
            .id(row_wid(self.idx))
            .width(Sizing::FILL)
            .child_align(VAlign::Stretch)
            .chrome(chrome)
            .show(ui, |ui| {
                let bar = if self.focused {
                    theme.colors.accent
                } else {
                    RgbaF32::TRANSPARENT
                };
                Block::new()
                    .width(theme.stroke.line)
                    .chrome(Chrome::new(bar))
                    .show(ui);
                Panel::hstack()
                    .width(Sizing::FILL)
                    .padding(Spacing::new(
                        theme.space.sm - theme.stroke.line,
                        theme.space.xs,
                        theme.space.sm,
                        theme.space.xs,
                    ))
                    .gap(theme.space.sm)
                    .child_align(VAlign::Center)
                    .show(ui, |ui| {
                        Panel::hstack().show(ui, |ui| {
                            name(ui, theme, self.entry.name, self.query_lc, self.focused);
                            if let Some(port) = self.landing {
                                Text::new(fmt!(ui, " \u{25b8} {port}"))
                                    .style(&theme.text.body)
                                    .show(ui);
                            }
                        });
                        support::hspacer(ui);
                        for text in [self.entry.note, category].into_iter().flatten() {
                            Text::new(text).style(&secondary).show(ui);
                        }
                        types(ui, self.graph_ctx, self.entry.ports);
                    });
            })
    }
}

/// The types a node of `ports` takes, a dash, and those it gives: a dot for each distinct hue of a
/// side, in declared order, as its ports paint it.
fn types(ui: &mut Recorder, graph_ctx: GraphCtx<'_>, ports: &Ports) {
    let theme = graph_ctx.app.theme;
    let taken = ports.inputs.iter().map(|input| input.data_type);
    let given = ports.outputs.iter().map(|output| output.data_type);
    if ports.inputs.is_empty() && ports.outputs.is_empty() {
        return;
    }
    Panel::hstack()
        .gap(theme.space.xs)
        .child_align(VAlign::Center)
        .show(ui, |ui| {
            dots(ui, graph_ctx, "taken", taken);
            // Drawn rather than written, so the row's text stays its name.
            Block::new()
                .size((theme.icon.dot, theme.stroke.hairline))
                .chrome(Chrome::new(theme.ink.muted))
                .show(ui);
            dots(ui, graph_ctx, "given", given);
        });
}

fn dots(
    ui: &mut Recorder,
    graph_ctx: GraphCtx<'_>,
    side: &'static str,
    types: impl Iterator<Item = DataType> + Clone,
) {
    let theme = graph_ctx.app.theme;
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
fn category_row(
    ui: &mut Recorder,
    theme: &Theme,
    idx: Option<usize>,
    name: &str,
    on: bool,
) -> Response {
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
        theme.text.body
    } else {
        theme.text.body_muted
    };
    Panel::hstack()
        .id(wid)
        .width(Sizing::FILL)
        .padding((theme.space.sm, theme.space.xs))
        .chrome(chrome)
        .show(ui, |ui| {
            Text::new(name)
                .style(&style)
                .text_wrap(TextWrap::Ellipsis)
                .width(Sizing::FILL)
                .show(ui);
        })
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
fn name(ui: &mut Recorder, theme: &Theme, text: &str, query_lc: &str, lit: bool) {
    let plain = theme.text.body;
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
    Panel::hstack().show(ui, |ui| match span {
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

fn caption(ui: &mut Recorder, theme: &Theme, category: &str) {
    Text::new(category)
        .style(&theme.text.caption)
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
fn no_match(ui: &mut Recorder, theme: &Theme, query: &str, dropped: Option<DroppedEnd<'_>>) {
    let body = theme.text.body;
    let hint = theme.text.small_muted;
    Panel::vstack()
        .width(Sizing::FILL)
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
