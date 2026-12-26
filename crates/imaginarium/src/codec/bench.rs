//! The file cases: the standard frame saved to and read from each file format, in every color
//! format the file stores.

use std::hint::black_box;
use std::io::{BufReader, Cursor};
use std::path::Path;
use std::time::Duration;

use common::bench::{Kind, Scale};
use common::{TempDir, USize2, fs};
use criterion::{BenchmarkId, Criterion};

use crate::bench::fixture::{self, BenchBackend};
use crate::bench::scene::{self, FRAME};
use crate::codec::error::CodecError;
use crate::codec::jpeg_quality::JpegQuality;
use crate::codec::raster_format::RasterFormat;
use crate::color::color_format::ColorFormat;
use crate::interleaved::interleaved_image::InterleavedImage;

/// `integration/read_file/cpu/<file>/<format>` and `integration/save_file/cpu/<file>/<format>`:
/// the standard frame decoded from and encoded into a file, as a caller does through
/// `common::fs`, in every format the file stores. The file stays in the page cache, so a
/// read times the decode, not the disk. Per pixel, in the frame's uncompressed bytes.
pub(crate) fn integration(c: &mut Criterion) {
    let dir = TempDir::new("imaginarium-bench-file");
    let pixels = FRAME.pixel_count();

    let mut group = Kind::Integration.group(c, "save_file", Scale::Millis);
    for (file, format) in cases() {
        scale(file).apply(&mut group);
        group.throughput(fixture::throughput(pixels, format.byte_len()));
        let path = dir.join(format!("save.{}", extension(file)));
        let mut source = None;
        group.bench_function(
            BenchmarkId::new(
                BenchBackend::Cpu.case(extension(file)),
                fixture::format_id(format),
            ),
            |b| {
                let frame = source.get_or_insert_with(|| scene::sky(format, FRAME, 1));
                b.iter(|| save(black_box(&*frame), &path, file));
            },
        );
    }
    group.finish();

    let mut group = Kind::Integration.group(c, "read_file", Scale::Millis);
    for (file, format) in cases() {
        scale(file).apply(&mut group);
        group.throughput(fixture::throughput(pixels, format.byte_len()));
        let mut path = None;
        group.bench_function(
            BenchmarkId::new(
                BenchBackend::Cpu.case(extension(file)),
                fixture::format_id(format),
            ),
            |b| {
                let path = path.get_or_insert_with(|| {
                    let name = format!("read_{}.{}", fixture::format_id(format), extension(file));
                    let path = dir.join(name);
                    save(&scene::sky(format, FRAME, 1), &path, file);
                    path
                });
                b.iter_with_large_drop(|| read(black_box(&*path), file));
            },
        );
    }
    group.finish();
}

fn save(image: &InterleavedImage, path: &Path, file: RasterFormat) {
    file.encode(image, JpegQuality::default(), fs::create(path).unwrap())
        .unwrap();
}

fn read(path: &Path, file: RasterFormat) -> InterleavedImage {
    file.decode(BufReader::new(fs::open(path).unwrap()), u64::MAX)
        .unwrap()
}

fn cases() -> Vec<(RasterFormat, ColorFormat)> {
    let pairs = RasterFormat::ALL
        .into_iter()
        .flat_map(|file| ColorFormat::ALL.map(|format| (file, format)));
    pairs
        .filter(|&(file, format)| {
            match file.encode(
                &scene::sky(format, USize2::new(1, 1), 0),
                JpegQuality::default(),
                Cursor::new(Vec::new()),
            ) {
                Ok(()) => true,
                Err(CodecError::Unstorable { .. }) => false,
                Err(error) => panic!("probing {file:?} for {format}: {error}"),
            }
        })
        .collect()
}

const fn extension(file: RasterFormat) -> &'static str {
    file.extensions()[0]
}

/// The sampling of a file format's cases, from the slowest iteration of its saves and reads as
/// measured on a mobile AMD CPU: PNG 468 ms (RGBA u16), JPEG 336 ms (RGB u8), TIFF 201 ms.
const fn scale(file: RasterFormat) -> Scale {
    match file {
        RasterFormat::Png => Scale::Slow {
            iteration: Duration::from_millis(470),
        },
        RasterFormat::Jpeg => Scale::Slow {
            iteration: Duration::from_millis(340),
        },
        RasterFormat::Tiff => Scale::Millis,
    }
}
