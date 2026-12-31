use std::sync::Arc;

use glam::Vec2;
use scenarium::{
    Binding, DataType, EventPort, InputDecl, Interface, Numbered, OutputPort, PortId, Ports,
};

use super::*;
use crate::core::document::graph_view::NodePlacement;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::read_document::ReadDocument;
use crate::core::document::reconciled::ViewRepair;
use crate::core::document::route::Route;
use crate::core::document::tie::{Tie, TieAngle, TieId};
use crate::core::document::viewport::Viewport;
use crate::core::document::wire_key::{DataWire, WireKey};

/// Every `NodeId`-keyed cache sweeps against one rule, and its two narrowings are strict subsets,
/// so a node that is gone is gone by all of them at once.
#[test]
fn node_liveness_is_one_rule_with_two_declared_narrowings() {
    let mut fixture = DocumentFixture::default();
    let preview_func = preview_func::func(Arc::default());
    fixture.library.add(preview_func.clone());
    let preview = fixture
        .document
        .graphs
        .main_mut()
        .add(Node::from(&preview_func));
    let plain = fixture.ghost_node_at(Vec2::ZERO);
    let mut document = fixture.document;

    // The graph answers for a node and a ghost node alike.
    for node in [preview, plain] {
        assert!(
            document.graphs.main().holds(node),
            "the graph holds {node:?}"
        );
    }
    let [preview_id, plain_id] = [preview, plain].map(ProgramId::from);
    assert!(document.holds_preview_node(preview_id));
    assert!(
        !document.holds_preview_node(plain_id),
        "a ghost node retains no published value"
    );
    assert!(
        !document.holds_tab(TabRef::Viewer(ViewTarget::Node(plain_id))),
        "a ghost node has no viewer"
    );

    // The same rule asked of a tab: a viewer dies with its node, the non-node tabs never do.
    assert!(document.holds_tab(TabRef::Viewer(ViewTarget::Node(preview_id))));
    assert!(document.holds_tab(TabRef::Graph(GraphId::Main)));
    assert!(document.holds_tab(TabRef::Viewer(ViewTarget::Active)));

    document.graphs.main_mut().detach_node(preview);
    assert!(
        !document.graphs.main().holds(preview),
        "the graph says gone"
    );
    assert!(
        !document.holds_preview_node(preview_id),
        "and so does the narrowing"
    );
    assert!(
        !document.holds_tab(TabRef::Viewer(ViewTarget::Node(preview_id))),
        "and so does the tab lift"
    );
    assert!(
        document.graphs.main().holds(plain),
        "the surviving node is untouched"
    );
}

/// A removal closes the node's viewer tab and an inspector pinned to it, whether by an edit, an
/// undo or a redo. The selection's inspector stays, as it names no node.
#[test]
fn removing_a_node_closes_its_viewer_and_its_pinned_inspector() {
    let mut fixture = DocumentFixture::sample();
    let node_id = fixture.add(&preview_func::func(Arc::default()));
    let mut document = fixture.document;
    let tabs = [
        TabRef::Viewer(ViewTarget::Node(ProgramId::from(node_id))),
        TabRef::Inspector(InspectTarget::Node {
            addr: NodeAddr::new(GraphId::Main, node_id),
            through: Some(InstancePath::MAIN),
        }),
        TabRef::Inspector(InspectTarget::Selection),
    ];
    for tab in tabs {
        document.layout.apply(DockOperation::OpenTab { tab });
    }
    document
        .validate()
        .expect("each tab names a node the graph holds");

    document.remove_node(GraphId::Main, node_id);
    let open: Vec<TabRef> = document
        .layout
        .all_tabs()
        .filter(|tab| tabs.contains(tab))
        .collect();
    assert_eq!(open, [TabRef::Inspector(InspectTarget::Selection)]);
    document.validate().expect("no tab names the removed node");
}

/// A node is viewed where a visible tab shows it: the following viewer while it is the active
/// one, or a pinned one; a viewer behind another tab, or pinned on another preview, views nothing.
#[test]
fn a_preview_is_viewed_by_the_visible_viewers_alone() {
    let mut fixture = DocumentFixture::default();
    let func = preview_func::func(Arc::default());
    let [a, b] = [(); 2].map(|()| ProgramId::from(fixture.add(&func)));
    let viewed = |document: &Document| [a, b].map(|id| document.viewed(id));
    assert_eq!(viewed(&fixture.document), [false, false]);
    let [following, pinned] = [ViewTarget::Active, ViewTarget::Node(b)].map(TabRef::Viewer);

    let mut document = fixture.with_tab(following).document;
    assert_eq!(viewed(&document), [false, false], "no active preview");
    document.active_preview = Some(a);
    assert_eq!(viewed(&document), [true, false]);
    let mut document = DocumentFixture {
        document,
        ..DocumentFixture::default()
    }
    .with_tab(pinned)
    .document;
    assert_eq!(viewed(&document), [false, true], "the pinned one covers it");
    document.active_preview = Some(b);
    assert_eq!(viewed(&document), [false, true]);
}

/// Removing the active preview's node clears it, and the viewer that follows it stays, asking for
/// one; a reconcile clears an active preview that names no node and reports it.
#[test]
fn the_active_preview_goes_with_its_node() {
    let mut fixture = DocumentFixture::sample();
    let preview = fixture.add(&preview_func::func(Arc::default()));
    let plain = fixture.ghost_node_at(Vec2::ZERO);
    let mut document = fixture.document;
    let following = TabRef::Viewer(ViewTarget::Active);

    document.view_node(ProgramId::from(preview));
    assert_eq!(document.active_preview, Some(ProgramId::from(preview)));
    assert!(document.layout.find_tab(following).is_some());
    document.remove_node(GraphId::Main, preview);
    assert_eq!(document.active_preview, None);
    assert!(
        document.layout.find_tab(following).is_some(),
        "the viewer stays"
    );
    document
        .validate()
        .expect("no active preview names the removed node");

    // A ghost node is never made the active one.
    document.view_node(ProgramId::from(plain));
    assert_eq!(document.active_preview, None);
    // A file that names one is cleared at load.
    document.active_preview = Some(ProgramId::from(plain));
    let stale = DocumentValidationError::StaleActivePreview {
        program_id: ProgramId::from(plain),
    };
    let error = document.validate().unwrap_err();
    assert_eq!(error.to_string(), stale.to_string());
    let report = document.reconcile(&DocumentFixture::sample().library, &Manifest::default());
    assert_eq!(document.active_preview, None);
    assert!(
        report
            .repairs
            .contains(&DocumentRepair::ActivePreviewCleared {
                program_id: ProgramId::from(plain)
            }),
        "{:?}",
        report.repairs
    );
}

/// A stretch set for the viewers holds for that node alone, is saved, and goes with its node; a
/// preview's own Display is untouched by it. One a file keeps for no node is cleared and reported.
#[test]
fn a_viewers_stretch_is_kept_per_node() {
    let mut fixture = DocumentFixture::probes(2);
    let [a, b] = [0, 1].map(|i| ProgramId::from(fixture.node(i)));
    let preview = ProgramId::from(fixture.add(&preview_func::func(Arc::default())));
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    let stretches = |document: &Document| [a, b, preview].map(|id| document.preview_stretch(id));
    let (linear, auto) = (DisplayStretch::Linear, DisplayStretch::Auto);
    for id in [a, preview] {
        document.set_view_stretch(id, auto);
    }
    assert_eq!(stretches(&document), [auto, linear, linear]);
    let text = ron::to_string(&document).unwrap();
    let read: ReadDocument = ron::from_str(&text).unwrap();
    assert_eq!(stretches(&read.document), [auto, linear, linear]);

    document.set_view_stretch(a, linear);
    document.set_view_stretch(preview, linear);
    assert_eq!(stretches(&document), [linear; 3]);
    assert!(!ron::to_string(&document).unwrap().contains("auto_viewed"));

    document.set_view_stretch(b, auto);
    document.remove_node(GraphId::Main, b.node_id());
    document.validate().expect("the stretch went with its node");
    document.set_view_stretch(b, auto);
    assert!(document.auto_viewed.is_empty(), "no node to keep it for");
    document.auto_viewed.insert(b);
    let stale = DocumentValidationError::StaleViewStretch { program_id: b };
    assert_eq!(
        document.validate().unwrap_err().to_string(),
        stale.to_string()
    );
    let report = document.reconcile(&library, &Manifest::default());
    assert_eq!(
        report.repairs,
        [DocumentRepair::ViewStretchCleared { program_id: b }]
    );
}

/// A tab on screen fills the window alone, and is then the one tab shown; one behind another tab
/// and one that gains nothing by it fill none. It gives the window back when its tab closes or
/// another comes into view, and a compound entered from a graph that fills it takes its place. A
/// save writes nothing of it.
#[test]
fn one_tab_fills_the_window_until_another_comes_into_view() {
    let id = CompoundId::from_u128(1);
    let mut fixture = DocumentFixture::default();
    let compound = Compound::new("placed", Interface::default());
    insert_compound(&mut fixture.document, id, compound);
    let mut document = fixture.document;
    document.open_workspace();
    let main = TabRef::Graph(GraphId::Main);
    let inside = TabRef::Graph(GraphId::Compound(id));
    let viewer = TabRef::Viewer(ViewTarget::Active);
    let inspector = TabRef::Inspector(InspectTarget::Selection);
    let shown = |document: &Document| document.shown_tabs().collect::<Vec<_>>();
    let all = [main, viewer, inspector];
    let bare = ron::to_string(&document).unwrap();

    document.fill(Some(viewer));
    assert_eq!(shown(&document), [viewer]);
    assert_eq!(ron::to_string(&document).unwrap(), bare);
    document.show_tab(viewer);
    assert_eq!(document.filled(), Some(viewer), "it is in view");
    document.show_tab(inspector);
    assert_eq!(shown(&document), all);
    for tab in [inspector, inside] {
        document.fill(Some(tab));
        assert_eq!(shown(&document), all, "{tab:?}");
    }
    document.fill(Some(viewer));
    document.apply_view(DockOperation::CloseTab { tab: viewer });
    assert_eq!(shown(&document), [main, inspector]);
    document.show_tab(viewer);
    assert_eq!(document.filled(), None, "opened again, it fills nothing");

    document.fill(Some(main));
    document.enter(id, None);
    assert_eq!(shown(&document), [inside]);
    assert_eq!(document.active(), GraphId::Compound(id));
    document.bring_forward(Touched::Graph(GraphId::Main));
    assert_eq!(shown(&document).len(), 3);
}

/// Each rule that ties the sides, the panes and the graphs together, broken alone on a document of
/// one placed compound, is named.
#[test]
fn validation_ties_the_sides_and_the_panes_to_the_graphs() {
    type Case<'a> = (&'a dyn Fn(&mut Document), DocumentValidationError);
    let [id, absent] = [1, 2].map(CompoundId::from_u128);
    let mut fixture = DocumentFixture::default();
    let compound = Compound::new("placed", Interface::default());
    insert_compound(&mut fixture.document, id, compound);
    let _ = fixture.add_instance(id);
    let valid = fixture.document;
    valid.validate().unwrap();
    let nowhere = InstancePath::new(&[NodeId::from_u128(9)]);
    let missing = TabRef::Graph(GraphId::Compound(absent));
    let cases: [Case<'_>; 4] = [
        (
            &|document| {
                document.sides.remove(&id);
            },
            DocumentValidationError::SideMismatch { compound: id },
        ),
        (
            &|document| document.sides.get_mut(&id).unwrap().through = Some(nowhere),
            DocumentValidationError::StaleThrough {
                compound: id,
                path: nowhere,
            },
        ),
        (
            &|document| document.active = GraphId::Compound(id),
            DocumentValidationError::ActiveMissing {
                graph: GraphId::Compound(id),
            },
        ),
        (
            &|document| {
                let open = DockOperation::OpenTab { tab: missing };
                document.layout.apply(open);
            },
            DocumentValidationError::MissingTab { tab: missing },
        ),
    ];
    for (corrupt, expected) in cases {
        let mut document = valid.clone();
        corrupt(&mut document);
        let error = document.validate().unwrap_err();
        assert_eq!(error.to_string(), expected.to_string());
    }
}

/// A preview inside a compound, its Display wired from the compound's own input, is shown under the
/// stretch its instance binds, and under the default through an instance that binds none.
#[test]
fn a_preview_takes_its_stretch_from_the_instance_it_is_shown_through() {
    let mut fixture = DocumentFixture::default();
    let func = preview_func::func(Arc::default());
    fixture.library.add(func.clone());
    let display = func
        .inputs()
        .iter()
        .find(|input| input.id == preview_func::DISPLAY_PORT)
        .unwrap();
    let port = PortId::new(7);
    let interface = Interface::new(Ports {
        inputs: vec![Numbered::new(port, display.port.clone())],
        outputs: vec![],
    });
    let mut compound = Compound::new("shown", interface);
    let inputs_node = compound.graph.inputs_node();
    let preview = compound.graph.add(Node::from(&func));
    compound.graph.set_input_binding(
        InputPort::new(preview, preview_func::DISPLAY_PORT),
        Binding::wire(inputs_node, port),
    );
    let id = CompoundId::from_u128(1);
    insert_compound(&mut fixture.document, id, compound);
    let [auto, unbound] = [(); 2].map(|()| fixture.add_instance(id));
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    let main = document.graphs.main_mut();
    main.set_input_binding(
        InputPort::new(auto, port),
        Binding::Const(ConstValue::Enum("auto".to_owned())),
    );
    main.set_input_binding(InputPort::new(unbound, port), None);
    document.graphs.validate_with(&library).unwrap();
    let stretch =
        |instance| document.preview_stretch(ProgramId::of(InstancePath::new(&[instance]), preview));
    assert_eq!(stretch(auto), DisplayStretch::Auto);
    assert_eq!(stretch(unbound), DisplayStretch::Linear);
}

/// A camera or a position whose arithmetic overflows is reset at a load: a zoom under the canvas's
/// range, a pan, a node or a tie past 2²⁴. The range's ends and 2²⁴ itself stay.
#[test]
fn a_load_resets_what_no_canvas_reaches() {
    let camera = |pan: f32, zoom: f32| Viewport {
        pan: Vec2::new(pan, 0.0),
        zoom,
    };
    let loaded = |viewport: Viewport, x: f32| {
        let mut fixture = DocumentFixture::default();
        let node_id = fixture.node_at(Vec2::new(x, 0.0));
        let DocumentFixture {
            mut document,
            library,
        } = fixture;
        document.main_view.viewport = viewport;
        let report = document.reconcile(&library, &Manifest::default());
        let repairs: Vec<ViewRepair> = report
            .repairs
            .into_iter()
            .map(|repair| match repair {
                DocumentRepair::View { repair, .. } => repair,
                other => panic!("{other:?}"),
            })
            .collect();
        let view = &document.main_view;
        let pos = view.node_placements[&node_id].pos;
        (node_id, repairs, view.viewport, pos.x)
    };
    for (viewport, kept) in [
        (camera(0.0, 1e-38), false),
        (camera(1e38, 1.0), false),
        (camera(16_777_216.0, 0.1), true),
        (camera(0.0, 5.0), true),
    ] {
        let (_, repairs, held, _) = loaded(viewport, 0.0);
        if kept {
            assert_eq!((repairs, held), (vec![], viewport));
        } else {
            let reset = vec![ViewRepair::ViewportReset];
            assert_eq!((repairs, held), (reset, Viewport::default()));
        }
    }
    let (node_id, repairs, _, x) = loaded(Viewport::default(), 1e38);
    assert_eq!((repairs, x), (vec![ViewRepair::PosReset { node_id }], 0.0));
    let (_, repairs, _, x) = loaded(Viewport::default(), 16_777_216.0);
    assert_eq!((repairs, x), (vec![], 16_777_216.0));
}

/// A sidebar opened where the main graph's pane is not the dock's root is sized as one opened at
/// the root: with a compound's pane split off below at half, the inspector's split holds the fixed
/// 520 px and the root keeps its half.
#[test]
fn a_sidebar_below_the_root_keeps_its_width() {
    let main = TabRef::Graph(GraphId::Main);
    let below = TabRef::Graph(GraphId::Compound(CompoundId::from_u128(1)));
    let mut document = Document::default();
    document.layout.apply(DockOperation::OpenTab { tab: below });
    let primary = document.layout.find_tab(main).unwrap().group;
    document.layout.apply(DockOperation::MoveTab {
        tab: below,
        to: DockDrop::Split {
            group: primary,
            side: SplitSide::Bottom,
            size: SplitSize::HALF,
        },
    });
    document.show_tab(TabRef::Inspector(InspectTarget::Selection));
    let saved = common::SerdeFormat::Ron
        .serialize(document.layout.layout())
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
    let group = |document: &Document, tab| document.layout.find_tab(tab).unwrap().group;
    let visible = |document: &Document, tab| {
        let at = document.layout.find_tab(tab).unwrap();
        document.layout.group(at.group).unwrap().active_tab() == tab
    };

    let mut document = Document::default();
    document.show_tab(inspector);
    assert_ne!(group(&document, inspector), group(&document, main));
    assert_eq!(document.layout.focused(), group(&document, main));
    let saved = common::SerdeFormat::Ron
        .serialize(document.layout.layout())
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
    document.show_tab(viewer);
    let (viewer_group, inspector_group) = (group(&document, viewer), group(&document, inspector));
    assert_ne!(
        viewer_group, inspector_group,
        "a viewer gets a pane of its own"
    );
    assert_ne!(viewer_group, group(&document, main));
    assert_eq!(document.layout.focused(), group(&document, main));
    assert_eq!(document.layout.groups().count(), 3);

    let compound = TabRef::Graph(GraphId::Compound(CompoundId::from_u128(1)));
    document.show_tab(compound);
    assert_eq!(group(&document, compound), group(&document, main));
    assert!(visible(&document, compound));
    document.show_tab(main);
    assert!(visible(&document, main), "an open tab shows where it is");
    assert_eq!(document.layout.groups().count(), 3);

    // A pinned inspector joins the selection's, not the viewer above it.
    let pinned = TabRef::Inspector(InspectTarget::Node {
        addr: NodeAddr::new(GraphId::Main, NodeId::from_u128(7)),
        through: None,
    });
    document.show_tab(pinned);
    assert_eq!(group(&document, pinned), group(&document, inspector));
    assert_eq!(document.layout.groups().count(), 3);

    // A viewer behind Main in one strip, then an inspector.
    let mut document = Document::default();
    let pinned = TabRef::Viewer(ViewTarget::Node(ProgramId::from(NodeId::from_u128(9))));
    document
        .layout
        .apply(DockOperation::OpenTab { tab: pinned });
    document
        .layout
        .apply(DockOperation::ActivateTab { tab: main });
    document.show_tab(inspector);
    assert!(visible(&document, main), "the graph stays in front");
    assert_eq!(document.layout.focused(), group(&document, main));
}

/// The load repairs the view and the layout around the graph, in order, and reports each repair:
/// a bad viewport resets, a placement for no node goes, a non-finite position and a missing
/// placement go to the origin, a viewer on a node the graph lacks closes, and an active
/// graph the set lacks makes the main graph active. A selected node that lacked a placement
/// stays selected, as it is placed first.
#[test]
fn reconcile_repairs_the_view_and_the_layout() {
    let mut fixture = DocumentFixture::default();
    let shown = fixture.node_at(Vec2::new(f32::NAN, 0.0));
    let unplaced = fixture.node_at(Vec2::ZERO);
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    let ghost = NodeId::unique();
    document.main_view.viewport = Viewport {
        pan: Vec2::ZERO,
        zoom: 0.0,
    };
    document.main_view.node_placements.remove(&unplaced);
    document
        .main_view
        .node_placements
        .insert(ghost, NodePlacement::default());
    document.main_view.selected = [unplaced].map(ItemId::Node).into_iter().collect();
    let viewer = TabRef::Viewer(ViewTarget::Node(ProgramId::from(ghost)));
    document
        .layout
        .apply(DockOperation::OpenTab { tab: viewer });
    let active = GraphId::Compound(CompoundId::from_u128(4));
    document.active = active;

    let report = document.reconcile(&library, &Manifest::default());
    assert_eq!(
        report.repairs,
        [
            ViewRepair::ViewportReset,
            ViewRepair::PlacementDropped { node_id: ghost },
            ViewRepair::PosReset { node_id: shown },
            ViewRepair::Placed { node_id: unplaced },
        ]
        .map(|repair| DocumentRepair::View {
            graph: GraphId::Main,
            repair
        })
        .into_iter()
        .chain([
            DocumentRepair::TabClosed { tab: viewer },
            DocumentRepair::ActiveReset { graph: active },
        ])
        .collect::<Vec<_>>()
    );
    assert_eq!(document.active, GraphId::Main);
    assert_eq!(document.main_view.node_placements[&shown].pos, Vec2::ZERO);
    assert_eq!(
        document.main_view.node_placements[&unplaced].pos,
        Vec2::ZERO
    );
    assert!(
        document
            .main_view
            .selected
            .contains(&ItemId::Node(unplaced)),
        "placed before the selection is checked, so it stays selected"
    );
    document.validate().expect("a reconciled document is valid");
    assert!(
        document
            .reconcile(&library, &Manifest::default())
            .is_empty(),
        "nothing is left to repair"
    );
}

/// The load repairs the ties and the routes, in order, and reports each repair. Routes go in wire
/// order: on `w1 = a.1 → b.1`, through `[t1, ghost, t1]`, the step to no tie and the repeat go;
/// the route keyed by `a.1 → b.2`, a wire the graph does not hold, goes; on `w3 = a.1 → b.3`,
/// through `[ghost]`, the step goes and the empty route with it. Then ties in id order: `t1` past
/// 2²⁴ moves to the origin, `t2` pinned to 400° turns itself, `t3`, which no route names, goes,
/// and so does `t4`, which only the dropped route named. Last, the selected `t3` leaves the
/// selection.
#[test]
fn reconcile_repairs_the_ties() {
    let mut fixture = DocumentFixture::default();
    let [a, b] = [0.0, 220.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
    let w1 = fixture.wire(
        OutputPort::new(a, PortId::new(1)),
        InputPort::new(b, PortId::new(1)),
    );
    let w2 = fixture.subscribe(EventPort::new(a, PortId::new(1)), b);
    let w3 = fixture.wire(
        OutputPort::new(a, PortId::new(1)),
        InputPort::new(b, PortId::new(3)),
    );
    let unheld = WireKey::Data(DataWire {
        output: OutputPort::new(a, PortId::new(1)),
        input: InputPort::new(b, PortId::new(2)),
    });
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    let [t1, t2, t3, t4, ghost] = [1, 2, 3, 4, 5].map(TieId::from_u128);
    let view = &mut document.main_view;
    for (tie, pos, angle) in [
        (t1, Vec2::new(0.0, -1e38), TieAngle::Auto),
        (t2, Vec2::ZERO, TieAngle::Pinned(400.0)),
        (t3, Vec2::ZERO, TieAngle::Auto),
        (t4, Vec2::ZERO, TieAngle::Pinned(90.0)),
    ] {
        view.ties.insert(tie, Tie { pos, angle });
    }
    view.routes = [
        (w1, Route::unchecked([t1, ghost, t1])),
        (unheld, Route::unchecked([t4])),
        (w3, Route::unchecked([ghost])),
        (w2, Route::unchecked([t2])),
    ]
    .into_iter()
    .collect();
    view.selected = [ItemId::Tie(t1), ItemId::Tie(t3)].into_iter().collect();

    let report = document.reconcile(&library, &Manifest::default());
    assert_eq!(
        report.repairs,
        [
            ViewRepair::RouteStepDropped {
                wire: w1,
                tie: ghost
            },
            ViewRepair::RouteStepRepeated { wire: w1, tie: t1 },
            ViewRepair::RouteDropped { wire: unheld },
            ViewRepair::RouteStepDropped {
                wire: w3,
                tie: ghost
            },
            ViewRepair::EmptyRouteDropped { wire: w3 },
            ViewRepair::TiePosReset { tie: t1 },
            ViewRepair::TieAngleFreed { tie: t2 },
            ViewRepair::TieDropped { tie: t3 },
            ViewRepair::TieDropped { tie: t4 },
            ViewRepair::SelectionDropped {
                item: ItemId::Tie(t3)
            },
        ]
        .map(|repair| DocumentRepair::View {
            graph: GraphId::Main,
            repair
        })
    );
    let view = &document.main_view;
    assert_eq!(
        view.routes,
        [(w1, Route::new([t1])), (w2, Route::new([t2]))]
            .into_iter()
            .collect()
    );
    assert_eq!(
        view.ties,
        [
            (
                t1,
                Tie {
                    pos: Vec2::ZERO,
                    angle: TieAngle::Auto
                }
            ),
            (
                t2,
                Tie {
                    pos: Vec2::ZERO,
                    angle: TieAngle::Auto
                }
            ),
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(view.selected, [ItemId::Tie(t1)].into_iter().collect());
    document.validate().expect("a reconciled document is valid");
    assert!(
        document
            .reconcile(&library, &Manifest::default())
            .is_empty(),
        "nothing is left to repair"
    );
}

/// A path a binding holds is absolute or unset in memory: a ghost node's relative one fails the
/// check and names its node, while an absolute one and an empty one pass.
#[test]
fn validation_holds_paths_absolute() {
    use std::path::{self, Path};

    use scenarium::ConstValue;

    let mut fixture = DocumentFixture::sample();
    let ghost = fixture.ghost_node_at(Vec2::ZERO);
    let absolute = path::absolute(Path::new("x.tiff")).unwrap();
    for valid in [absolute.to_str().unwrap(), ""] {
        fixture.bind_ghost_node(ghost, ConstValue::FsPath(valid.to_string()));
        fixture.document.validate().unwrap();
    }
    fixture.bind_ghost_node(ghost, ConstValue::FsPath("inputs/x.tiff".to_string()));
    let document = fixture.document;
    assert!(matches!(
        document.validate(),
        Err(DocumentValidationError::RelativePath { holder, path })
            if holder == PathHolder::Input(NodeAddr::new(GraphId::Main, ghost)) && path == "inputs/x.tiff"
    ));
}

/// The load gives each compound a side and drops a side for none: a compound with no side gets
/// one placed at the origin; a side whose `through` names no instance of its compound shows it through
/// none; a tab on a graph the set lacks closes, while the active compound and its tab stay.
#[test]
fn reconcile_keeps_one_side_per_compound() {
    let mut fixture = DocumentFixture::default();
    let [sided, missing, unsided] = [1, 2, 3].map(CompoundId::from_u128);
    let mut compound = Compound::new("unsided", Interface::default());
    compound.graph.add(fixture.plain_node());
    let DocumentFixture {
        mut document,
        library,
    } = fixture;
    document.graphs.insert_compound(unsided, compound);
    let instance = Node::instance(unsided);
    let unsided_instance = document.graphs.main_mut().add(instance);
    insert_compound(
        &mut document,
        sided,
        Compound::new("sided", Interface::default()),
    );
    let stale = InstancePath::new(&[unsided_instance]);
    document.sides.get_mut(&sided).unwrap().through = Some(stale);
    document.sides.insert(
        missing,
        CompoundSide::new(&Compound::new("gone", Interface::default()).graph),
    );
    document
        .main_view
        .node_placements
        .insert(unsided_instance, NodePlacement::default());
    for graph in [unsided, missing] {
        document.layout.apply(DockOperation::OpenTab {
            tab: TabRef::Graph(GraphId::Compound(graph)),
        });
    }
    document.active = GraphId::Compound(unsided);

    let report = document.reconcile(&library, &Manifest::default());
    assert_eq!(
        report.repairs,
        [
            DocumentRepair::SideDropped { compound: missing },
            DocumentRepair::SideAdded { compound: unsided },
            DocumentRepair::ThroughCleared {
                compound: sided,
                path: stale
            },
            DocumentRepair::TabClosed {
                tab: TabRef::Graph(GraphId::Compound(missing))
            },
        ]
    );
    assert_eq!(
        document.sides.keys().copied().collect::<Vec<_>>(),
        [sided, unsided]
    );
    assert_eq!(
        document.sides[&unsided].view.node_placements.len(),
        3,
        "its two boundary nodes and its node"
    );
    assert_eq!(document.sides[&sided].through, None);
    assert_eq!(document.active, GraphId::Compound(unsided));
    assert!(document.holds_tab(TabRef::Graph(GraphId::Compound(unsided))));
    document.validate().expect("a reconciled document is valid");
    assert!(
        document
            .reconcile(&library, &Manifest::default())
            .is_empty(),
        "nothing is left to repair"
    );
}

/// Removing an instance clears the `through` that named it and closes each tab that showed a
/// node through it — a viewer of a preview inside, an inspector pinned through it — and leaves
/// the compound's own pane open.
#[test]
fn removing_an_instance_clears_what_showed_through_it() {
    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    let preview_func = preview_func::func(Arc::default());
    fixture.library.add(preview_func.clone());
    let mut compound = Compound::new("inner", Interface::default());
    let preview = compound.graph.add(Node::from(&preview_func));
    insert_compound(&mut fixture.document, id, compound);
    let instance = fixture.add_instance(id);
    let mut document = fixture.document;
    let path = InstancePath::new(&[instance]);
    document.sides.get_mut(&id).unwrap().through = Some(path);
    let pane = TabRef::Graph(GraphId::Compound(id));
    let shown = [
        TabRef::Viewer(ViewTarget::Node(ProgramId::of(path, preview))),
        TabRef::Inspector(InspectTarget::Node {
            addr: NodeAddr::new(GraphId::Compound(id), preview),
            through: Some(path),
        }),
    ];
    for tab in shown.into_iter().chain([pane]) {
        document.layout.apply(DockOperation::OpenTab { tab });
    }
    document
        .validate()
        .expect("each tab shows what the document holds");

    document.remove_node(GraphId::Main, instance);
    assert_eq!(document.sides[&id].through, None);
    assert!(document.layout.all_tabs().all(|tab| !shown.contains(&tab)));
    assert!(document.layout.all_tabs().any(|tab| tab == pane));
    document
        .validate()
        .expect("nothing names the removed instance");
}

/// Entering a compound shows it through the path given, opens its tab once, and makes it the
/// active graph; a path that names no instance of it, or a compound the set lacks, enters nothing.
#[test]
fn entering_a_compound_opens_its_one_tab_through_its_instance() {
    let mut fixture = DocumentFixture::default();
    let [id, other] = [1, 2].map(CompoundId::from_u128);
    for compound in [id, other] {
        insert_compound(
            &mut fixture.document,
            compound,
            Compound::new("inner", Interface::default()),
        );
    }
    let instance = fixture.add_instance(id);
    let stranger = fixture.add_instance(other);
    let mut document = fixture.document;
    let path = InstancePath::new(&[instance]);
    let tab = TabRef::Graph(GraphId::Compound(id));
    let tabs = |document: &Document| document.layout.all_tabs().filter(|&t| t == tab).count();

    document.enter(id, Some(InstancePath::new(&[stranger])));
    assert_eq!(
        tabs(&document),
        0,
        "a path into another compound enters nothing"
    );
    document.enter(CompoundId::from_u128(9), None);
    assert_eq!(document.active, GraphId::Main);

    for _ in 0..2 {
        document.enter(id, Some(path));
    }
    assert_eq!(tabs(&document), 1);
    assert_eq!(document.sides[&id].through, Some(path));
    assert_eq!(document.active, GraphId::Compound(id));
    document.enter(id, None);
    assert_eq!(
        document.sides[&id].through, None,
        "entered from no instance"
    );

    // Entered from the sidebar, as by a press in the inspector, a graph opens beside the main one.
    let inspector = TabRef::Inspector(InspectTarget::Selection);
    document.show_tab(inspector);
    let group = |document: &Document, tab| document.layout.find_tab(tab).unwrap().group;
    let sidebar = group(&document, inspector);
    document.apply_view(DockOperation::FocusGroup { group: sidebar });
    document.enter(other, None);
    let entered = GraphId::Compound(other);
    let graphs = group(&document, TabRef::Graph(GraphId::Main));
    assert_ne!(graphs, sidebar);
    assert_eq!(group(&document, TabRef::Graph(entered)), graphs);
    assert_eq!(document.layout.focused(), graphs);
    assert_eq!(document.active, entered);
    document.validate().unwrap();
}

/// An undo brings the graph it wrote to the front when a tab shows it, and hands back the graph
/// no tab shows; an edit of no one graph brings nothing.
#[test]
fn an_undo_brings_its_graph_forward_or_names_it() {
    use crate::core::document::touched::Touched;

    let mut fixture = DocumentFixture::default();
    let [shown, hidden] = [1, 2].map(CompoundId::from_u128);
    for id in [shown, hidden] {
        insert_compound(
            &mut fixture.document,
            id,
            Compound::new("inner", Interface::default()),
        );
    }
    let mut document = fixture.document;
    let tab = TabRef::Graph(GraphId::Compound(shown));
    document.layout.apply(DockOperation::OpenTab { tab });
    document.layout.apply(DockOperation::ActivateTab {
        tab: TabRef::Graph(GraphId::Main),
    });
    let active_tab = |document: &Document| document.layout.active_tabs().collect::<Vec<_>>();
    assert!(
        !active_tab(&document).contains(&tab),
        "premise: behind the main graph"
    );

    assert_eq!(
        document.bring_forward(Touched::Graph(GraphId::Compound(shown))),
        None
    );
    assert!(active_tab(&document).contains(&tab));
    assert_eq!(document.active, GraphId::Compound(shown));
    assert_eq!(
        document.bring_forward(Touched::Graph(GraphId::Compound(hidden))),
        Some(GraphId::Compound(hidden))
    );
    assert_eq!(document.active, GraphId::Compound(shown), "nothing moved");
    let absent = Touched::Graph(GraphId::Compound(CompoundId::from_u128(3)));
    let before = document.clone();
    for touched in [Touched::Nothing, Touched::Several, absent] {
        assert_eq!(document.bring_forward(touched), None, "{touched:?}");
        assert_eq!(document, before, "{touched:?} moves nothing");
    }
}

/// Picking a graph's tab makes that graph active; a tab that shows no graph leaves it as it was,
/// and one that comes to the front as the active graph's closes hands on to a graph on screen, else
/// to the main one. A graph with no tab is never made active.
#[test]
fn the_active_graph_follows_the_focused_panes_tab() {
    let mut fixture = DocumentFixture::default();
    let id = CompoundId::from_u128(1);
    insert_compound(
        &mut fixture.document,
        id,
        Compound::new("inner", Interface::default()),
    );
    let mut document = fixture.document;
    let pane = TabRef::Graph(GraphId::Compound(id));
    document.apply_view(DockOperation::OpenTab { tab: pane });
    assert_eq!(document.active, GraphId::Compound(id));
    document.apply_view(DockOperation::OpenTab {
        tab: TabRef::Viewer(ViewTarget::Active),
    });
    assert_eq!(
        document.active,
        GraphId::Compound(id),
        "no graph on that tab"
    );
    document.apply_view(DockOperation::ActivateTab {
        tab: TabRef::Graph(GraphId::Main),
    });
    assert_eq!(document.active, GraphId::Main);

    // Tabs in order: Main, the compound, the viewer, which takes the closed tab's place.
    document.apply_view(DockOperation::ActivateTab { tab: pane });
    assert_eq!(document.active, GraphId::Compound(id));
    document.apply_view(DockOperation::CloseTab { tab: pane });
    let shown: Vec<TabRef> = document.layout.active_tabs().collect();
    assert_eq!(shown, [TabRef::Viewer(ViewTarget::Active)]);
    assert_eq!(document.active, GraphId::Main);
    document.activate(GraphId::Compound(id));
    assert_eq!(document.active, GraphId::Main, "no tab shows the compound");
}

/// The unused compounds are those no node places, then those only they place: `outer` places
/// `inner`, and nothing places `outer`; `kept` is placed in the main graph.
#[test]
fn unused_compounds_come_outermost_first() {
    let mut fixture = DocumentFixture::default();
    let [inner, outer, kept] = [1, 2, 3].map(CompoundId::from_u128);
    insert_compound(
        &mut fixture.document,
        inner,
        Compound::new("inner", Interface::default()),
    );
    let mut holder = Compound::new("outer", Interface::default());
    holder.graph.add(Node::instance(inner));
    insert_compound(&mut fixture.document, outer, holder);
    insert_compound(
        &mut fixture.document,
        kept,
        Compound::new("kept", Interface::default()),
    );
    fixture.add_instance(kept);
    assert_eq!(fixture.document.unused_compounds(), [outer, inner]);
}

/// The path walks reach a compound's constants: the check names a relative path by its graph,
/// and a mapping rewrites it.
#[test]
fn a_compound_path_is_checked_and_mapped() {
    use scenarium::ConstValue;

    let mut fixture = DocumentFixture::default();
    let node = fixture.plain_node();
    let id = CompoundId::from_u128(1);
    let mut compound = Compound::new("inner", Interface::default());
    let inner = compound.graph.add(node);
    let port = InputPort::new(inner, PortId::new(1));
    compound.graph.set_input_binding(
        port,
        Binding::Const(ConstValue::FsPath("inputs/x.tiff".to_string())),
    );
    insert_compound(&mut fixture.document, id, compound);
    let mut document = fixture.document;
    let node_input = PathHolder::Input(NodeAddr::new(GraphId::Compound(id), inner));

    assert!(matches!(
        document.validate(),
        Err(DocumentValidationError::RelativePath { holder, path })
            if holder == node_input && path == "inputs/x.tiff"
    ));
    document.map_paths(|path| Some(format!("/root/{path}")));
    assert_eq!(
        *document
            .graphs
            .graph(GraphId::Compound(id))
            .wiring()
            .binding(port)
            .unwrap(),
        Binding::Const(ConstValue::FsPath("/root/inputs/x.tiff".to_string()))
    );
    let mut visited = Vec::new();
    document.for_each_path(|holder, path| visited.push((holder, path.to_string())));
    assert_eq!(visited, [(node_input, "/root/inputs/x.tiff".to_string())]);
}

/// The default of an interface input is a path the document holds as a constant is: visited,
/// rewritten, and refused relative.
#[test]
fn the_paths_of_a_document_include_the_defaults_of_an_interface() {
    let mut document = Document::default();
    let (compound, port) = (CompoundId::from_u128(1), PortId::new(4));
    let value = ConstValue::FsPath("dark.tiff".to_string());
    let input = InputDecl::optional("dark", DataType::Dir).default(value);
    let interface = Interface::new(Ports {
        inputs: vec![Numbered::new(port, input)],
        outputs: Vec::new(),
    });
    insert_compound(&mut document, compound, Compound::new("inner", interface));
    let default = PathHolder::InterfaceDefault { compound, port };

    assert!(matches!(
        document.validate(),
        Err(DocumentValidationError::RelativePath { holder, path })
            if holder == default && path == "dark.tiff"
    ));
    document.map_paths(|path| Some(format!("/root/{path}")));
    let mut visited = Vec::new();
    document.for_each_path(|holder, path| visited.push((holder, path.to_string())));
    assert_eq!(visited, [(default, "/root/dark.tiff".to_string())]);
}

/// Run on Change seeds a preview the document holds that is not disabled: not a disabled one, not
/// another func's node, not a node the document lacks.
#[test]
fn run_on_change_runs_the_previews_that_are_not_disabled() {
    let mut fixture = DocumentFixture::probes(1);
    let probe = fixture
        .document
        .graphs
        .main()
        .iter()
        .next()
        .unwrap()
        .node_id;
    let shown = fixture.add(&preview_func::func(Arc::default()));
    let off = fixture.add(&preview_func::func(Arc::default()));
    fixture
        .document
        .graphs
        .main_mut()
        .find_mut(off)
        .unwrap()
        .disabled = true;
    let document = &fixture.document;
    let runs = |node_id: NodeId| document.runs_preview(ProgramId::from(node_id));
    assert_eq!(
        [runs(shown), runs(off), runs(probe), runs(NodeId::unique())],
        [true, false, false, false]
    );
}

/// A node's name stands as it is; a cleared one, a ghost node nothing saved a name for included,
/// reads "Unnamed"; and a node the graph lacks has none.
#[test]
fn a_cleared_node_name_reads_unnamed() {
    let mut fixture = DocumentFixture::default();
    let [named, cleared, plain] = [0.0, 1.0, 2.0].map(|x| fixture.node_at(Vec2::new(x, 0.0)));
    let main = fixture.document.graphs.main_mut();
    main.find_mut(named).unwrap().name = Some("Blur".to_owned());
    main.find_mut(cleared).unwrap().name = Some(String::new());
    let nameless = fixture.add_ghost_node(DocumentFixture::missing_node());
    for (node_id, expected) in [
        (named, Some("Blur")),
        (cleared, Some("Unnamed")),
        (plain, Some("plain")),
        (nameless, Some("Unnamed")),
        (NodeId::unique(), None),
    ] {
        let document = &fixture.document;
        assert_eq!(
            document.node_name(&fixture.library, GraphId::Main, node_id),
            expected
        );
    }
}
