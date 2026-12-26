//! One frame's drops into the drizzle accumulator, as the drizzle adds every frame of a stack, for
//! every kernel at the pixfrac it is run at, under each geometry that takes its own path. The
//! output is twice the frame's side, and Lanczos's the frame's own, the only scale it resamples
//! at.

use std::cell::OnceCell;

use common::bench::{Kind, Scale};
use criterion::{BenchmarkId, Criterion, Throughput};
use glam::DVec2;

use crate::bench::scene::{FRAME, Field};
use crate::combine::combined::FrameTerms;
use crate::drizzle::accumulator::Drizzler;
use crate::drizzle::accumulator::frame_source::FrameTake;
use crate::drizzle::accumulator::kernel_plan::KernelPlan;
use crate::drizzle::accumulator::output_sums::OutputSums;
use crate::drizzle::deposit::Deposit;
use crate::drizzle::drizzle_frame::DrizzleFrame;
use crate::drizzle::drizzle_geometry::DrizzleGeometry;
use crate::drizzle::drizzle_sampling::{DrizzleSampling, DrizzleScale, DropShape, Pixfrac};
use crate::image::linear_image::LinearImage;
use crate::registration::bench::Pair;
use crate::registration::transform::Transform;
use crate::registration::warp_transform::WarpTransform;
use crate::stack_product::quality_planes::QualityPlanes;

/// Each sampling: every drop shape at the default pixfrac 0.8, the square at 1 too, where its
/// drops tile, and the point, at scale 2; Lanczos at the frame's own scale.
fn samplings() -> [(&'static str, DrizzleSampling); 6] {
    let scale = DrizzleScale::new(2.0);
    let drops = |shape, pixfrac| DrizzleSampling::Drops {
        shape,
        scale,
        pixfrac: Pixfrac::new(pixfrac),
    };
    [
        ("point_p0.8", DrizzleSampling::Point { scale }),
        ("turbo_p0.8", drops(DropShape::Turbo, 0.8)),
        ("square_p0.8", drops(DropShape::Square, 0.8)),
        ("square_p1", drops(DropShape::Square, 1.0)),
        ("gaussian_p0.8", drops(DropShape::Gaussian, 0.8)),
        ("lanczos_p1", DrizzleSampling::Lanczos),
    ]
}

/// How the frame lies on the output: a dither alone; a dither and field rotation; 45° and 90°
/// turns, where the turbo kernel's axis-aligned drops are worst and exact; and the registration's
/// warp through a lens, with its SIP correction, as registered and turned by as much again.
#[derive(Debug, Clone, Copy)]
enum Geometry {
    Turned { name: &'static str, degrees: f64 },
    Sip { name: &'static str, degrees: f64 },
}

const GEOMETRIES: [Geometry; 7] = [
    Geometry::Turned {
        name: "aligned",
        degrees: 0.0,
    },
    Geometry::Turned {
        name: "rotated",
        degrees: 1.0,
    },
    Geometry::Turned {
        name: "45deg",
        degrees: 45.0,
    },
    Geometry::Turned {
        name: "90deg",
        degrees: 90.0,
    },
    Geometry::Sip {
        name: "sip",
        degrees: 0.0,
    },
    Geometry::Sip {
        name: "sip_10deg",
        degrees: 10.0,
    },
    Geometry::Sip {
        name: "sip_90deg",
        degrees: 90.0,
    },
];

impl Geometry {
    const fn name(self) -> &'static str {
        match self {
            Self::Turned { name, .. } | Self::Sip { name, .. } => name,
        }
    }

    /// The warp from the output's reference frame to the frame: a dither of (0.37, −0.29) px, then
    /// the turn about the frame's centre.
    fn warp(self) -> WarpTransform {
        let centre = DVec2::new(FRAME.width as f64, FRAME.height as f64) / 2.0;
        let turn = |degrees: f64| Transform::rotation_around(centre, degrees.to_radians());
        match self {
            Self::Turned { degrees, .. } => {
                let placement =
                    Transform::translation(DVec2::new(0.37, -0.29)).compose(&turn(degrees));
                WarpTransform::from(placement.inverse())
            }
            Self::Sip { degrees, .. } => {
                let warp = Pair::typical().sip_warp();
                let sip = warp.sip().expect("the pair fits a correction").clone();
                WarpTransform::with_sip(turn(degrees).compose(&warp.linear()), sip)
            }
        }
    }
}

pub(crate) fn atomic(c: &mut Criterion) {
    let field = Field::Typical;
    let image = OnceCell::new();
    let mut group = Kind::Atomic.group(c, "drizzle/accumulate/frame", Scale::Millis);
    group.throughput(Throughput::Elements(FRAME.pixel_count() as u64));
    for geometry in GEOMETRIES {
        let frame = OnceCell::new();
        for (kernel_name, sampling) in samplings() {
            let id = format!("{kernel_name}/{}", geometry.name());
            group.bench_function(BenchmarkId::new(id, field.name()), |b| {
                let frame: &DrizzleFrame<LinearImage> = frame.get_or_init(|| {
                    let image: &LinearImage = image.get_or_init(|| field.render(FRAME).image);
                    DrizzleFrame::new(image.clone(), geometry.warp())
                });
                let deposit = Deposit::of(&frame.source);
                let geometry = DrizzleGeometry::checked(
                    frame.source.desc(),
                    frame.source.size(),
                    deposit,
                    sampling,
                )
                .expect("the output fits an image");
                let mut drizzler = Drizzler::new(geometry, KernelPlan::new(sampling));
                let mut sums =
                    OutputSums::new(geometry.output.size(), deposit, QualityPlanes::STANDARD);
                let terms = FrameTerms::alike(geometry.output.channel_count());
                let take = FrameTake {
                    terms: &terms,
                    mask: None,
                };
                b.iter(|| drizzler.scatter(frame, take, &mut sums));
            });
        }
    }
}
