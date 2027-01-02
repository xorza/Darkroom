//! Projects for a driver to open, made in code: what a test of the driver or of a client of it
//! starts from.

use std::io::Cursor;
use std::path::{Path, PathBuf};

use common::{USize2, fs};
use imaginarium::{ColorFormat, InterleavedDesc, InterleavedImage, JpegQuality, RasterFormat};
use scenarium::{
    Binding, Compound, CompoundId, ConstValue, Graph, InputPort, Interface, Node, NodeId, PortId,
    Ports,
};

use crate::core::document::internals::{DocumentFixture, insert_compound};
use crate::core::document_file::internals::save;
use crate::core::runtime_library::RuntimeLibrary;

/// A project of one node of each func named, from the editor's own library, saved as
/// `dir/scene.darkroom`; its path.
///
/// # Panics
///
/// When the library has no func of a name, or the save fails.
pub fn project(dir: &Path, funcs: &[&str]) -> PathBuf {
    let library = RuntimeLibrary::stock();
    let mut fixture = DocumentFixture::default();
    for name in funcs {
        fixture.add(
            library
                .cur()
                .by_name(name)
                .unwrap_or_else(|| panic!("the editor's library has no func {name}")),
        );
    }
    save_to(&fixture, dir)
}

/// The value [`nested_preview`]'s preview shows.
pub const NESTED_PREVIEW_VALUE: i64 = 7;

/// A project whose main graph places the compound `Outer` twice, `Outer` places `Inner`, and
/// `Inner` holds a `Preview` of the constant [`NESTED_PREVIEW_VALUE`], saved as
/// `dir/scene.darkroom`; its path. Each instance of `Outer` is one preview in the program, three
/// ids down.
///
/// # Panics
///
/// When the save fails.
pub fn nested_preview(dir: &Path) -> PathBuf {
    let library = RuntimeLibrary::stock();
    let preview = library
        .cur()
        .by_name("Preview")
        .expect("the editor's library holds the preview")
        .clone();
    let mut fixture = DocumentFixture::default();
    fixture.library.add(preview.clone());

    let mut inner = Compound::new("Inner", Interface::default());
    let shown = inner.graph.add_func_node(&preview);
    inner.graph.set_input_binding(
        InputPort::new(shown, PortId::new(1)),
        Binding::Const(ConstValue::Int(NESTED_PREVIEW_VALUE)),
    );
    let inner_id = CompoundId::unique();
    let mut outer = Compound::new("Outer", Interface::default());
    outer
        .graph
        .insert(NodeId::unique(), Node::instance(inner_id));
    insert_compound(&mut fixture.document, inner_id, inner);
    let outer_id = CompoundId::unique();
    insert_compound(&mut fixture.document, outer_id, outer);
    for _ in 0..2 {
        fixture.add_instance(outer_id);
    }
    save_to(&fixture, dir)
}

/// The value [`previews_beside_a_save`]'s `Shown` preview shows.
pub const SHOWN_PREVIEW_VALUE: i64 = 5;

/// A project whose main graph holds three previews of constants, `Shown`, `Off`, which is
/// disabled, and `Spare`, beside a Save Image fed nothing, saved as `dir/scene.darkroom`; its
/// path. A run of every sink fails on the save, so a run that leaves it alone ran previews alone.
///
/// # Panics
///
/// When the save fails.
pub fn previews_beside_a_save(dir: &Path) -> PathBuf {
    let library = RuntimeLibrary::stock();
    let func = |name| {
        library
            .cur()
            .by_name(name)
            .unwrap_or_else(|| panic!("the editor's library has no func {name}"))
            .clone()
    };
    let (preview, save) = (func("Preview"), func("Save Image"));
    let mut fixture = DocumentFixture::default();
    for (name, value, disabled) in [
        ("Shown", SHOWN_PREVIEW_VALUE, false),
        ("Off", SHOWN_PREVIEW_VALUE + 1, true),
        ("Spare", SHOWN_PREVIEW_VALUE + 2, false),
    ] {
        let id = fixture.add(&preview);
        let graph = fixture.document.graphs.main_mut();
        graph.set_input_binding(
            InputPort::new(id, PortId::new(1)),
            Binding::Const(ConstValue::Int(value)),
        );
        let node = graph.find_mut(id).expect("just added");
        node.name = Some(name.to_string());
        node.disabled = disabled;
    }
    fixture.add(&save);
    save_to(&fixture, dir)
}

/// A project of one Load Image, `Photo`, that reads a 3 × 2 picture, the compound `Lab` that gives
/// what a Load Image inside it reads, placed twice as `Left` and `Right`, and a Save Image fed
/// nothing, saved as `dir/scene.darkroom`; its path. It holds no preview, and a run of every sink
/// fails on the save.
///
/// # Panics
///
/// When a save fails.
pub fn pictures(dir: &Path) -> PathBuf {
    let picture = dir.join("photo.png");
    let image =
        InterleavedImage::new_zeroed(InterleavedDesc::new(USize2::new(3, 2), ColorFormat::RGB_U8));
    let mut encoded = Cursor::new(Vec::new());
    RasterFormat::Png
        .encode(&image, JpegQuality::default(), &mut encoded)
        .expect("a small picture encodes");
    fs::write(&picture, encoded.into_inner()).expect("a test writes into its folder");
    let picture = ConstValue::FsPath(picture.to_str().expect("a test path is text").to_owned());
    let library = RuntimeLibrary::stock();
    let func = |name| {
        library
            .cur()
            .by_name(name)
            .unwrap_or_else(|| panic!("the editor's library has no func {name}"))
    };
    let (load, save) = (func("Load Image"), func("Save Image"));
    let read = |graph: &mut Graph, node_id| {
        let path = InputPort::new(node_id, load.inputs()[0].id);
        graph.set_input_binding(path, Binding::Const(picture.clone()));
    };

    let mut fixture = DocumentFixture::default();
    let photo = fixture.add(load);
    fixture.add(save);
    let main = fixture.document.graphs.main_mut();
    main.find_mut(photo).expect("just added").name = Some("Photo".to_string());
    read(main, photo);

    let output = &load.outputs()[0];
    let mut lab = Compound::new(
        "Lab",
        Interface::new(Ports {
            inputs: vec![],
            outputs: vec![output.clone()],
        }),
    );
    let inside = lab.graph.add_func_node(load);
    read(&mut lab.graph, inside);
    let given = InputPort::new(lab.graph.outputs_node(), output.id);
    lab.graph
        .set_input_binding(given, Binding::wire(inside, output.id));
    let id = CompoundId::unique();
    insert_compound(&mut fixture.document, id, lab);
    for name in ["Left", "Right"] {
        let instance = fixture.add_instance(id);
        let main = fixture.document.graphs.main_mut();
        main.find_mut(instance).expect("just added").name = Some(name.to_string());
    }
    save_to(&fixture, dir)
}

/// Save `fixture`'s document as `dir/scene.darkroom`; its path.
fn save_to(fixture: &DocumentFixture, dir: &Path) -> PathBuf {
    let path = dir.join("scene.darkroom");
    save(&fixture.document, &fixture.library, &path);
    path
}
