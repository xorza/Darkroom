//! The path of names from the main graph down to a compound's pane.
//!
//! - **The path is the one a pane shows its graph through**, as Blender's node editor and ComfyUI's
//!   navigation bar show where a group was entered from: the main graph's pane reads Main, and a
//!   compound's pane shown through no instance names the main graph and the compound alone. Where
//!   the band runs short the pane's name gives way, cut with an ellipsis.
//! - **The count of uses shows once it passes one**: an edit here changes every one of them, and
//!   Grasshopper's users report "no visual sign of entanglement"
//!   ([forum](https://discourse.mcneel.com/t/cluster-disentangled-without-notice/57955)).

use palantir::{DockOperation, FontWeight, Text, TextStyle, TextWrap, Ui, WidgetId, fmt};
use scenarium::{CompoundId, GraphId, InstancePath};

use crate::core::document::Document;
use crate::core::document::tab_ref::TabRef;
use crate::core::shared_library::Listing;
use crate::gui::frame::stage::Stage;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::pane_header::MAIN;
use crate::gui::pane::graph_ui::pane_header::library_actions::{LibraryActions, listing};
use crate::gui::widgets::link::Link;
use crate::gui::widgets::support;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Crumb<'a> {
    pub(super) name: &'a str,
    pub(super) target: CrumbTarget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CrumbTarget {
    Main,
    /// The pane of an enclosing compound, through the instances down to it.
    Enter {
        compound: CompoundId,
        through: InstancePath,
    },
    Here,
}

/// Hands `visit` each name on the path down to `compound`'s pane, main graph first; the enclosing
/// graphs come from its side's `through`.
pub(super) fn for_each_crumb<'a>(
    document: &'a Document,
    compound: CompoundId,
    mut visit: impl FnMut(Crumb<'a>),
) {
    let graphs = &document.graphs;
    let name = |id: CompoundId| {
        graphs
            .compound(id)
            .expect("a path names the compounds it passes")
            .decl
            .name
            .as_str()
    };
    visit(Crumb {
        name: MAIN,
        target: CrumbTarget::Main,
    });
    if let Some(&through) = document.through(GraphId::Compound(compound)) {
        let ids = through.ids();
        for len in 1..ids.len() {
            let prefix = InstancePath::new(&ids[..len]);
            let GraphId::Compound(enclosing) = graphs
                .graph_at(prefix)
                .expect("a side's through names instances")
            else {
                unreachable!("a path past the main graph ends in a compound");
            };
            visit(Crumb {
                name: name(enclosing),
                target: CrumbTarget::Enter {
                    compound: enclosing,
                    through: prefix,
                },
            });
        }
    }
    visit(Crumb {
        name: name(compound),
        target: CrumbTarget::Here,
    });
}

/// The path down to `compound`'s pane, its count of uses and its standing against the library.
pub(super) fn show(
    ui: &mut Ui,
    stage: &mut Stage<'_, GraphCtx<'_>>,
    compound: CompoundId,
    library: &mut LibraryActions,
) {
    let (graph_ctx, out) = (stage.ctx, &mut *stage.out);
    let theme = graph_ctx.theme();
    let document = graph_ctx.document();
    let muted = support::muted_text(ui, theme, theme.font.body);
    let mut idx = 0_usize;
    for_each_crumb(document, compound, |crumb| {
        if idx > 0 {
            Text::new("\u{203a}").style(&muted).show(ui);
        }
        match crumb.target {
            // The pane's own name gives way first where the band runs short, cut with an
            // ellipsis, so what follows it keeps its place.
            CrumbTarget::Here => {
                let bold = TextStyle {
                    weight: FontWeight::BOLD,
                    ..support::body_text(ui, theme)
                };
                Text::new(crumb.name)
                    .style(&bold)
                    .text_wrap(TextWrap::Ellipsis)
                    .show(ui);
            }
            CrumbTarget::Main => {
                if Link::new(crumb_wid(compound, idx), crumb.name).show(ui, theme) {
                    out.push_view(DockOperation::OpenTab {
                        tab: TabRef::Graph(GraphId::Main),
                    });
                }
            }
            // Keyed by the pane, not the graph it leads to: two panes inside one enclosing
            // compound each show a link to it.
            CrumbTarget::Enter {
                compound: enclosing,
                through,
            } => {
                if Link::new(crumb_wid(compound, idx), crumb.name).show(ui, theme) {
                    out.push_enter(enclosing, Some(through));
                }
            }
        }
        idx += 1;
    });
    let uses = document.graphs.uses(compound).count();
    if uses > 1 {
        Text::new(fmt!(ui, "\u{b7} {uses} uses"))
            .style(&muted)
            .show(ui);
    }
    let side = &document.sides[&compound];
    if side.follows {
        Text::new("\u{b7} follows the library")
            .style(&muted)
            .show(ui);
    }
    let standing = match listing(graph_ctx, compound) {
        Listing::One(entry) if !side.follows => Some(library.state(graph_ctx, entry).label()),
        Listing::OpenFile => Some("this is the library's file"),
        Listing::Several => Some("in several versions in the library"),
        Listing::One(_) | Listing::Absent | Listing::Outdated => None,
    };
    if let Some(standing) = standing {
        Text::new(fmt!(ui, "\u{b7} {standing}"))
            .style(&muted)
            .show(ui);
    }
    if side.locked {
        Text::new("\u{b7} locked").style(&muted).show(ui);
    }
}

fn crumb_wid(compound: CompoundId, idx: usize) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.pane_header.crumb", compound, idx))
}
