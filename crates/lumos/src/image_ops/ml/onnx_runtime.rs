//! [`OnnxRuntime`]: the process's ONNX Runtime, started by the first model loaded.

use std::sync::{Arc, Mutex};

use common::MutexExt as _;
use ort::environment::Environment;

use crate::image_ops::error::MlError;

/// The ONNX Runtime each [`OnnxModel`](crate::OnnxModel) loads into, not started until one does. A
/// clone is the same runtime. A process starts ONNX Runtime once, and a second is refused even after
/// the first is dropped, so one value serves every load. The app holds it, as `ort` asks that no
/// static does ([rc.14 notes](https://github.com/pykeio/ort/releases/tag/v2.0.0-rc.14)).
#[derive(Clone, Debug, Default)]
pub struct OnnxRuntime {
    environment: Arc<Mutex<Option<Environment>>>,
}

impl OnnxRuntime {
    pub(crate) fn environment(&self) -> Result<Environment, MlError> {
        let mut environment = self.environment.lock_unpoisoned();
        if let Some(started) = &*environment {
            return Ok(started.clone());
        }
        // `ort` turns the telemetry of a build that has it on unless told not to.
        let started = ort::init().with_telemetry(false).build()?;
        *environment = Some(started.clone());
        Ok(started)
    }
}

#[cfg(test)]
pub(crate) mod test_internals {
    use std::sync::LazyLock;

    use crate::image_ops::ml::onnx_runtime::OnnxRuntime;

    /// The one runtime of the test process, which its tests share.
    pub(crate) fn shared() -> &'static OnnxRuntime {
        static SHARED: LazyLock<OnnxRuntime> = LazyLock::new(OnnxRuntime::default);
        &SHARED
    }
}
