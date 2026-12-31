use std::sync::Arc;

use scenarium::{
    Compound, CompoundId, DataType, FuncId, InstancePath, Interface, Node, OutputDecl, PortId,
    ProgramId, internals,
};

use crate::core::document::Document;
use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document::navigation::Navigation;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::preview_func;
use crate::core::view_tap;

/// Each node a viewer shows that gives an image takes one tap, on its first image. A preview node
/// publishes by itself and a node with no image has nothing to show, so neither takes one, and a node
/// two viewers show takes one. Of the instances of a compound, only those shown take one.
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
    let instances = [(); 3].map(|()| fixture.add_instance(compound));

    let func = view_tap::func(Arc::default());
    let tapped = |active: Option<ProgramId>, pinned: &[ProgramId]| {
        let mut document: Document = fixture.document.clone();
        document.workspace_mut().set_active_preview(active);
        document.navigate(Navigation::Show(TabRef::Viewer(ViewTarget::Active)));
        for &program_id in pinned {
            document.navigate(Navigation::Show(TabRef::Viewer(ViewTarget::Node(
                program_id,
            ))));
        }
        let mut on: Vec<_> = view_tap::taps(&document, &fixture.library, &func)
            .into_iter()
            .map(|tap| {
                assert_eq!(tap.id, view_tap::tap(tap.on));
                assert_eq!(tap.output, PortId::new(2));
                tap.on
            })
            .collect();
        on.sort_unstable();
        on
    };
    let main = |node_id| ProgramId::from(node_id);
    for silent in [None, Some(main(number)), Some(main(preview))] {
        assert_eq!(tapped(silent, &[]), [], "{silent:?}");
    }
    let gives = main(gives);
    assert_eq!(tapped(Some(gives), &[gives]), [gives]);
    let [a, b, unshown] = instances.map(|id| ProgramId::of(InstancePath::MAIN.child(id), inside));
    let mut both = [a, b];
    both.sort_unstable();
    assert_eq!(tapped(Some(a), &[b]), both);
    assert!(!both.contains(&unshown));
    assert_eq!(view_tap::tap(view_tap::tap(a)), a);
    assert_ne!(view_tap::tap(a), view_tap::tap(b));
}
