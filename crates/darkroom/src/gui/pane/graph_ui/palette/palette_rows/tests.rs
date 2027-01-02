use scenarium::{FuncId, GraphSet, Library, internals};

use crate::core::shared_library::SharedLibrary;
use crate::gui::pane::graph_ui::palette::palette_row::{PaletteRow, PaletteSources};
use crate::gui::pane::graph_ui::palette::palette_rows::{Listing, PaletteRows, Rank, name_matches};

/// Four rows over three categories, out of order and mixed case, so the fold and the raw-order
/// fallback both fire.
fn library() -> Library {
    let mut library = Library::default();
    for spec in ["Zoom/crop", "blur/Sharpen", "Blur/gaussian", "blur/box"] {
        let (category, name) = spec.split_once('/').unwrap();
        library.add(
            internals::stub_func(FuncId::unique(), name)
                .category(category)
                .build(),
        );
    }
    library
}

/// The kept runs as `(category of the first row, row names)`, refiltered by `query_lc` into one
/// `PaletteRows` the whole test reuses.
fn shape(
    rows: &mut PaletteRows,
    library: &Library,
    query_lc: &str,
    category: Option<&str>,
) -> Vec<(String, Vec<String>)> {
    let graphs = GraphSet::default();
    let shared = SharedLibrary::default();
    let sources = PaletteSources {
        library,
        graphs: &graphs,
        shared: &shared,
    };
    rows.refilter(
        sources,
        library.iter().map(|func| PaletteRow::Func(func.id())),
        query_lc,
        category,
        None,
    );
    rows.runs()
        .map(|(_, run)| {
            let entries: Vec<_> = run
                .iter()
                .map(|listed| listed.row.entry(sources).unwrap())
                .collect();
            (
                entries[0].category.to_owned(),
                entries.iter().map(|e| e.name.to_owned()).collect(),
            )
        })
        .collect()
}

fn owned(runs: &[(&str, &[&str])]) -> Vec<(String, Vec<String>)> {
    runs.iter()
        .map(|(category, names)| {
            (
                (*category).to_owned(),
                names.iter().map(|name| (*name).to_owned()).collect(),
            )
        })
        .collect()
}

/// With no query the kept order is the layout: categories folded-alphabetically, rows the same
/// inside each, every category one contiguous run under its caption. With one, the matches are one
/// run with no caption. Each filtering replaces the last whole.
#[test]
fn no_query_groups_by_category_and_a_query_lists_one_run() {
    let library = library();
    let mut rows = PaletteRows::default();

    // "Blur" and "blur" fold alike, so they sort adjacently, and stay two runs because the
    // fallback orders them by the raw name.
    assert_eq!(
        shape(&mut rows, &library, "", None),
        owned(&[
            ("Blur", &["gaussian"]),
            ("blur", &["box", "Sharpen"]),
            ("Zoom", &["crop"]),
        ]),
        "no query lists every row, category-major then name",
    );
    assert_eq!(rows.listing(), Listing::Grouped);

    // A query only the categories carry keeps their rows whatever they are named, as one run.
    assert_eq!(
        shape(&mut rows, &library, "blur", None),
        owned(&[("Blur", &["gaussian", "box", "Sharpen"])]),
        "a category match keeps its rows, category then name",
    );
    assert_eq!(rows.listing(), Listing::Ranked);
    assert_eq!(
        shape(&mut rows, &library, "box", None),
        owned(&[("blur", &["box"])]),
        "a name match keeps the row alone",
    );
    assert!(
        shape(&mut rows, &library, "nothing", None).is_empty(),
        "a query nothing carries lists no run at all",
    );
    assert_eq!(rows.len(), 0);
}

/// A query ranks the matches: a name that starts with it, then a name a word of which does, then a
/// name that holds it, then a category, then a description; a tie sorts by category, then name.
/// "stre" puts Stream before Auto Stretch before Build Stretch Config, then the Contrast row whose
/// description says "stretch".
#[test]
fn a_query_ranks_name_start_then_word_start_then_name_then_category_then_description() {
    let mut library = Library::default();
    for (name, category, description) in [
        ("Contrast", "Image", "Linear stretch of the levels"),
        ("Build Stretch Config", "Astro", ""),
        ("Auto Stretch", "Astro", ""),
        ("Stream", "System", ""),
        ("Restretch", "Image", ""),
        ("Blur", "Restricted", ""),
    ] {
        let func = internals::stub_func(FuncId::unique(), name).category(category);
        let func = if description.is_empty() {
            func
        } else {
            func.description(description)
        };
        library.add(func.build());
    }
    let mut rows = PaletteRows::default();
    assert_eq!(
        shape(&mut rows, &library, "stre", None),
        owned(&[(
            "System",
            &[
                "Stream",
                "Auto Stretch",
                "Build Stretch Config",
                "Restretch",
                "Contrast",
            ]
        )]),
    );
    let ranks: Vec<Rank> = ["Stream", "Auto Stretch", "Restretch", "Blur", "Contrast"]
        .map(|name| {
            let func = library.iter().find(|func| func.name() == name).unwrap();
            let sources = PaletteSources {
                library: &library,
                graphs: &GraphSet::default(),
                shared: &SharedLibrary::default(),
            };
            let entry = PaletteRow::Func(func.id()).entry(sources).unwrap();
            Rank::of(entry, "re").expect("each matches")
        })
        .into();
    assert_eq!(
        ranks,
        [
            Rank::Name,
            Rank::Name,
            Rank::NameStart,
            Rank::Category,
            Rank::Description,
        ],
        "\"re\": inside Stream and Stretch; Restretch starts with it; Restricted is the \
         category's; the levels are the description's"
    );
}

/// A picked category lists its matches alone, while the categories stay those of every match, in
/// their order; one with no match lists every category's.
#[test]
fn a_category_narrows_the_matches_and_leaves_the_categories() {
    let library = library();
    let mut rows = PaletteRows::default();
    let ranked = Listing::Ranked;
    let one = Listing::OneCategory;
    let all: &[&str] = &["Blur", "blur", "Zoom"];
    let grouped: &[(&str, &[&str])] = &[
        ("Blur", &["gaussian"]),
        ("blur", &["box", "Sharpen"]),
        ("Zoom", &["crop"]),
    ];
    for (query, category, runs, categories, listing) in [
        (
            "",
            Some("blur"),
            &[("blur", &["box", "Sharpen"][..])][..],
            all,
            one,
        ),
        ("", Some("gone"), grouped, all, Listing::Grouped),
        // "Sharpen" and "crop" hold an "r", and "Blur" does in its two categories.
        ("r", Some("Zoom"), &[("Zoom", &["crop"])], all, one),
        ("box", None, &[("blur", &["box"])], &["blur"], ranked),
        (
            "box",
            Some("Zoom"),
            &[("blur", &["box"])],
            &["blur"],
            ranked,
        ),
    ] {
        let case = format!("{query:?} in {category:?}");
        assert_eq!(
            shape(&mut rows, &library, query, category),
            owned(runs),
            "{case}"
        );
        assert_eq!(rows.listing(), listing, "{case}");
        let (graphs, shared) = (GraphSet::default(), SharedLibrary::default());
        let sources = PaletteSources {
            library: &library,
            graphs: &graphs,
            shared: &shared,
        };
        let named: Vec<&str> = rows
            .categories()
            .iter()
            .map(|row| row.entry(sources).unwrap().category)
            .collect();
        assert_eq!(named, categories, "{case}");
    }
}

#[test]
fn name_matches_is_case_insensitive_substring_with_empty_query_wildcard() {
    assert!(name_matches("Gaussian Blur", ""));
    assert!(name_matches("", ""));
    // Case-insensitive substring anywhere in the name; the query arrives lowercased.
    assert!(name_matches("Gaussian Blur", "blur"));
    assert!(name_matches("Gaussian Blur", "gauss"));
    assert!(name_matches("Gaussian Blur", "an bl"));
    assert!(!name_matches("Gaussian Blur", "sharpen"));
    assert!(!name_matches("Blur", "blurry"));
    // A non-lowercased query never matches a lowercased name, on both sides of the ASCII fast
    // path.
    assert!(!name_matches("blur", "BLUR"));
    assert!(!name_matches("Grün", "GRÜN"));
    assert!(name_matches("Grün", "grün"));
    assert!(name_matches("Ölfilter", "ölfil"));
    assert!(!name_matches("Grün", "grun"));
    assert!(!name_matches("Blur", "blür"));
    // The name folds `char` by `char`, as the query did: a final capital sigma folds to `σ` on
    // both sides, where a whole-string fold would turn the name's into `ς` and miss a query typed
    // in capitals.
    assert!(name_matches("ΟΔΟΣ", "οδοσ"));
    assert!(name_matches("ΜΕΓΑΛΟΣ ΔΡΟΜΟΣ", "λοσ δρ"));
}

/// The document's compounds list under their own category, by name, and one no node places says
/// it is unused.
#[test]
fn the_documents_compounds_list_and_an_unused_one_is_marked() {
    use scenarium::{Compound, CompoundId, GraphId, Interface, Node};

    let library = library();
    let mut graphs = GraphSet::default();
    let [used, unused] = [1, 2].map(CompoundId::from_u128);
    graphs.insert_compound(used, Compound::new("Denoise", Interface::default()));
    graphs.insert_compound(unused, Compound::new("Calibrate", Interface::default()));
    let instance = Node::instance(used);
    graphs.graph_mut(GraphId::Main).add(instance);
    let shared = SharedLibrary::default();
    let sources = PaletteSources {
        library: &library,
        graphs: &graphs,
        shared: &shared,
    };
    let offered = [(used, true), (unused, false)]
        .into_iter()
        .map(|(id, used)| PaletteRow::Compound { id, used });
    let mut rows = PaletteRows::default();
    rows.refilter(sources, offered, "", None, None);
    let listed: Vec<(String, String, Option<String>)> = rows
        .runs()
        .flat_map(|(_, run)| run.iter().map(|listed| listed.row.entry(sources).unwrap()))
        .map(|entry| {
            (
                entry.category.to_owned(),
                entry.name.to_owned(),
                entry.note.map(str::to_owned),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            (
                "Compounds".to_owned(),
                "Calibrate".to_owned(),
                Some("unused".to_owned())
            ),
            ("Compounds".to_owned(), "Denoise".to_owned(), None),
        ]
    );
}

/// A dropped wire lists one row for each port of an entry that takes it, in declared order: an
/// `Int` output lands on `Mix`'s `Int` and `Any` inputs, not its `String` one nor any of `Text`'s;
/// a `String` input is fed by `Name`'s `String` output alone, a const-only one by none. A pick's
/// wire lands on the port its row names.
#[test]
fn a_dropped_wire_lists_the_ports_that_take_it() {
    use scenarium::{
        Binding, DataType, InputDecl, InputPort, NodeId, OutputDecl, OutputPort, PortId,
    };

    use crate::core::edit::graph_intent::GraphIntent;
    use crate::gui::pane::graph_ui::palette::dropped_end::DroppedEnd;

    let mut library = Library::default();
    library.add(
        internals::stub_func(FuncId::unique(), "Mix")
            .input(1, InputDecl::required("A", DataType::Int))
            .input(2, InputDecl::required("B", DataType::String))
            .input(3, InputDecl::required("C", DataType::Any))
            .output(1, OutputDecl::new("Sum", DataType::Int))
            .build(),
    );
    library.add(
        internals::stub_func(FuncId::unique(), "Text")
            .input(1, InputDecl::required("S", DataType::String))
            .build(),
    );
    library.add(
        internals::stub_func(FuncId::unique(), "Name")
            .output(1, OutputDecl::new("Out", DataType::String))
            .build(),
    );
    let (graphs, shared) = (GraphSet::default(), SharedLibrary::default());
    let sources = PaletteSources {
        library: &library,
        graphs: &graphs,
        shared: &shared,
    };
    let listed = |dropped: DroppedEnd<'_>| {
        let mut rows = PaletteRows::default();
        rows.refilter(
            sources,
            library.iter().map(|func| PaletteRow::Func(func.id())),
            "",
            None,
            Some(dropped),
        );
        rows.runs()
            .flat_map(|(_, run)| run.iter().copied())
            .map(|listed| {
                let entry = listed.row.entry(sources).unwrap();
                let landing = listed.landing.expect("a dropped wire's row lands");
                format!(
                    "{} > {}",
                    entry.name,
                    dropped.landing_name(entry.ports, landing)
                )
            })
            .collect::<Vec<_>>()
    };

    let source = OutputPort::new(NodeId::from_u128(1), PortId::new(1));
    let int_output = OutputDecl::new("x", DataType::Int);
    let from_output = DroppedEnd::Output {
        source,
        decl: &int_output,
        is_const: false,
    };
    assert_eq!(listed(from_output), ["Mix > A", "Mix > C"]);

    let target = InputPort::new(NodeId::from_u128(1), PortId::new(1));
    let string_input = InputDecl::required("in", DataType::String);
    let from_input = DroppedEnd::Input {
        target,
        decl: &string_input,
    };
    assert_eq!(listed(from_input), ["Name > Out"]);
    let const_only = InputDecl::required("in", DataType::String).const_only();
    let from_const_only = DroppedEnd::Input {
        target,
        decl: &const_only,
    };
    assert_eq!(listed(from_const_only), Vec::<String>::new());

    let node_id = NodeId::from_u128(2);
    let landing = PortId::new(3);
    assert!(matches!(
        from_output.wire(node_id, landing),
        GraphIntent::SetInput { input, to: Some(Binding::Wire(wired)) }
            if input == InputPort::new(node_id, PortId::new(3)) && wired == source
    ));
    assert!(matches!(
        from_input.wire(node_id, landing),
        GraphIntent::SetInput { input, to: Some(Binding::Wire(wired)) }
            if input == target && wired == OutputPort::new(node_id, PortId::new(3))
    ));
}
