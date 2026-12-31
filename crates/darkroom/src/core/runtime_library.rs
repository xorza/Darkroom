//! The ephemeral runtime registry shared by every frontend.

use std::sync::Arc;

use lens::{MlModelPaths, astro_library, fs_watch_library, image_library, random_library};
use lumos::OnnxRuntime;
use scenarium::{Library as ScenariumLibrary, LibraryBuilder};
use scenarium::{math_library, system_library, worker_events_library};

use crate::core::preview_func;
use crate::core::view_tap;
use crate::core::worker_outbox::WorkerOutbox;

#[derive(Debug)]
pub(crate) struct RuntimeLibrary {
    /// The registry as last composed, replaced whole on a recompose.
    cur: ScenariumLibrary,
    /// [`Self::cur`] and the func of a view tap, which no list shows.
    of_runs: ScenariumLibrary,
    model_paths: MlModelPaths,
    /// Kept across recomposes, as a process starts one.
    onnx: OnnxRuntime,
    /// Where the preview func's lambda publishes. Captured by every recomposed snapshot, so values
    /// in flight survive a rebuild.
    outbox: Arc<WorkerOutbox>,
}

impl RuntimeLibrary {
    pub(crate) fn new(model_paths: &MlModelPaths, outbox: Arc<WorkerOutbox>) -> Self {
        let onnx = OnnxRuntime::default();
        Self {
            cur: compose(model_paths, &onnx, &outbox).build(),
            of_runs: with_taps(compose(model_paths, &onnx, &outbox), &outbox),
            model_paths: model_paths.clone(),
            onnx,
            outbox,
        }
    }

    pub(crate) fn set_ml_model_paths(&mut self, paths: &MlModelPaths) {
        if self.model_paths == *paths {
            return;
        }
        self.model_paths.clone_from(paths);
        self.recompose();
    }

    fn recompose(&mut self) {
        let compose = || compose(&self.model_paths, &self.onnx, &self.outbox);
        let (cur, of_runs) = (compose().build(), with_taps(compose(), &self.outbox));
        (self.cur, self.of_runs) = (cur, of_runs);
    }

    pub(crate) const fn cur(&self) -> &ScenariumLibrary {
        &self.cur
    }

    /// The registry a run compiles against.
    pub(crate) const fn of_runs(&self) -> &ScenariumLibrary {
        &self.of_runs
    }
}

fn with_taps(mut library: LibraryBuilder, outbox: &Arc<WorkerOutbox>) -> ScenariumLibrary {
    view_tap::register(&mut library, Arc::clone(outbox));
    library.build()
}

fn compose(
    model_paths: &MlModelPaths,
    onnx: &OnnxRuntime,
    outbox: &Arc<WorkerOutbox>,
) -> LibraryBuilder {
    let mut library = LibraryBuilder::default();
    preview_func::register(&mut library, Arc::clone(outbox));
    library.merge(math_library());
    library.merge(system_library());
    library.merge(worker_events_library());
    library.merge(fs_watch_library());
    library.merge(random_library());
    library.merge(image_library());
    library.merge(astro_library(model_paths, onnx));
    library
}

#[cfg(feature = "internals")]
pub(crate) mod internals {
    use std::sync::Arc;

    use lens::MlModelPaths;

    use crate::core::runtime_library::RuntimeLibrary;

    impl RuntimeLibrary {
        /// The editor's library with no model set, whose previews nobody reads.
        pub(crate) fn stock() -> Self {
            Self::new(&MlModelPaths::default(), Arc::default())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use lens::{MlModelPaths, astro_library, fs_watch_library, image_library, random_library};
    use lumos::OnnxRuntime;
    use scenarium::{
        Binding, DataType, GraphId, GraphSet, InputPort, LibraryBuilder, math_library,
        system_library, worker_events_library,
    };

    use crate::core::runtime_library::compose;

    /// Every shipped func and type id is distinct across the merged libraries: `merge` refuses a
    /// repeated id, and the counts show none was dropped. Saved graphs bind to the ids, so a
    /// collision would load one node as another.
    #[test]
    fn every_func_and_type_id_is_unique_across_the_libraries() {
        let paths = MlModelPaths::default();
        let parts = [
            math_library(),
            system_library(),
            worker_events_library(),
            fs_watch_library(),
            random_library(),
            image_library(),
            astro_library(&paths, &OnnxRuntime::default()),
        ];
        let library = compose(&paths, &OnnxRuntime::default(), &Arc::default()).build();
        let (preview, display) = (1, 1);
        assert_eq!(
            library.iter().count(),
            preview + parts.iter().map(LibraryBuilder::func_count).sum::<usize>()
        );
        assert_eq!(
            library.type_count(),
            display + parts.iter().map(LibraryBuilder::type_count).sum::<usize>()
        );
    }

    /// Every type name a person reads is Title Case: each word starts with a capital or a digit
    /// and none holds a lower-case letter before a capital, the mark of a Rust identifier.
    /// Checked: built-ins, custom and enum types, and every file kind a port takes.
    #[test]
    fn every_type_name_is_title_case() {
        let library = compose(
            &MlModelPaths::default(),
            &OnnxRuntime::default(),
            &Arc::default(),
        )
        .build();
        let ports = library.iter().flat_map(|func| {
            let inputs = func.inputs().iter().map(|input| input.data_type);
            inputs.chain(func.outputs().iter().map(|output| output.data_type))
        });
        let mut names: Vec<&str> = [
            DataType::Any,
            DataType::Float,
            DataType::Int,
            DataType::Bool,
            DataType::String,
            DataType::Dir,
        ]
        .into_iter()
        .chain(library.data_types().iter().copied())
        .chain(ports)
        .map(|data_type| library.type_name(data_type))
        .collect();
        names.sort_unstable();
        names.dedup();
        assert!(names.contains(&"Integer"), "{names:?}");
        assert!(names.contains(&"Image"), "{names:?}");
        let title_case = |name: &str| {
            name.split(' ').all(|word| {
                let starts = word
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit());
                let hump = word
                    .chars()
                    .zip(word.chars().skip(1))
                    .any(|(a, b)| a.is_lowercase() && b.is_uppercase());
                starts && !hump
            })
        };
        let broken: Vec<&str> = names.into_iter().filter(|name| !title_case(name)).collect();
        assert_eq!(broken, Vec::<&str>::new());
    }

    /// Every constant an input starts with is one the input takes, its span and its type's
    /// picks included, so setting it is no edit the document refuses: held to what a graph admits, for
    /// each input of the library.
    #[test]
    fn every_input_takes_the_constant_it_starts_with() {
        let library = compose(
            &MlModelPaths::default(),
            &OnnxRuntime::default(),
            &Arc::default(),
        )
        .build();
        let mut started = 0;
        for func in &library {
            let mut graphs = GraphSet::default();
            let node_id = graphs.main_mut().add_func_node(func);
            let scope = graphs.scope(&library, GraphId::Main);
            for input in func.inputs() {
                let Some(start) = library.default_const(input) else {
                    continue;
                };
                started += 1;
                let port = InputPort::new(node_id, input.id);
                let admitted =
                    graphs
                        .main()
                        .admit_bind(scope, port, &Binding::Const(start.clone()));
                assert_eq!(
                    admitted,
                    Ok(()),
                    "{}.{}: {start:?}",
                    func.name(),
                    input.name
                );
            }
        }
        assert!(started > 100, "the library's inputs were walked: {started}");
    }

    /// No input of the library declares a model path default: a new ML node starts at the empty
    /// path its pick button fills. One set in the preferences binds into a new node.
    #[test]
    fn a_set_model_path_is_a_default_and_an_unset_one_is_none() {
        let path_defaults = |paths: &MlModelPaths| -> Vec<PathBuf> {
            let library = compose(paths, &OnnxRuntime::default(), &Arc::default()).build();
            library
                .iter()
                .flat_map(|func| func.inputs().iter())
                .filter_map(|input| {
                    input
                        .default_value
                        .as_ref()?
                        .as_fs_path()
                        .map(PathBuf::from)
                })
                .collect()
        };
        assert_eq!(
            path_defaults(&MlModelPaths::default()),
            Vec::<PathBuf>::new()
        );
        let denoise = PathBuf::from("/models/denoise.onnx");
        let paths = MlModelPaths {
            denoise: Some(denoise.clone()),
            star_removal: None,
        };
        assert_eq!(path_defaults(&paths), [denoise]);
    }
}
