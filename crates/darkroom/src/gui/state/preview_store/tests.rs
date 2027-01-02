use std::sync::{Mutex, mpsc};
use std::time::Duration;
use std::vec;
use std::{mem, thread};

use common::MutexExt;
use imaginarium::InterleavedImage;

use super::*;
use palantir::internals::{headless_test_gpu, isolated_headless_test_gpu};
use palantir::{App, Commands, Frame, Harness, OffscreenHost, TextShaper, Window, WindowSettings};

use lens::Choice;
use scenarium::{
    Binding, ConstValue, CustomTypeId, CustomValue, InputPort, Node, NodeId, SpecialNode,
};

use crate::core::document::internals::DocumentFixture;
use crate::core::document::tab_ref::TabRef;
use crate::core::document::view_target::ViewTarget;
use crate::core::document::workspace::Workspace;
use crate::core::preview_func;
use crate::core::wake;
use crate::gui::ui_action::UiAction;

/// The longest a test waits for the converter thread.
const WAIT: Duration = Duration::from_secs(10);

impl PreviewStore {
    fn next_converted(&self) -> Converted {
        self.conversions.wait()
    }
}

/// A document holding one preview node of the main graph at `node`, so the same node's document can
/// be built twice. No viewer tab: retention is the node's alone.
fn document_with_preview(node: ProgramId) -> Document {
    let mut fixture = DocumentFixture::default();
    let func = preview_func::func();
    fixture.library.add(func.clone());
    fixture
        .document
        .graphs
        .main_mut()
        .insert(node.node_id(), Node::from(&func));
    fixture.document
}

/// [`document_with_preview`], a viewer on screen showing `node`.
fn viewing(node: ProgramId) -> Document {
    let fixture = DocumentFixture {
        document: document_with_preview(node),
        ..DocumentFixture::default()
    };
    let tab = TabRef::Viewer(ViewTarget::Node(node));
    fixture.with_tab(tab).document
}

/// [`document_with_preview`], its node's Display set to `stretch`.
fn document_with_display(node: ProgramId, stretch: DisplayStretch) -> Document {
    let mut document = document_with_preview(node);
    document.graphs.main_mut().set_input_binding(
        InputPort::new(node.node_id(), preview_func::DISPLAY_PORT),
        Binding::Const(stretch.to_const()),
    );
    document
}

/// A target is chosen against a ceiling or none; `None` is the common answer for a viewer on a
/// device whose limit the source fits under.
#[test]
fn capped_target_preserves_aspect_without_upscaling() {
    let device = NonZeroU32::new(16_384);

    // No ceiling: the source's own size, however large.
    assert_eq!(
        capped_target(UVec2::new(30_000, 20_000), None),
        UVec2::new(30_000, 20_000)
    );
    // Under the device limit: likewise untouched.
    assert_eq!(
        capped_target(UVec2::new(6000, 4000), device),
        UVec2::new(6000, 4000)
    );
    // Over it: the longest edge lands exactly on the limit, aspect held; 32768 → 16384 is a
    // halving, so 20000 → 10000.
    assert_eq!(
        capped_target(UVec2::new(32_768, 20_000), device),
        UVec2::new(16_384, 10_000)
    );
    // A degenerate aspect keeps at least one row: 100000/16384 ≈ 0.164, and 1 × 0.164 rounds to 0,
    // which the floor lifts back to 1.
    assert_eq!(
        capped_target(UVec2::new(100_000, 1), device),
        UVec2::new(16_384, 1)
    );
    assert_eq!(
        capped_target(UVec2::new(1024, 512), Some(PREVIEW_TEXTURE_DIM)),
        UVec2::new(256, 128)
    );
}

/// RGBA8 passes through untouched at its own size, and a format with no alpha channel gains an
/// opaque one; a source that came back transparent would render as nothing.
#[test]
fn conversion_produces_opaque_rgba8_at_the_target_size() {
    let bytes = vec![255, 0, 0, 255, 0, 255, 0, 255];
    let rgba = InterleavedImage::new_with_data(
        InterleavedDesc::new(USize2::new(2, 1), ColorFormat::RGBA_U8),
        bytes.clone(),
    )
    .unwrap();
    assert_eq!(
        rgba8_raster(&Image::from(rgba), UVec2::new(2, 1), DisplayStretch::Linear).unwrap(),
        Raster::from_srgba8(UVec2::new(2, 1), bytes).expect("2×1 RGBA8 is 8 bytes")
    );

    let rgb = InterleavedImage::new_with_data(
        InterleavedDesc::new(USize2::new(1, 1), ColorFormat::RGB_F32),
        vec![0; 12],
    )
    .unwrap();
    assert_eq!(
        rgba8_raster(&Image::from(rgb), UVec2::new(1, 1), DisplayStretch::Linear).unwrap(),
        Raster::from_srgba8(UVec2::ONE, vec![0, 0, 0, 255]).expect("1×1 RGBA8 is 4 bytes")
    );
}

/// An edge one past `u32::MAX` is refused, not wrapped to a 0-wide texture, on either axis;
/// `u32::MAX` itself fits. Descriptions only: no image that wide fits in memory.
#[test]
fn native_size_refuses_an_edge_no_texture_holds() {
    let size = |width, height| {
        native_size(InterleavedDesc::new(
            USize2::new(width, height),
            ColorFormat::RGB_U8,
        ))
    };
    let max = usize::try_from(u32::MAX).unwrap();
    assert_eq!(size(max, 3).unwrap(), UVec2::new(u32::MAX, 3));
    for (width, height) in [(max + 1, 3), (3, max + 1)] {
        assert!(
            matches!(
                size(width, height),
                Err(DrawablePreviewError::EdgeTooLong { size }) if size == USize2::new(width, height)
            ),
            "{width}×{height}",
        );
    }
}

/// An image's source becomes a full-resolution texture only when a viewer asks for one, and neither
/// conversion runs on the asking thread. Until the full texture lands, the thumbnail stands in at
/// the full texture's size, unasked and then converting, so the viewer's framing never moves. An
/// ask of an image asked for already, or of a node with no value, changes nothing.
#[test]
fn the_full_texture_converts_on_the_first_ask_and_is_reused_after() {
    let arena = Harness::builder(UVec2::ONE)
        .shaper(TextShaper::mono())
        .build();
    let mut store = PreviewStore::new(wake::internals::noop());
    let node = ProgramId::from(NodeId::unique());

    store.publish(
        node,
        test_internals::image_value(USize2::new(1024, 512), ColorFormat::RGB_F32),
        DisplayStretch::Linear,
    );
    assert!(
        store.entries.is_empty(),
        "publishing converts nothing on the calling thread"
    );
    store.settle(&mut arena.assets());
    let StoredContent::Image(image) = &store.entries[&node] else {
        panic!("an image value must create an image resource");
    };
    // The thumbnail caps the longest side at 256 (1024 → 256 is a quarter, so 512 → 128) and
    // reports the source it was cut from.
    assert_eq!(image.preview.handle.size(), UVec2::new(256, 128));
    assert_eq!(image.preview.native_size, UVec2::new(1024, 512));
    assert_eq!(image.preview.native_format, ColorFormat::RGB_F32);
    // Three f32 channels: 12 bytes a pixel.
    assert_eq!(image.source_bytes, 1024 * 512 * 12);
    assert!(
        !image.is_full_ready(),
        "landing a value uploads the thumbnail and nothing else"
    );

    // A deviceless harness imposes no texture ceiling, so the full texture is the source's own
    // size, and until it lands the thumbnail is drawn there.
    assert_eq!(arena.assets().max_image_dimension(), None);
    let unasked = image.full().expect("a valid image converts");
    assert!(unasked.is_coming);
    assert_eq!(unasked.handle.size(), UVec2::new(256, 128));
    assert_eq!(unasked.texels, UVec2::new(1024, 512));
    assert!(!store.in_flight(), "reading the image asks for nothing");

    store.convert_viewed(&document_with_preview(node));
    assert!(!store.in_flight(), "no viewer shows it");
    let viewed = viewing(node);
    store.convert_viewed(&viewed);
    let StoredContent::Image(image) = &store.entries[&node] else {
        panic!("the image stays the same entry");
    };
    let stand_in = image.full().expect("a valid image converts");
    assert!(stand_in.is_coming);
    assert_eq!(stand_in.handle.size(), UVec2::new(256, 128));
    assert_eq!(stand_in.texels, UVec2::new(1024, 512));
    assert!(!image.is_full_ready());
    assert!(store.in_flight());

    store.settle(&mut arena.assets());
    let StoredContent::Image(image) = &store.entries[&node] else {
        panic!("the image stays the same entry");
    };
    let full = image.full().expect("the conversion landed");
    assert!(!full.is_coming);
    assert_eq!(full.handle.size(), UVec2::new(1024, 512));
    assert_eq!(full.texels, UVec2::new(1024, 512));
    assert_eq!(
        (full.native_size, full.native_format),
        (image.preview.native_size, image.preview.native_format),
        "both sizes describe the one source, so they report it identically"
    );
    assert!(image.is_full_ready());

    store.convert_viewed(&viewed);
    assert!(!store.in_flight(), "a texture does not convert again");

    // Both textures are the store's to release, and a node that has gone retains neither.
    store.reconcile(&document_with_preview(node));
    assert!(
        store.entries.contains_key(&node),
        "a live node retains them"
    );
    store.reconcile(&Document::default());
    assert!(
        store.entries.is_empty(),
        "no node leaves presentation resources alive"
    );
}

/// A preview's value lives exactly as long as its node, and its publishes land in order: the card
/// keeps what it showed while a newer value converts, each finished conversion shows even while a
/// newer one still converts, and removing the node's value voids its conversions in flight.
#[test]
fn a_previews_value_lives_exactly_as_long_as_its_node() {
    let arena = Harness::builder(UVec2::ONE)
        .shaper(TextShaper::mono())
        .build();
    let mut store = PreviewStore::new(wake::internals::noop());
    let node = ProgramId::from(NodeId::unique());
    let mut document = document_with_preview(node);
    let other = ProgramId::from(
        document
            .graphs
            .main_mut()
            .add(Node::from(SpecialNode::RunSinks)),
    );
    let int = |value| DynamicValue::Static(ConstValue::Int(value));
    let shown = |store: &PreviewStore| match store.entries.get(&node) {
        Some(StoredContent::Text(text)) => Some(text.clone()),
        Some(content) => panic!("a number formats as text, not {content:?}"),
        None => None,
    };

    store.publish(node, int(7), DisplayStretch::Linear);
    store.publish(other, int(9), DisplayStretch::Linear);
    store.settle(&mut arena.assets());
    assert_eq!(shown(&store).as_deref(), Some("7"), "formatted on landing");

    // Held unlanded, so the newer publish comes while the older one has converted.
    store.publish(node, int(8), DisplayStretch::Linear);
    let eight = store.next_converted();
    store.publish(node, int(10), DisplayStretch::Linear);
    assert_eq!(
        shown(&store).as_deref(),
        Some("7"),
        "the card keeps its value while the next converts"
    );
    store.accept(&mut arena.assets(), eight);
    assert_eq!(
        shown(&store).as_deref(),
        Some("8"),
        "a finished publish lands though a newer one is still converting"
    );
    store.land_next(&mut arena.assets());
    assert_eq!(shown(&store).as_deref(), Some("10"));
    assert_eq!(store.entries.len(), 2, "a re-publish replaces in place");

    // Removed after it converted, then published again: the first conversion lands first, on the
    // one thread, and is void.
    store.publish(node, int(11), DisplayStretch::Linear);
    let eleven = store.next_converted();
    store.remove(node);
    store.publish(node, int(13), DisplayStretch::Linear);
    store.accept(&mut arena.assets(), eleven);
    assert_eq!(
        shown(&store),
        None,
        "a removed value's conversion lands nowhere"
    );
    store.land_next(&mut arena.assets());
    assert_eq!(shown(&store).as_deref(), Some("13"));

    store.reconcile(&document);
    assert!(
        store.entries.contains_key(&node),
        "a live preview node retains its value"
    );
    assert!(
        !store.entries.contains_key(&other),
        "a value keyed to a non-preview node is dropped"
    );

    document.graphs.main_mut().detach_node(node.node_id());
    store.reconcile(&document);
    assert!(
        store.entries.is_empty(),
        "deleting the node releases what it was showing"
    );
}

/// A frame's news applies in its order: the evictions, then the values, each of which converts
/// under its node's Display where the document shows it.
#[test]
fn news_evicts_then_publishes_what_the_document_shows() {
    let arena = Harness::builder(UVec2::ONE)
        .shaper(TextShaper::mono())
        .build();
    let [node, held, gone] = [(); 3].map(|()| ProgramId::from(NodeId::unique()));
    let document = document_with_display(node, DisplayStretch::Auto);
    let news = |evicted, published: &[ProgramId]| ValueNews {
        evicted,
        published: published
            .iter()
            .map(|&id| (id, test_internals::opaque_image_value()))
            .collect(),
        unshown: Vec::new(),
    };
    let mut store = PreviewStore::new(wake::internals::noop());
    store.seed(held, StoredContent::Text("held".into()));

    store.take(news(vec![], &[node, gone]), &document);
    assert_eq!(
        [node, held, gone].map(|id| store.holds(id)),
        [true, true, false]
    );
    store.settle(&mut arena.assets());
    let stretched = store.get(node).unwrap().stretched().unwrap();
    assert_eq!(stretched.stretch, DisplayStretch::Auto);

    store.take(news(vec![node], &[]), &document);
    assert_eq!([node, held].map(|id| store.holds(id)), [false, true]);
    store.take(news(vec![node, held], &[node]), &document);
    assert_eq!([node, held].map(|id| store.holds(id)), [true, false]);
}

/// A preview whose node's Display moves converts its image again under the new stretch, once and
/// with no run: a reconcile that finds it converting waits, and one that finds it current queues
/// nothing. A flat image, which Auto finds nothing to stretch in, keeps its source, so moving back
/// to Linear converts it again.
#[test]
fn a_moved_display_converts_the_image_again_once() {
    let arena = Harness::builder(UVec2::ONE)
        .shaper(TextShaper::mono())
        .build();
    let mut store = PreviewStore::new(wake::internals::noop());
    let node = ProgramId::from(NodeId::unique());
    // A dim 4 × 4 ramp, 0.01 to 0.025 in steps of 0.001, which the stretch can place.
    let ramp: Vec<f32> = (0..16).map(|v| 0.01 + v as f32 * 0.001).collect();
    let ramp = InterleavedImage::new_with_data(
        InterleavedDesc::new(USize2::new(4, 4), ColorFormat::MONO_F32),
        ramp.iter().flat_map(|v| v.to_ne_bytes()).collect(),
    )
    .unwrap();
    let stretch_of = |store: &PreviewStore| match &store.entries[&node] {
        StoredContent::Image(image) => Ok(image.stretch),
        StoredContent::Unstretched(unstretched) => Err(unstretched.stretch),
        other => panic!("{other:?} keeps no image"),
    };

    store.publish(
        node,
        DynamicValue::from_custom(Image::from(ramp)),
        DisplayStretch::Linear,
    );
    store.settle(&mut arena.assets());
    let published = store.publishes();
    let auto = document_with_display(node, DisplayStretch::Auto);
    store.reconcile(&auto);
    assert_eq!(store.publishes(), published + 1, "the move converts again");
    store.reconcile(&auto);
    assert_eq!(store.publishes(), published + 1, "converting, it waits");
    store.settle(&mut arena.assets());
    store.reconcile(&auto);
    assert_eq!(
        store.publishes(),
        published + 1,
        "current, it queues nothing"
    );
    assert_eq!(stretch_of(&store), Ok(DisplayStretch::Auto));

    store.publish(
        node,
        test_internals::image_value(USize2::new(4, 4), ColorFormat::MONO_F32),
        DisplayStretch::Auto,
    );
    store.settle(&mut arena.assets());
    assert_eq!(stretch_of(&store), Err(DisplayStretch::Auto));
    assert!(matches!(
        store.entries[&node].message(),
        Some(PreviewMessage::Failure(DrawablePreviewError::Stretch(_)))
    ));
    store.reconcile(&document_with_display(node, DisplayStretch::Linear));
    store.settle(&mut arena.assets());
    assert_eq!(stretch_of(&store), Ok(DisplayStretch::Linear));
}

/// Previews of one document, each 64 × 32 with its full texture asked for and landed when shown
/// alone: 64 · 32 · 4 = 8192 bytes.
#[derive(Debug)]
struct ShownPreviews {
    arena: Harness,
    store: PreviewStore,
    document: Document,
    nodes: [ProgramId; 4],
}

impl ShownPreviews {
    const FULL_BYTES: usize = 64 * 32 * 4;

    fn new() -> Self {
        let mut fixture = DocumentFixture::default();
        let func = preview_func::func();
        let mut nodes = [(); 4].map(|()| ProgramId::from(fixture.add(&func)));
        // The order the store takes previews viewed at one sync in.
        nodes.sort();
        let arena = Harness::builder(UVec2::ONE)
            .shaper(TextShaper::mono())
            .build();
        let mut store = PreviewStore::new(wake::internals::noop());
        for node in nodes {
            let value = test_internals::image_value(USize2::new(64, 32), ColorFormat::RGB_U8);
            store.publish(node, value, DisplayStretch::Linear);
        }
        store.settle(&mut arena.assets());
        Self {
            arena,
            store,
            document: fixture
                .with_tab(TabRef::Viewer(ViewTarget::Active))
                .document,
            nodes,
        }
    }

    /// Show preview `idx` in the one viewer, and hold the full textures to `bytes_max`.
    fn show(&mut self, idx: usize, bytes_max: usize) {
        self.document
            .workspace_mut()
            .set_active_preview(Some(self.nodes[idx]));
        self.sync(bytes_max);
        self.store.convert_viewed(&self.document);
        self.store.settle(&mut self.arena.assets());
        self.sync(bytes_max);
    }

    fn sync(&mut self, bytes_max: usize) {
        self.store.reconcile(&self.document);
        self.store.free_full(bytes_max);
    }

    fn ready(&self) -> [bool; 4] {
        self.nodes.map(|node| {
            let image = self.store.entries[&node].image();
            image.expect("each node shows an image").is_full_ready()
        })
    }
}

/// The full textures last viewed stay within the bound, so a viewer flips between two previews with
/// no conversion; past it the least recently viewed goes. One byte under two textures holds one.
#[test]
fn the_full_textures_viewed_last_stay_within_the_bound() {
    let two = 2 * ShownPreviews::FULL_BYTES;
    for (shown, bytes_max, ready) in [
        (&[0, 1][..], two, [true, true, false, false]),
        (&[0, 1], two - 1, [false, true, false, false]),
        (&[0, 1, 2], two, [false, true, true, false]),
        (&[0, 1, 0, 2], two, [true, false, true, false]),
    ] {
        let mut previews = ShownPreviews::new();
        for &idx in shown {
            previews.show(idx, bytes_max);
        }
        assert_eq!(previews.ready(), ready, "{shown:?} in {bytes_max}");
    }

    // Three on screen all stay past the bound, and go once they are behind.
    let mut previews = ShownPreviews::new();
    let mut fixture = DocumentFixture {
        document: mem::take(&mut previews.document),
        ..DocumentFixture::default()
    };
    for node in &previews.nodes[..3] {
        fixture = fixture.with_tab_beside(TabRef::Viewer(ViewTarget::Node(*node)));
    }
    previews.document = fixture.document;
    previews.store.convert_viewed(&previews.document);
    previews.store.settle(&mut previews.arena.assets());
    previews.sync(two);
    assert_eq!(previews.ready(), [true, true, true, false]);
    *previews.document.workspace_mut() = Workspace::default();
    previews.sync(two);
    assert_eq!(previews.ready(), [false, true, true, false]);
}

/// A full raster that converts for a viewer closed meanwhile is dropped where it waits, and one
/// already converted lands nowhere once its texture was let go; the image converts again when it is
/// viewed again. A removed value takes its waiting conversion with it.
#[test]
fn a_conversion_no_viewer_waits_for_is_dropped() {
    let mut previews = ShownPreviews::new();
    let node = previews.nodes[0];
    let full = |previews: &ShownPreviews| match &previews.store.entries[&node] {
        StoredContent::Image(image) => match image.full {
            FullTexture::Unasked => "unasked",
            FullTexture::Converting => "converting",
            FullTexture::Held(_) => "texture",
            FullTexture::Failed(_) => "failed",
        },
        other => panic!("{other:?} is no image"),
    };
    previews
        .document
        .workspace_mut()
        .set_active_preview(Some(node));
    previews.store.reconcile(&previews.document);
    previews.store.convert_viewed(&previews.document);
    let converted = previews.store.next_converted();
    previews.store.reconcile(&previews.document);
    assert_eq!(full(&previews), "converting", "still viewed");

    previews.document.workspace_mut().set_active_preview(None);
    previews.sync(0);
    assert_eq!(full(&previews), "unasked", "its texture was let go");
    previews
        .store
        .accept(&mut previews.arena.assets(), converted);
    assert_eq!(full(&previews), "unasked", "so its raster lands nowhere");

    previews.show(0, usize::MAX);
    assert_eq!(
        full(&previews),
        "texture",
        "viewed again, it converts again"
    );
}

/// Names the thread that drops it.
#[derive(Debug)]
struct DropProbe(mpsc::Sender<String>);

impl Drop for DropProbe {
    fn drop(&mut self) {
        let name = thread::current().name().unwrap_or("unnamed").to_owned();
        self.0.send(name).ok();
    }
}

/// Holds the converter thread at its conversion until the test lets it go.
#[derive(Debug)]
struct Gate(Mutex<mpsc::Receiver<()>>);

impl fmt::Display for DropProbe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("probe")
    }
}

impl fmt::Display for Gate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let opened = self.0.lock_unpoisoned();
        opened.recv_timeout(WAIT).expect("the test opens the gate");
        f.write_str("gate")
    }
}

impl CustomValue for DropProbe {
    fn custom_type_id(&self) -> CustomTypeId {
        CustomTypeId::literal("daecec01-3c40-48f7-8b4e-5d27e984a8d7")
    }
}

impl CustomValue for Gate {
    fn custom_type_id(&self) -> CustomTypeId {
        CustomTypeId::literal("435a0e22-a6a3-4393-9f0e-1e89645045fc")
    }
}

/// No image is freed on the frame that lets it go: the converter thread drops the source of a card
/// that is replaced, refused, removed, cleared or swept, and of a waiting conversion that a newer
/// one replaces or a removal drops, and a value that shows nowhere as it comes in.
#[test]
fn what_the_store_lets_go_is_freed_on_the_converter_thread() {
    type LetGo = fn(&mut PreviewStore, &mut Assets, ProgramId);

    let arena = Harness::builder(UVec2::ONE)
        .shaper(TextShaper::mono())
        .build();
    let node = ProgramId::from(NodeId::unique());
    let (dropped, names) = mpsc::channel();
    let kept = || Card::Unstretched {
        error: DrawablePreviewError::EdgeTooLong {
            size: USize2::new(1, 1),
        },
        source: DynamicValue::from_custom(DropProbe(dropped.clone())),
        stretch: DisplayStretch::Linear,
    };
    let freed_on = |what: &str| {
        let name = names.recv_timeout(WAIT);
        assert_eq!(name.as_deref(), Ok("preview"), "{what}");
    };

    let ways: [(&str, LetGo); 4] = [
        ("replaced", |store, ui, node| {
            store.land_converted(ui, node, Card::Text("7".to_owned()));
        }),
        ("removed", |store, _, node| store.remove(node)),
        ("cleared", |store, _, _| store.clear()),
        ("swept", |store, _, _| store.reconcile(&Document::default())),
    ];
    let mut store = PreviewStore::new(wake::internals::noop());
    for (way, let_go) in ways {
        store.land_converted(&mut arena.assets(), node, kept());
        assert!(
            names.try_recv().is_err(),
            "{way}: the card holds its source"
        );
        let_go(&mut store, &mut arena.assets(), node);
        freed_on(way);
    }

    let refused = Converted {
        program_id: ProgramId::from(NodeId::unique()),
        ticket: Ticket::default(),
        outcome: Outcome::Card(kept()),
    };
    store.accept(&mut arena.assets(), refused);
    freed_on("refused");

    let probe = || DynamicValue::from_custom(DropProbe(dropped.clone()));
    let nowhere = ValueNews {
        evicted: Vec::new(),
        published: vec![(node, probe())],
        unshown: vec![probe()],
    };
    store.take(nowhere, &Document::default());
    freed_on("of a node the document lacks");
    freed_on("of a program that went");

    // The first conversion holds the thread, so the next ones wait.
    let (open, opened) = mpsc::channel();
    let gate = DynamicValue::from_custom(Gate(Mutex::new(opened)));
    let other = ProgramId::from(NodeId::unique());
    store.publish(node, gate, DisplayStretch::Linear);
    let waiting = |store: &PreviewStore| store.conversions.jobs().waiting();
    while waiting(&store) > 0 {
        thread::yield_now();
    }
    store.publish(node, probe(), DisplayStretch::Linear);
    let number = DynamicValue::Static(ConstValue::Int(7));
    store.publish(node, number, DisplayStretch::Linear);
    store.publish(other, probe(), DisplayStretch::Linear);
    store.remove(other);
    assert_eq!(waiting(&store), 1);
    assert!(names.try_recv().is_err(), "nothing is freed on the frame");
    open.send(()).unwrap();
    freed_on("replaced while it waited");
    freed_on("removed while it waited");
    assert!(names.try_recv().is_err());
}

/// Lands what converted and uploaded, as `App` does once a frame, and starts the full
/// texture of what `document` views.
#[derive(Debug)]
struct StoreApp<'a> {
    assets: Assets,
    store: &'a mut PreviewStore,
    document: &'a Document,
    converted: Option<Converted>,
}

impl App for StoreApp<'_> {
    type Action = UiAction;

    fn update(
        &mut self,
        _: &Window,
        _: vec::Drain<'_, Self::Action>,
        _: &mut Commands<Self::Action>,
    ) {
        if let Some(converted) = self.converted.take() {
            self.store.accept(&mut self.assets, converted);
        }
        self.store.land(&mut self.assets);
        self.store.convert_viewed(self.document);
    }

    fn record(&self, frame: Frame<'_, UiAction>) {
        frame.begin(WindowSettings::default());
    }
}

/// A full texture uploads a share a frame, the thumbnail standing over it at its size, and is the
/// image's once whole: 2048 × 2560 RGBA8 is 20 MiB, so at 8 MiB a frame it lands in the third. With
/// the device lost after the first, the second frame converts the card again, the third lands it
/// and asks for the full texture, and that takes the next three.
#[test]
fn a_full_texture_uploads_over_several_frames_and_survives_a_lost_device() {
    let size = USize2::new(2048, 2560);
    for loss in [false, true] {
        let node = ProgramId::from(NodeId::unique());
        let first = isolated_headless_test_gpu();
        let mut host = OffscreenHost::builder(first.handles()).actions().build();
        let mut target = first.target("darkroom.test.preview_store.full", UVec2::splat(8));
        let mut store = PreviewStore::new(wake::internals::noop());
        store.publish(
            node,
            test_internals::image_value(size, ColorFormat::RGB_U8),
            DisplayStretch::Linear,
        );
        store.settle(&mut host.assets());
        let document = viewing(node);
        store.convert_viewed(&document);

        let mut frames = Vec::new();
        for frame in 0..6 {
            if loss && frame == 1 {
                first.lose();
                let second = headless_test_gpu();
                host.recover(second.handles());
                target = second.target("darkroom.test.preview_store.full", UVec2::splat(8));
            }
            // Each conversion ends before the next frame, so the frames count uploads alone.
            let converts = !store.conversions.is_empty()
                || matches!(
                    store.entries[&node].image().unwrap().full,
                    FullTexture::Converting
                );
            let mut app = StoreApp {
                assets: host.assets(),
                converted: converts.then(|| store.next_converted()),
                store: &mut store,
                document: &document,
            };
            host.frame(target.as_target(), &mut app);
            let image = store.entries[&node].image().expect("the image stays");
            let view = image.full().expect("it fits");
            assert_eq!(view.texels, UVec2::new(2048, 2560));
            let ready = !view.is_coming;
            assert_eq!(store.in_flight(), !ready, "loss {loss}, frame {frame}");
            frames.push(ready);
        }
        let landing = if loss { 5 } else { 2 };
        let expected: Vec<bool> = (0..6).map(|frame| frame >= landing).collect();
        assert_eq!(frames, expected, "loss {loss}");
    }
}
