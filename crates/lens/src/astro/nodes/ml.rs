//! ONNX-backed denoise and star-removal nodes.

use std::path::{Path, PathBuf};
use std::{io, mem};

use common::{FileIdentity, fs};
use lumos::{MlDenoise, MlError, OnnxModel, OnnxRuntime, RemoveStars};
use scenarium::{
    AnyState, ConstValue, DataType, DynamicValue, FileKind, FileKindId, FileMode, Func, FuncId,
    InputDecl, Invocation, InvokeError, InvokeResult, LibraryBuilder, OutputDecl, async_lambda,
};

use crate::astro::nodes::ml_model::MlModelPaths;
use crate::astro::nodes::runtime;
use crate::blocking;
use crate::image::{IMAGE_DATA_TYPE, Image};

const DENOISE_FUNC_ID: FuncId = FuncId::literal("ace786f9-8a02-4ed1-93a0-ad67bf0680f8");
const STAR_REMOVAL_FUNC_ID: FuncId = FuncId::literal("60c31a76-eed4-467c-9ba3-5c89d294a91b");

/// ONNX model files.
const ONNX_MODEL_FILE: FileKindId = FileKindId::literal("5bea0866-9834-4ddd-be25-4c4c5fe6d3c5");

pub(crate) fn register(
    library: &mut LibraryBuilder,
    model_paths: &MlModelPaths,
    onnx: &OnnxRuntime,
) {
    library.add_file_kind(ONNX_MODEL_FILE, FileKind::new("ONNX Model", ["onnx"]));
    register_denoise(library, model_paths.denoise.as_deref(), onnx.clone());
    register_star_removal(library, model_paths.star_removal.as_deref(), onnx.clone());
}

fn register_denoise(library: &mut LibraryBuilder, model_path: Option<&Path>, onnx: OnnxRuntime) {
    library.add(
        Func::builder(
            DENOISE_FUNC_ID,
            "ML Denoise",
            async_lambda!(move |Invocation { ctx, inputs, outputs, state, .. }| {
                cancel = ctx.cancel_flag(),
                onnx = onnx.clone(),
            } => {
                debug_assert_eq!(inputs.len(), 2);
                debug_assert_eq!(outputs.len(), 1);
                let path = PathBuf::from(inputs[1].required_fs_path());
                let mut image = runtime::take_planes(0, mem::take(&mut inputs[0]))?;
                let load = move |bytes: &[u8]| denoise(&onnx, bytes);
                let output = run_model(state, path, load, move |model: &mut MlDenoise| {
                    model.apply(&mut image, &cancel).map(|()| image)
                })
                .await?;
                outputs[0] = DynamicValue::from_custom(Image::from(output));
                Ok(())
            }),
        )
        .revision(2)
        .description("Denoises a stretched image with an ONNX model (DeepSNR).")
        .category("Astro")
        .pure()
        .input(1, Image::input("Image"))
        .input(2, model_input("Model", model_path))
        .output(
            1,
            OutputDecl::new("Image", IMAGE_DATA_TYPE).description("Processed image."),
        )
        .build(),
    );
}

fn register_star_removal(
    library: &mut LibraryBuilder,
    model_path: Option<&Path>,
    onnx: OnnxRuntime,
) {
    library.add(
        Func::builder(
            STAR_REMOVAL_FUNC_ID,
            "ML Star Removal",
            async_lambda!(move |Invocation { ctx, inputs, demand: output_demand, outputs, state, .. }| {
                cancel = ctx.cancel_flag(),
                onnx = onnx.clone(),
                need_stars = !output_demand[1].is_skip(),
            } => {
                debug_assert_eq!(inputs.len(), 2);
                debug_assert_eq!(outputs.len(), 2);
                let path = PathBuf::from(inputs[1].required_fs_path());
                let mut image = runtime::take_planes(0, mem::take(&mut inputs[0]))?;
                let load = move |bytes: &[u8]| star_removal(&onnx, bytes);
                if need_stars {
                    let result = run_model(state, path, load, move |model: &mut RemoveStars| {
                        model.split(image, &cancel)
                    })
                    .await?;
                    outputs[0] = DynamicValue::from_custom(Image::from(result.starless));
                    outputs[1] = DynamicValue::from_custom(Image::from(result.stars));
                } else {
                    let starless = run_model(state, path, load, move |model: &mut RemoveStars| {
                        model.apply(&mut image, &cancel).map(|()| image)
                    })
                    .await?;
                    outputs[0] = DynamicValue::from_custom(Image::from(starless));
                }
                Ok(())
            }),
        )
        .revision(2)
        .description(
            "Splits a stretched image into starless and stars with a StarNet ONNX model.",
        )
        .category("Astro")
        .pure()
        .input(1, Image::input("Image"))
        .input(2, model_input("Model", model_path))
        .output(
            1, OutputDecl::new("Starless", IMAGE_DATA_TYPE)
                .description("The image with stars removed."),
        )
        .output(2, OutputDecl::new("Stars", IMAGE_DATA_TYPE).description("The recovered star layer."))
        .build(),
    );
}

/// The `Model` input, which a new node fills with `default`, the model set in the preferences;
/// with none set, it starts at the type's empty path, which its pick button fills.
fn model_input(name: &str, default: Option<&Path>) -> InputDecl {
    let input = InputDecl::required(
        name,
        DataType::File {
            kind: ONNX_MODEL_FILE,
            mode: FileMode::Open,
        },
    )
    .description("ONNX model file. Its file identity participates in the node cache key.");
    match default {
        Some(path) => input.default(ConstValue::FsPath(path.display().to_string())),
        None => input,
    }
}

/// Why a node has no model to run.
#[derive(Debug, thiserror::Error)]
enum ModelError {
    #[error("the model file {} cannot be read", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Ml(#[from] MlError),
}

/// A run's failure as the node reports it; a cancel stays the run's own, so the executor reads the
/// node as stopped.
fn invoke_error(error: MlError) -> InvokeError {
    match error {
        MlError::Cancelled => InvokeError::Cancelled,
        error => InvokeError::external(error),
    }
}

fn denoise(onnx: &OnnxRuntime, model: &[u8]) -> Result<MlDenoise, MlError> {
    Ok(MlDenoise::new(OnnxModel::from_bytes(onnx, model)?))
}

fn star_removal(onnx: &OnnxRuntime, model: &[u8]) -> Result<RemoveStars, MlError> {
    Ok(RemoveStars::new(OnnxModel::from_bytes(onnx, model)?))
}

/// `op` over the model of the file at `path`, on the blocking pool. The model is `state`'s where it
/// kept one of that file as it is now, and goes back to `state` whatever `op` returns.
async fn run_model<T, R>(
    state: &mut AnyState,
    path: PathBuf,
    load: impl FnOnce(&[u8]) -> Result<T, MlError> + Send + 'static,
    op: impl FnOnce(&mut T) -> Result<R, MlError> + Send + 'static,
) -> InvokeResult<R>
where
    T: Send + 'static,
    R: Send + 'static,
{
    let kept = state.take();
    let (result, kept) = blocking::run(move || {
        let mut kept = KeptModel::current(kept, path, load)?;
        let result = op(&mut kept.model);
        Ok::<_, ModelError>((result, kept))
    })
    .await?;
    state.set(kept);
    result.map_err(invoke_error)
}

/// A model a node loaded, kept in its state between runs while the file it read stays the same: a
/// load reads 111 to 125 MiB and builds an ONNX session.
#[derive(Debug)]
struct KeptModel<T> {
    path: PathBuf,
    identity: FileIdentity,
    model: T,
}

impl<T> KeptModel<T> {
    /// `kept` while the file at `path` is the one it read, else what `load` makes of the file now,
    /// `kept` dropped first, so a node never holds two models.
    fn current(
        kept: Option<Self>,
        path: PathBuf,
        load: impl FnOnce(&[u8]) -> Result<T, MlError>,
    ) -> Result<Self, ModelError> {
        let unread = |source| ModelError::Read {
            path: path.clone(),
            source,
        };
        let identity = FileIdentity::of(&path).map_err(unread)?;
        if let Some(kept) = kept
            && kept.path == path
            && kept.identity == identity
        {
            return Ok(kept);
        }
        let model = load(&fs::read(&path).map_err(unread)?)?;
        Ok(Self {
            path,
            identity,
            model,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use common::{TempDir, fs};
    use lumos::MlError;
    use scenarium::{AnyState, InvokeError};

    use crate::astro::nodes::ml::{KeptModel, ModelError, invoke_error, run_model};

    #[test]
    fn a_cancelled_model_reports_the_run_cancelled() {
        assert!(matches!(
            invoke_error(MlError::Cancelled),
            InvokeError::Cancelled
        ));
        assert!(matches!(
            invoke_error(MlError::OutputLen { len: 1 }),
            InvokeError::External(_)
        ));
    }

    /// What a test does with a model and when, in order.
    type Log = Rc<RefCell<Vec<String>>>;

    /// A model that logs its drop, named by its file's text.
    #[derive(Debug)]
    struct Logged {
        name: String,
        log: Log,
    }

    impl Drop for Logged {
        fn drop(&mut self) {
            self.log.borrow_mut().push(format!("drop {}", self.name));
        }
    }

    /// A model is loaded once and kept while its file stays the same. A rewritten file, of another
    /// length, and a file at another path load again, each after the stale model is dropped; a file
    /// that is gone is named.
    #[test]
    fn a_kept_model_is_loaded_again_only_for_another_file() {
        let dir = TempDir::new("lens-kept-model");
        let log = Log::default();
        let current = |kept, name: &str| {
            KeptModel::current(kept, dir.join(name), |bytes| {
                let name = String::from_utf8(bytes.to_vec()).unwrap();
                log.borrow_mut().push(format!("load {name}"));
                let log = Rc::clone(&log);
                Ok(Logged { name, log })
            })
        };
        let events = || log.take();
        fs::write(dir.join("model.onnx"), b"a").unwrap();
        fs::write(dir.join("other.onnx"), b"other").unwrap();

        let kept = current(None, "model.onnx").unwrap();
        assert_eq!(events(), ["load a"]);
        let kept = current(Some(kept), "model.onnx").unwrap();
        assert!(events().is_empty());
        fs::write(dir.join("model.onnx"), b"bb").unwrap();
        let kept = current(Some(kept), "model.onnx").unwrap();
        assert_eq!(events(), ["drop a", "load bb"]);
        let kept = current(Some(kept), "other.onnx").unwrap();
        assert_eq!(events(), ["drop bb", "load other"]);

        let gone = dir.join("gone.onnx");
        let error = current(Some(kept), "gone.onnx").unwrap_err();
        assert!(
            matches!(&error, ModelError::Read { path, .. } if *path == gone),
            "{error:?}"
        );
    }

    /// The state holds the model again after a run, one whose op failed included; a load that fails
    /// leaves nothing to keep.
    #[tokio::test]
    async fn a_failed_op_keeps_the_model_and_a_failed_load_none() {
        let dir = TempDir::new("lens-run-model");
        let path = dir.join("model.onnx");
        fs::write(&path, b"abc").unwrap();
        let mut state = AnyState::default();
        let len = |bytes: &[u8]| Ok(bytes.len());
        let runs = run_model(&mut state, path.clone(), len, |model| {
            *model += 10;
            Err::<(), _>(MlError::Cancelled)
        });
        assert!(matches!(runs.await, Err(InvokeError::Cancelled)));
        // 3 bytes, then 10 of the failed run: the model it ran, not one loaded anew.
        let model = run_model(&mut state, path, len, |model| Ok(*model)).await;
        assert_eq!(model.unwrap(), 13);

        let gone = run_model(&mut state, dir.join("gone.onnx"), len, |model| Ok(*model));
        assert!(matches!(gone.await, Err(InvokeError::External(_))));
        assert!(state.is_none());
    }
}
