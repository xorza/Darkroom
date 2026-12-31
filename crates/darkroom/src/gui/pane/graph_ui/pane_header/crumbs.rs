//! The path of names from the main graph down to a compound's pane.
//!
//! - **The path is the one a pane shows its graph through**, as Blender's node editor and ComfyUI's
//!   navigation bar show where a group was entered from: the main graph's pane reads Main, and a
//!   compound's pane shown through no instance names the main graph and the compound alone. Where
//!   the band runs short the pane's name gives way, cut with an ellipsis.
//! - **The count of uses shows once it passes one**: an edit here changes every one of them, and
//!   Grasshopper's users report "no visual sign of entanglement"
//!   ([forum](https://discourse.mcneel.com/t/cluster-disentangled-without-notice/57955)).

use std::iter;

use palantir::{DockOperation, FontWeight, Text, TextStyle, TextWrap, WidgetId, fmt};
use scenarium::{CompoundId, GraphId, InstancePath};

use crate::core::document::Document;
use crate::core::document::compound_side::CompoundSide;
use crate::core::document::navigation::Navigation;
use crate::core::document::sync_state::SyncState;
use crate::core::document::tab_ref::TabRef;
use crate::core::shared_library::Listing;
use crate::gui::graph_ctx::GraphCtx;
use crate::gui::pane::graph_ui::pane_header::MAIN;
use crate::gui::pane::graph_ui::pane_header::library_actions::{LibraryActions, listing};
use crate::gui::ui_action::{Ui, UiAction};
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

/// The names on the path down to `compound`'s pane, main graph first; the enclosing graphs come from
/// its side's `through`.
pub(super) fn crumbs(document: &Document, compound: CompoundId) -> impl Iterator<Item = Crumb<'_>> {
    let graphs = &document.graphs;
    let name = |id: CompoundId| {
        graphs
            .compound(id)
            .expect("a path names the compounds it passes")
            .decl
            .name
            .as_str()
    };
    let main = Crumb {
        name: MAIN,
        target: CrumbTarget::Main,
    };
    let here = Crumb {
        name: name(compound),
        target: CrumbTarget::Here,
    };
    let through = document.through(GraphId::Compound(compound));
    let ids = through.map_or(&[][..], InstancePath::ids);
    let enclosing = (1..ids.len()).map(move |len| {
        let prefix = InstancePath::new(&ids[..len]);
        let GraphId::Compound(enclosing) = graphs
            .graph_at(prefix)
            .expect("a side's through names instances")
        else {
            unreachable!("a path past the main graph ends in a compound");
        };
        Crumb {
            name: name(enclosing),
            target: CrumbTarget::Enter {
                compound: enclosing,
                through: prefix,
            },
        }
    });
    iter::once(main).chain(enclosing).chain(iter::once(here))
}

/// The path down to `compound`'s pane, its count of uses and its standing against the library.
pub(super) fn show(
    ui: &mut Ui,
    graph_ctx: GraphCtx<'_>,
    compound: CompoundId,
    library: &LibraryActions,
) {
    let theme = graph_ctx.theme();
    let document = graph_ctx.document();
    let muted = support::muted_text(ui, theme, theme.font.body);
    for (idx, crumb) in crumbs(document, compound).enumerate() {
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
                Link::new(crumb_wid(compound, idx), crumb.name)
                    .show(ui, theme)
                    .on_click(ui, |_| {
                        UiAction::navigate(Navigation::Arrange(DockOperation::OpenTab {
                            tab: TabRef::Graph(GraphId::Main),
                        }))
                    });
            }
            // Keyed by the pane, not the graph it leads to: two panes inside one enclosing
            // compound each show a link to it.
            CrumbTarget::Enter {
                compound: enclosing,
                through,
            } => {
                Link::new(crumb_wid(compound, idx), crumb.name)
                    .show(ui, theme)
                    .on_click(ui, move |_| {
                        UiAction::navigate(Navigation::Enter {
                            compound: enclosing,
                            through: Some(through),
                        })
                    });
            }
        }
    }
    let uses = document.graphs.uses(compound).count();
    if uses > 1 {
        Text::new(fmt!(ui, "\u{b7} {uses} uses"))
            .style(&muted)
            .show(ui);
    }
    let side = &document.sides[&compound];
    if side.marks.follows {
        Text::new("\u{b7} follows the library")
            .style(&muted)
            .show(ui);
    }
    let listing = listing(graph_ctx, compound);
    let standing = standing(listing, side, || library.state());
    if let Some(standing) = standing {
        Text::new(fmt!(ui, "\u{b7} {standing}"))
            .style(&muted)
            .show(ui);
    }
    if side.marks.locked {
        Text::new("\u{b7} locked").style(&muted).show(ui);
    }
}

/// What the band says of a compound of side `side` that the library has as `listing`, beside that a
/// copy follows it. `state` compares it with the one definition the library lists.
fn standing(
    listing: Listing<'_>,
    side: &CompoundSide,
    state: impl FnOnce() -> SyncState,
) -> Option<&'static str> {
    match listing {
        Listing::One(_) if !side.marks.follows => Some(state().label()),
        Listing::OpenFile => Some("this is the library's file"),
        Listing::Several => Some("in several versions in the library"),
        Listing::Absent if side.marks.follows => Some("not found in the library"),
        Listing::Absent if side.marks.shared => Some("marked shared, not in the library folder"),
        Listing::One(_) | Listing::Absent | Listing::Outdated => None,
    }
}

fn crumb_wid(compound: CompoundId, idx: usize) -> WidgetId {
    WidgetId::from_hash(("darkroom.graph.pane_header.crumb", compound, idx))
}

#[cfg(test)]
mod tests {
    use scenarium::Graph;

    use crate::core::document::compound_side::{CompoundSide, SideMarks};
    use crate::core::shared_library::Listing;
    use crate::gui::pane::graph_ui::pane_header::crumbs::standing;

    /// A compound the library does not hold says so where it follows it or is marked for it, the
    /// first ahead of the second, and says nothing while the library is still being read.
    #[test]
    fn an_absent_definition_has_a_word_once_the_library_is_read() {
        let gone = Some("not found in the library");
        let unlisted = Some("marked shared, not in the library folder");
        for (follows, shared, absent) in [
            (false, false, None),
            (true, false, gone),
            (false, true, unlisted),
            (true, true, gone),
        ] {
            let side = CompoundSide {
                marks: SideMarks {
                    shared,
                    follows,
                    ..SideMarks::default()
                },
                ..CompoundSide::new(&Graph::default())
            };
            let said = |listing| standing(listing, &side, || unreachable!("no entry is listed"));
            assert_eq!(said(Listing::Absent), absent, "{follows} {shared}");
            assert_eq!(said(Listing::Outdated), None, "{follows} {shared}");
        }
    }
}
