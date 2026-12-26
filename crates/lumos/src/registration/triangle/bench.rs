//! The triangle matching of two catalogues' brightest stars: the 200 the default configuration
//! takes, and 500.

use std::cell::OnceCell;

use common::bench::{Kind, Scale};
use criterion::{BenchmarkId, Criterion, Throughput};

use crate::registration::bench::Pair;
use crate::registration::registration_config::{RegistrationConfig, RegistrationMatchingConfig};

pub(crate) fn atomic(c: &mut Criterion) {
    let pair = OnceCell::new();
    let mut group = Kind::Atomic.group(c, "registration/triangle", Scale::Micros);
    for config in [
        RegistrationConfig::default(),
        RegistrationConfig {
            matching: RegistrationMatchingConfig {
                max_stars: 500,
                min_matches: 20,
                ..RegistrationMatchingConfig::default()
            },
            ..RegistrationConfig::default()
        },
    ] {
        let count = config.matching.max_stars;
        group.throughput(Throughput::Elements(count as u64));
        group.bench_function(BenchmarkId::new("match", count), |b| {
            pair.get_or_init(Pair::typical)
                .with_prepared(config.clone(), |prepared| b.iter(|| prepared.matches()));
        });
    }
}
