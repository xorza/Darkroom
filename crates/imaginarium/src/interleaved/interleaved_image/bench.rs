//! The copy cases: `clone` and `par_clone` of the standard frame in all nine formats.

use std::hint::black_box;

use criterion::{BenchmarkId, Criterion};

use common::bench::{Kind, Scale};

use crate::bench::fixture::{self, BenchBackend};
use crate::bench::scene::{self, FRAME};
use crate::color::color_format::ColorFormat;

/// `integration/copy/cpu/<clone|par_clone>/<format>`: a copy of the standard frame on one thread
/// and over the pool, its allocation included. Per pixel, reading the frame.
pub(crate) fn integration(c: &mut Criterion) {
    let mut group = Kind::Integration.group(c, "copy", Scale::Millis);
    for format in ColorFormat::ALL {
        group.throughput(fixture::throughput(FRAME.pixel_count(), format.byte_len()));
        let mut source = None;
        for par in [false, true] {
            let name = if par { "par_clone" } else { "clone" };
            let id = BenchmarkId::new(BenchBackend::Cpu.case(name), fixture::format_id(format));
            group.bench_function(id, |b| {
                let frame = source.get_or_insert_with(|| scene::sky(format, FRAME, 1));
                if par {
                    b.iter_with_large_drop(|| black_box(&*frame).par_clone());
                } else {
                    b.iter_with_large_drop(|| black_box(&*frame).clone());
                }
            });
        }
    }
    group.finish();
}
