use arrayvec::ArrayVec;

use crate::calibration::calibration_pass::{CalibrationPass, Saturation, Subtracted};
use crate::image::cfa::bayer_pattern::BayerPattern;
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::mosaic::Mosaic;
use crate::image::cfa::per_color::PerColor;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::metadata::sample_domain::DomainMap;
use crate::internals::cfa::make_cfa;
use crate::internals::test_rng::TestRng;
use common::USize2;

/// Each sample is `(L − B·g_b − o_b − D·g_d·k − o_d)/F`, rounded to f32 once: within half a unit
/// in its last place of that value worked in f64 in another order, where three rounded f32 steps
/// would stray past it. Saturation is read from the raw sample before it moves, and the masters'
/// flags are ORed in: the light saturated at pixels 0 and 7 (at or past the level 0.95 of a span
/// of 1) and imposed `NO_DATA` at 3 holds exactly those.
#[test]
fn a_light_is_its_f64_calibration_rounded_once() {
    let size = USize2::new(16, 8);
    let mut rng = TestRng::new(5);
    let mut plane = |base: f32, spread: f32| -> Vec<f32> {
        (0..size.pixel_count())
            .map(|_| base + spread * rng.next_f32())
            .collect()
    };
    let mut light_samples = plane(0.3, 0.5);
    light_samples[0] = 0.95;
    light_samples[7] = 0.99;
    let bias = plane(0.01, 0.003);
    let dark = plane(0.004, 0.01);
    let flat = plane(0.6, 0.7);
    let bias_map = DomainMap {
        gain: 0.75,
        offset: -0.002,
    };
    let dark_map = DomainMap {
        gain: 1.25,
        offset: 0.0005,
    };
    let scale = 1.7;
    let imposed = PixelFlags::from_fn(size, |idx| {
        if idx == 3 {
            QualityFlags::NO_DATA
        } else {
            QualityFlags::default()
        }
    })
    .unwrap();
    let mut light = make_cfa(size, light_samples.clone(), CfaType::Mono);
    CalibrationPass {
        subtracted: [
            Subtracted {
                samples: &bias,
                map: bias_map,
                scale: 1.0,
            },
            Subtracted {
                samples: &dark,
                map: dark_map,
                scale,
            },
        ]
        .into_iter()
        .collect(),
        flat: Some(&flat),
        imposed: Some(&imposed),
        saturation: Saturation::Detect,
    }
    .apply(&mut light);

    let mut chain_strays = 0;
    for idx in 0..size.pixel_count() {
        let removed = (f64::from(bias[idx]) * bias_map.gain + bias_map.offset)
            + (f64::from(dark[idx]) * (dark_map.gain * scale) + dark_map.offset);
        let exact = (f64::from(light_samples[idx]) - removed) / f64::from(flat[idx]);
        let within_half_ulp = |value: f32| {
            let half_ulp = f64::from(value.abs()) * f64::from(f32::EPSILON) / 2.0;
            (f64::from(value) - exact).abs() <= half_ulp * (1.0 + 1e-9)
        };
        let value = light.data().pixels()[idx];
        assert!(
            within_half_ulp(value),
            "pixel {idx}: {value} against {exact}"
        );
        let chain = ((light_samples[idx]
            - (bias[idx] * bias_map.gain as f32 + bias_map.offset as f32))
            - (dark[idx] * (dark_map.gain * scale) as f32 + dark_map.offset as f32))
            / flat[idx];
        chain_strays += usize::from(!within_half_ulp(chain));
    }
    assert!(
        chain_strays > 0,
        "the f32 chain must stray for the test to tell"
    );
    let flags = light.flags().unwrap();
    let flagged: Vec<(usize, QualityFlags)> = (0..size.pixel_count())
        .map(|idx| (idx, flags.at(idx)))
        .filter(|(_, flags)| *flags != QualityFlags::default())
        .collect();
    assert_eq!(
        flagged,
        [
            (0, QualityFlags::SATURATED),
            (3, QualityFlags::NO_DATA),
            (7, QualityFlags::SATURATED)
        ]
    );
    assert!(light.metadata.derived.saturation_flagged());
}

/// The masters' share is the variance their noise adds to a light's over all of it, whatever
/// pattern the sensor has. A light of level 0.2 with noise 0.002 holds the dark's pattern (σ 0.002)
/// and the flat's (1%), as the masters do; the dark's own noise is 0.001 and the flat's 0.5%, 0.001
/// at the light's level, so the calibrated light's variance is (4 + 1 + 1)·1e-6 and a third of it
/// the masters'. With the dark alone it is 1/5, with exact masters 0. A mosaic states each color:
/// the red photosites' dark noise twice the others', (4 + 1)/(4 + 4 + 1) = 5/9 against 1/3. Every
/// hundredth photosite of the dark is off by 0.5 and flagged, so in no pair. The 16 384
/// pairs of a color scatter it by the masters' spread over the light's, 1.4 at most, over 128, 0.011,
/// and the bound is three of those.
#[test]
fn the_masters_share_is_their_noise_alone() {
    let size = USize2::new(512, 512);
    let rggb = CfaType::Mosaic(Mosaic::Bayer(BayerPattern::Rggb));
    let share = |cfa: CfaType, dark_noise: [f32; 3], flat_noise: Option<f32>, pattern: f32| {
        let mut rng = TestRng::new(8);
        let (mut dark, mut flat, mut light) = (Vec::new(), Vec::new(), Vec::new());
        for idx in 0..size.pixel_count() {
            let mut noise = |sigma: f32| sigma * rng.next_gaussian_f32();
            let offset = 0.01 + noise(pattern);
            let response = 1.0 + noise(5.0 * pattern);
            let off = if idx % 100 == 7 { 0.5 } else { 0.0 };
            dark.push(offset + noise(dark_noise[cfa.slot_at(size.point_of(idx))]) + off);
            flat.push(response * (1.0 + noise(flat_noise.unwrap_or(0.0))));
            let level = if flat_noise.is_some() { response } else { 1.0 };
            light.push(0.2 * level + offset + noise(0.002));
        }
        let mut light = make_cfa(size, light, cfa);
        let pass = CalibrationPass {
            subtracted: [Subtracted {
                samples: &dark,
                map: DomainMap {
                    gain: 1.0,
                    offset: 0.0,
                },
                scale: 1.0,
            }]
            .into_iter()
            .collect(),
            flat: flat_noise.is_some().then_some(flat.as_slice()),
            imposed: None,
            saturation: Saturation::Detect,
        };
        pass.apply(&mut light);
        light.set_flags(PixelFlags::from_fn(size, |idx| {
            if idx % 100 == 7 {
                QualityFlags::DEFECT
            } else {
                QualityFlags::default()
            }
        }));
        pass.masters_share(&light).unwrap()
    };
    let third = 1.0 / 3.0;
    let cases = [
        (CfaType::Mono, [0.001; 3], Some(0.005), 0.002, vec![third]),
        (CfaType::Mono, [0.001; 3], None, 0.002, vec![0.2]),
        (CfaType::Mono, [0.001; 3], None, 0.0, vec![0.2]),
        (CfaType::Mono, [0.0; 3], Some(0.0), 0.002, vec![0.0]),
        (
            rggb,
            [0.002, 0.001, 0.001],
            Some(0.005),
            0.002,
            vec![5.0 / 9.0, third, third],
        ),
    ];
    for (cfa, dark_noise, flat_noise, pattern, expected) in cases {
        let read = share(cfa, dark_noise, flat_noise, pattern);
        let read = read.as_slice();
        assert_eq!(read.len(), expected.len());
        for (read, expected) in read.iter().zip(&expected) {
            assert!((read - expected).abs() < 0.033, "{read} against {expected}");
        }
    }
}

/// A light nothing was taken from has no masters' share, and one of no noise at all a share of 0.
#[test]
fn a_share_needs_masters() {
    let size = USize2::new(16, 16);
    let light = make_cfa(size, vec![0.5; 256], CfaType::Mono);
    let flat = vec![1.0; 256];
    let share = |flat| {
        CalibrationPass {
            subtracted: ArrayVec::new(),
            flat,
            imposed: None,
            saturation: Saturation::Detect,
        }
        .masters_share(&light)
    };
    assert_eq!(share(None), None);
    assert_eq!(share(Some(flat.as_slice())), Some(PerColor::Mono(0.0)));
}
