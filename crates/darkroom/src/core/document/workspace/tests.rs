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

/// A pin turns the tab that follows into the one held on its node, in its slot, and an unpin turns it
/// back: the strip, the tab in front and the focus stay, a tab that fills the window goes on filling
/// it, and a twin elsewhere closes. The unpinned viewer goes on with its node. A pin with no
/// following tab open, an unpin of a closed tab and either of a graph do nothing.
#[test]
fn a_pin_turns_its_tab_in_place_and_back() {
    let main = TabRef::Graph(GraphId::Main);
    let compound = TabRef::Graph(GraphId::Compound(CompoundId::from_u128(1)));
    let [a, b] = [7, 8].map(|id| ProgramId::from(NodeId::from_u128(id)));
    let following = TabRef::Viewer(ViewTarget::Active);
    let held = |id| TabRef::Viewer(ViewTarget::Node(id));
    let inspector = TabRef::Inspector(InspectTarget::Selection);
    let held_inspector = TabRef::Inspector(InspectTarget::Node {
        addr: NodeAddr::new(GraphId::Main, NodeId::from_u128(7)),
        through: None,
    });
    let groups = |workspace: &Workspace| -> Vec<(Vec<TabRef>, TabRef)> {
        let groups = workspace.layout().groups();
        groups
            .map(|group| (group.tabs().to_vec(), group.active_tab()))
            .collect()
    };

    let mut workspace = Workspace::default();
    workspace.view_node(a);
    workspace.show(inspector);
    let focused = workspace.layout().focused();
    workspace.pin(held(a));
    workspace.pin(held_inspector);
    let main_group = (vec![main], main);
    let inspectors = (vec![held_inspector], held_inspector);
    assert_eq!(
        groups(&workspace),
        [main_group.clone(), (vec![held(a)], held(a)), inspectors]
    );
    assert_eq!(workspace.layout().focused(), focused);
    let pinned = groups(&workspace);
    workspace.view_node(a);
    assert_eq!(groups(&workspace), pinned, "the held viewer shows its node");
    workspace.unpin(held_inspector);
    let inspectors = (vec![inspector], inspector);

    // The next node asked for opens a new following viewer beside the held one.
    workspace.view_node(b);
    let strip = vec![held(a), following];
    assert_eq!(
        groups(&workspace),
        [main_group.clone(), (strip, following), inspectors.clone()]
    );

    // The held node asked for again comes forward, over a following viewer that fills the window too,
    // which stays on its own node.
    let mut again = workspace.clone();
    again.fill(Some(following));
    again.view_node(a);
    assert_eq!(groups(&again)[1], (vec![held(a), following], held(a)));
    assert_eq!(again.shown_in(ViewTarget::Active), Some(b));
    assert_eq!(again.filled(), None);

    // Behind the following one, the held one takes its place over, and is not brought forward.
    let mut third = workspace.clone();
    third.pin(held(b));
    assert_eq!(groups(&third)[1], (vec![held(a), held(b)], held(b)));
    third.unpin(held(a));
    assert_eq!(groups(&third)[1], (vec![following, held(b)], held(b)));
    assert_eq!(third.shown_in(ViewTarget::Active), Some(a));

    // The one in front that follows closes, as there is one.
    workspace.fill(Some(following));
    workspace.unpin(held(a));
    assert_eq!(
        groups(&workspace),
        [main_group, (vec![following], following), inspectors]
    );
    assert_eq!(workspace.shown_in(ViewTarget::Active), Some(a));

    workspace.fill(Some(following));
    workspace.pin(held(a));
    assert_eq!(workspace.filled(), Some(held(a)));
    workspace.unpin(held(a));
    assert_eq!(workspace.filled(), Some(following));

    let before = groups(&workspace);
    workspace.unpin(held(b));
    workspace.unpin(main);
    workspace.pin(compound);
    assert_eq!(groups(&workspace), before);
    assert_eq!(workspace.shown_in(ViewTarget::Active), Some(a));
    workspace.arrange(DockOperation::CloseTab { tab: following }, None);
    let before = groups(&workspace);
    workspace.pin(held(a));
    assert_eq!(groups(&workspace), before);
}
