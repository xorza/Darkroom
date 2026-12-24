//! What the tests of several nodes share: lights written to disk, and a func called as a run
//! calls it.

use common::{Buffer2, Libm, Rng, TempDir, USize2};
use lumos::{CfaImage, CfaType, ImageMetadata};
use scenarium::internals::func_invoker::FuncInvoker;
use scenarium::{DynamicValue, Func, NodeId, ProgramId};

/// The centres of a field of 12 stars.
pub(crate) const STARS: [(f32, f32); 12] = [
    (42.0, 48.0),
    (100.0, 36.0),
    (166.0, 54.0),
    (212.0, 90.0),
    (66.0, 104.0),
    (128.0, 94.0),
    (36.0, 158.0),
    (94.0, 168.0),
    (158.0, 140.0),
    (208.0, 182.0),
    (58.0, 216.0),
    (142.0, 210.0),
];

/// A mono light of 256 × 256 under `dir`, `stars` moved by `shift` over a noisy sky.
pub(crate) fn write_light(
    dir: &TempDir,
    name: &str,
    stars: &[(f32, f32)],
    shift: (f32, f32),
) -> String {
    let size = USize2::new(256, 256);
    let mut rng = Rng::seeded(7);
    let pixels = (0..size.pixel_count())
        .map(|idx| {
            let (x, y) = ((idx % 256) as f32, (idx / 256) as f32);
            let noise = 0.002 * (rng.unit_f32() - 0.5);
            let light: f32 = stars
                .iter()
                .map(|&(sx, sy)| {
                    let (dx, dy) = (x - sx - shift.0, y - sy - shift.1);
                    0.5 * (-(dx * dx + dy * dy) / 4.5).libm_exp()
                })
                .sum();
            0.1 + noise + light
        })
        .collect();
    let path = dir.join(name);
    CfaImage::from_plane(
        Buffer2::new(size, pixels),
        CfaType::Mono,
        ImageMetadata::default(),
    )
    .write_fits(&path)
    .unwrap();
    path.display().to_string()
}

/// The inputs of `func` left alone, each its default, as a run delivers them.
pub(crate) fn default_inputs(func: &Func) -> Vec<DynamicValue> {
    func.inputs()
        .iter()
        .map(|input| {
            input
                .default_value
                .as_ref()
                .map_or(DynamicValue::Unbound, DynamicValue::from)
        })
        .collect()
}

pub(crate) fn invoker() -> FuncInvoker {
    let mut node = FuncInvoker::default();
    node.ctx_mut()
        .set_cur_program(ProgramId::from(NodeId::unique()));
    node
}
