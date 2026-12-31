use palantir::{DockDrop, DockOperation, SplitSide, SplitSize};
use scenarium::{CompoundId, GraphId, NodeAddr, NodeId, ProgramId};

use crate::core::document::inspect_target::InspectTarget;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::document::workspace::Workspace;

/// A sidebar opened where the main graph's pane is not the dock's root is sized as one opened at
/// the root: with a compound's pane split off below at half, the inspector's split holds the fixed
/// 520 px and the root keeps its half.
#[test]
fn a_sidebar_below_the_root_keeps_its_width() {
    let main = TabRef::Graph(GraphId::Main);
    let below = TabRef::Graph(GraphId::Compound(CompoundId::from_u128(1)));
    let mut workspace = Workspace::default();
    workspace.arrange(DockOperation::OpenTab { tab: below }, Some(below));
    let primary = workspace.layout().find_tab(main).unwrap().group;
    workspace.arrange(
        DockOperation::MoveTab {
            tab: below,
            to: DockDrop::Split {
                group: primary,
                side: SplitSide::Bottom,
                size: SplitSize::HALF,
            },
        },
        Some(below),
    );
    workspace.show(TabRef::Inspector(InspectTarget::Selection));
    let saved = common::SerdeFormat::Ron
        .serialize(workspace.layout().layout())
        .unwrap();
    // The splits' sizes in pre-order, the root first, with RON's layout whitespace taken out.
    let saved: String = String::from_utf8(saved)
        .unwrap()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let sizes: Vec<&str> = saved
        .split("size:")
        .skip(1)
        .filter_map(|rest| rest.split_once(",first:").map(|(size, _)| size))
        .collect();
    assert_eq!(
        sizes,
        ["Ratio(0.5)", "Fixed(half:Second,px:520.0,)"],
        "{saved}"
    );
}

/// A tab shows in its home: a sidebar tab with none open splits off the right of the main graph's
/// group at a fixed 520 px, a viewer goes above an inspector and an inspector below a viewer,
/// a compound's pane joins the main graph's strip, and a tab already open is made visible where it is.
/// The group that had the focus keeps it and its tab.
#[test]
fn a_tab_shows_in_its_home_and_the_focus_stays() {
    let main = TabRef::Graph(GraphId::Main);
    let viewer = TabRef::Viewer(ViewTarget::Active);
    let inspector = TabRef::Inspector(InspectTarget::Selection);
    let group = |workspace: &Workspace, tab| workspace.layout().find_tab(tab).unwrap().group;
    let visible = |workspace: &Workspace, tab| {
        let at = workspace.layout().find_tab(tab).unwrap();
        workspace.layout().group(at.group).unwrap().active_tab() == tab
    };

    let mut workspace = Workspace::default();
    workspace.show(inspector);
    assert_ne!(group(&workspace, inspector), group(&workspace, main));
    assert_eq!(workspace.layout().focused(), group(&workspace, main));
    let saved = common::SerdeFormat::Ron
        .serialize(workspace.layout().layout())
        .unwrap();
    let saved: String = String::from_utf8(saved)
        .unwrap()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    assert!(
        saved.contains("size:Fixed(half:Second,px:520.0,)"),
        "the sidebar keeps 520 px: {saved}"
    );
    workspace.show(viewer);
    let (viewer_group, inspector_group) = (group(&workspace, viewer), group(&workspace, inspector));
    assert_ne!(
        viewer_group, inspector_group,
        "a viewer gets a pane of its own"
    );
    assert_ne!(viewer_group, group(&workspace, main));
    assert_eq!(workspace.layout().focused(), group(&workspace, main));
    assert_eq!(workspace.layout().groups().count(), 3);

    let compound = TabRef::Graph(GraphId::Compound(CompoundId::from_u128(1)));
    workspace.show(compound);
    assert_eq!(group(&workspace, compound), group(&workspace, main));
    assert!(visible(&workspace, compound));
    workspace.show(main);
    assert!(visible(&workspace, main), "an open tab shows where it is");
    assert_eq!(workspace.layout().groups().count(), 3);

    // A pinned inspector joins the selection's, not the viewer above it.
    let pinned = TabRef::Inspector(InspectTarget::Node {
        addr: NodeAddr::new(GraphId::Main, NodeId::from_u128(7)),
        through: None,
    });
    workspace.show(pinned);
    assert_eq!(group(&workspace, pinned), group(&workspace, inspector));
    assert_eq!(workspace.layout().groups().count(), 3);

    // A viewer behind Main in one strip, then an inspector.
    let mut workspace = Workspace::default();
    let pinned = TabRef::Viewer(ViewTarget::Node(ProgramId::from(NodeId::from_u128(9))));
    workspace.arrange(DockOperation::OpenTab { tab: pinned }, Some(pinned));
    workspace.arrange(DockOperation::ActivateTab { tab: main }, Some(main));
    workspace.show(inspector);
    assert!(visible(&workspace, main), "the graph stays in front");
    assert_eq!(workspace.layout().focused(), group(&workspace, main));
}
