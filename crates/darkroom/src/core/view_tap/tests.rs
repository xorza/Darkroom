use std::sync::Arc;

use scenarium::{
    Binding, Compound, CompoundId, DataType, FuncId, GraphId, InputPort, InputState, InstancePath,
    Interface, LibraryBuilder, Node, OutputDecl, PortId, ProgramId, internals,
};

use crate::core::document::Document;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::preview_func;
use crate::core::view_tap;
use crate::core::view_tap::{TAP_FUNC_ID, TappedGraphs, VALUE_PORT};

/// A run's graphs hold one tap on each node a viewer shows that gives an image, on its first one,
/// off for a run that does not name it. A preview node publishes by itself and a node with no image
/// has nothing to show, so neither takes a tap, and a node two viewers show, or one that two
/// instances share, takes one.
#[test]
fn each_viewed_node_that_gives_an_image_takes_one_tap() {
    let image = DataType::Custom(lens::IMAGE_TYPE_ID);
    let source = internals::stub_func(FuncId::unique(), "source")
        .pure()
        .output(1, OutputDecl::new("count", DataType::Int))
        .output(2, OutputDecl::new("image", image))
        .output(3, OutputDecl::new("mask", image))
        .build();
    let mut fixture = DocumentFixture::probes(1);
    let number = fixture.node(0);
    let preview = fixture.add(&preview_func::func(Arc::default()));
    let gives = fixture.add(&source);
    let compound = CompoundId::unique();
    let mut held = Compound::new("held", Interface::default());
    let inside = held.graph.add(Node::from(&source));
    insert_compound(&mut fixture.document, compound, held);
    let instances = [(); 2].map(|()| fixture.add_instance(compound));

    let mut library = LibraryBuilder::default();
    view_tap::register(&mut library, Arc::default());
    let mut library = library.build();
    for func in &fixture.library {
        library.add(func.clone());
    }

    let tapped = |active: Option<ProgramId>, pinned: &[ProgramId]| {
        let mut document: Document = fixture.document.clone();
        document.active_preview = active;
        document.show_tab(TabRef::Viewer(ViewTarget::Active));
        for &program_id in pinned {
            document.show_tab(TabRef::Viewer(ViewTarget::Node(program_id)));
        }
        let TappedGraphs { graphs, shown } = TappedGraphs::new(&document, &library);
        let taps = graphs
            .graphs()
            .flat_map(|(graph, held)| held.iter().map(move |node| (graph, node)))
            .filter(|(_, node)| node.func_id() == Some(TAP_FUNC_ID))
            .map(|(graph, node)| {
                assert!(node.disabled, "off for ambient runs");
                let value = InputPort::new(node.node_id, VALUE_PORT);
                let wire = graphs.graph(graph).input_state(value);
                (graph, node.node_id, wire)
            })
            .collect::<Vec<_>>();
        (shown, taps)
    };
    let main = |node_id| ProgramId::from(node_id);
    for silent in [None, Some(main(number)), Some(main(preview))] {
        assert_eq!(tapped(silent, &[]), (vec![], vec![]), "{silent:?}");
    }
    let tap_of = |program_id: ProgramId| view_tap::tap(program_id).node_id();
    let on = |graph, program_id: ProgramId| {
        let wire = Binding::wire(program_id.node_id(), PortId::new(2));
        (graph, tap_of(program_id), InputState::Live(wire))
    };
    let gives = main(gives);
    assert_eq!(
        tapped(Some(gives), &[gives]),
        (vec![gives], vec![on(GraphId::Main, gives)])
    );
    let [a, b] = instances.map(|id| ProgramId::of(InstancePath::MAIN.child(id), inside));
    let (mut shown, taps) = tapped(Some(a), &[b]);
    shown.sort_unstable();
    let mut both = [a, b];
    both.sort_unstable();
    assert_eq!(shown, both);
    assert_eq!(taps, [on(GraphId::Compound(compound), a)]);
    assert_eq!(view_tap::tap(view_tap::tap(a)), a);
}
