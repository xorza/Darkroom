use std::panic::catch_unwind;
use std::path::Path;
use std::sync::Arc;

use arrayvec::ArrayVec;
use common::{Buffer2, CancelToken, FileIdentity, ScratchFile, TempDir, fs};
use imaginarium::{ChannelLayout, PlanarDesc};

use imaginarium::PlanarImage;

use crate::image::cfa::mosaic_plane::MosaicPlane;

use crate::combine::frame_read::frame_chunk::FrameChunk;
use crate::combine::frame_read::frame_gate::FrameGate;
use crate::frame::admitted::Admitted;
use crate::frame::frame_quality::FrameQuality;
use crate::frame_store::decode_cache::DecodeCache;
use crate::frame_store::decode_cache::cache_key::CacheKey;
use crate::frame_store::decode_cache::cached_source::CachedSource;
use crate::frame_store::decode_cache::frame_spill::FrameSpill;
use crate::frame_store::error::FrameStoreError;
use crate::frame_store::run_scratch::RunScratch;
use crate::frame_store::stored_frame::StoredFrame;
use crate::frame_store::stored_gain::StoredGain;
use crate::frame_store::stored_image::StoredImage;
use crate::frame_store::stored_plane::{PlaneDigest, StoredPlane};
use crate::image::cfa::cfa_type::CfaType;
use crate::image::cfa::demosaic::xtrans::markesteijn::MarkesteijnPasses;
use crate::image::flags::pixel_flags::PixelFlags;
use crate::image::flags::quality_flags::QualityFlags;
use crate::image::flat_gain::FlatGain;
use crate::image::flat_gain::frame_gain::FrameGain;
use crate::image::flat_gain::gain_key::GainKey;
use crate::image::flat_gain::shared_gains::SharedGains;
use crate::image::frame::{Frame, Samples};
use crate::image::linear_image::LinearImage;
use crate::internals::panic_message;
use crate::io::decode_config::DecodeConfig;
use crate::io::decoder::decoder_kind::DecoderKind;
use crate::io::fits::fits_load_config::{FitsHduSelector, FitsLoadConfig};
use crate::io::load_ctx::LoadCtx;

/// The frame `cache` keeps of `source`, mapped, as a run of its own reuses it.
fn reuse(cache: &DecodeCache, source: &CachedSource) -> Option<StoredFrame> {
    cache.reuse(source, cache.committed(source)?, &SharedGains::default())
}

/// The frame `cache` keeps of `source`, as the image it was decoded to, in a run of its own.
fn restore<S: Samples>(cache: &DecodeCache, source: &CachedSource) -> Option<Frame<S>> {
    cache
        .restore(source, cache.committed(source)?, &SharedGains::default())
        .map(|kept| kept.image)
}

/// A parked image reads back with its pixels, metadata and null mask, its flags counted as they
/// were written; one with no nulls reads back with none. Its files have no name while it lives
/// where a scratch file keeps none, and none outlive it anywhere.
#[test]
fn a_parked_image_reads_back_and_leaves_no_file() {
    let dir = TempDir::new("frame_store_image");
    let scratch = RunScratch::create(dir.path()).unwrap();
    let desc = PlanarDesc::new((3, 2), ChannelLayout::Mono);
    let mut image = LinearImage::from_interleaved(desc, vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6]);
    image.metadata.header.exposure_time = Some(30.0);

    let stored = StoredImage::write(&image, image.flags(), &scratch).unwrap();
    if !ScratchFile::KEEPS_NAME {
        assert_eq!(dir.entry_count(), 0, "a parked plane kept its name");
    }
    assert_eq!(
        stored.planes().collect::<Vec<_>>(),
        [&[0.1, 0.2, 0.3, 0.4, 0.5, 0.6][..]]
    );
    assert_eq!(stored.metadata.header.exposure_time, Some(30.0));
    assert!(stored.flags.is_none());

    // Pixels 1 and 5 null: the spill tier warps under the same mask as the RAM tier.
    image.set_flags(PixelFlags::of_non_finite(
        desc.size(),
        &[&[0.0, f32::NAN, 0.0, 0.0, 0.0, f32::NAN]],
    ));
    let masked = StoredImage::write(&image, image.flags(), &scratch).unwrap();
    let counts = masked
        .flag_counts()
        .expect("the mask is spilled with the planes");
    assert_eq!(counts.count(QualityFlags::NO_DATA), 2);
    let read: LinearImage = masked.to_image(());
    let nulls = read.flags().unwrap();
    assert_eq!(nulls.counts(), image.flags().unwrap().counts());
    assert_eq!(
        (0..6)
            .map(|idx| nulls.mask_of(QualityFlags::NO_DATA).get(idx))
            .collect::<Vec<_>>(),
        [false, true, false, false, false, true]
    );
    drop((stored, masked, read));
    assert_eq!(dir.entry_count(), 0, "a parked plane outlived its frame");
}

/// Two runs scratching in one root — a root the caller also keeps files in — each read back their
/// own planes, never see the other's, and leave the caller's file and nothing else. The decode
/// cache under the same root is one directory for every run, so a later run finds what an earlier
/// one kept.
#[test]
fn runs_scratch_privately_beside_a_shared_decode_cache() {
    let root = TempDir::new("frame_store_runs");
    let sentinel = root.join("user_file.txt");
    fs::write(&sentinel, b"not lumos's").unwrap();
    let first = RunScratch::create(root.path()).unwrap();
    let second = RunScratch::create(root.path()).unwrap();
    let planes: Vec<StoredPlane> = (0..4)
        .map(|i| {
            let scratch = if i % 2 == 0 { &first } else { &second };
            scratch.store(&[i as f32; 6]).unwrap()
        })
        .collect();
    for (i, plane) in planes.iter().enumerate() {
        assert_eq!(plane.chunk(0..6), &[i as f32; 6]);
    }
    if !ScratchFile::KEEPS_NAME {
        assert_eq!(root.entry_count(), 1, "a scratch file is visible by name");
    }
    drop((planes, first, second));
    assert_eq!(root.entry_count(), 1);
    assert!(
        fs::is_file(&sentinel),
        "a file lumos did not write was removed"
    );

    let kept = DecodeCache::open(root.path()).unwrap();
    assert_eq!(kept.path(), DecodeCache::open(root.path()).unwrap().path());
    assert_eq!(
        kept.path().parent(),
        Some(fs::canonicalize(root.path()).unwrap().as_path())
    );
}

/// A scratch whose directory went away fails by that directory, whichever step of a file failed.
#[test]
fn a_scratch_with_no_directory_names_it() {
    let root = TempDir::new("frame_store_gone");
    let dir = root.join("scratch");
    let scratch = RunScratch::create(&dir).unwrap();
    let dir = fs::canonicalize(&dir).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let error = scratch.store(&[1.0f32]).unwrap_err();
    assert!(
        matches!(&error, FrameStoreError::Scratch { dir: named, .. } if *named == dir),
        "{error:?}"
    );
}

#[test]
fn light_frame_keeps_quality_with_its_planes() {
    let desc = PlanarDesc::new((2, 2), ChannelLayout::Mono);
    let image = LinearImage::from_interleaved(desc, vec![1.0, 2.0, 3.0, 4.0]);
    // The last pixel has no support, so its confidence is zero too — the pairing every consumer of
    // a frame-quality pair relies on.
    let coverage = Buffer2::new((2, 2), vec![1.0, 0.5, 0.25, 0.0]);
    let confidence = Buffer2::new((2, 2), vec![4.0, 3.0, 2.0, 0.0]);
    let admitted = Admitted::measure(&image);
    let frame = StoredFrame::from_memory(
        image,
        FrameQuality::Planes {
            coverage,
            confidence,
        },
        admitted,
    );
    assert_eq!(frame.image.channels[0].chunk(0..4), &[1.0, 2.0, 3.0, 4.0]);
    assert_eq!(
        frame.quality.coverage().unwrap().chunk(0..4),
        &[1.0, 0.5, 0.25, 0.0]
    );
    assert_eq!(
        frame.quality.confidence().unwrap().chunk(0..4),
        &[4.0, 3.0, 2.0, 0.0]
    );
    assert_eq!(frame.admitted.stats.medians[0], 2.5);
}

#[test]
fn an_unwarped_frames_nulls_become_the_pair_the_combine_gates_on() {
    let desc = PlanarDesc::new((2, 2), ChannelLayout::Mono);
    let mut image = LinearImage::from_interleaved(desc, vec![1.0, 2.0, 3.0, 4.0]);

    // A frame whose source declared nothing undefined carries no planes at all — the case that
    // keeps this free for every RAW frame and almost every camera FITS.
    assert!(FrameQuality::<Buffer2<f32>>::for_unwarped(image.flag_counts()).is_none());

    // Declaring pixel 2 null makes the frame a mask of its nulls, which the stored frame keeps its
    // flags for: the combine gathers every pixel but 2, each at unit confidence, as nothing was
    // interpolated.
    image.set_flags(PixelFlags::of_non_finite(
        desc.size(),
        &[&[1.0, 2.0, f32::NAN, 4.0]],
    ));
    let quality = FrameQuality::<Buffer2<f32>>::for_unwarped(image.flag_counts());
    assert_eq!(quality.mask(), Some(QualityFlags::NO_DATA));
    let frame = StoredFrame::from_memory(image.clone(), quality, Admitted::measure(&image));
    let gate = FrameGate::of_chunk(&FrameChunk::borrowed(&frame, 0..4));
    assert_eq!(
        (0..4).map(|idx| gate.confidence(idx)).collect::<Vec<_>>(),
        [Some(1.0), Some(1.0), None, Some(1.0)]
    );
}

/// A cached frame comes back whole or not at all, in the shape its keep gave it. Its mask returns
/// with its channels (reusing the channels without it would put the fill under its nulls into the
/// stack as data), and a frame committed with a mask is rebuilt when its flags are gone or a plane
/// is shorter than committed. A frame of no mask keeps its stratified samples and one a flat
/// divided its gain's nodes, as planes a reuse maps. Read back whole it is the image it was
/// decoded to; kept and reused, it is the frame its keep returned, metadata included. Another key
/// (decode version, decoder, X-Trans pass count or FITS HDU) finds nothing.
#[test]
fn a_cached_frame_is_reused_only_whole_and_under_its_key() {
    let dir = TempDir::new("frame_store_cached_quality");
    let desc = PlanarDesc::new((2, 2), ChannelLayout::Mono);
    let cache = DecodeCache::open(dir.path()).unwrap();
    let mut image = LinearImage::from_interleaved(desc, vec![1.0, 2.0, 3.0, 4.0]);
    image.metadata.header.exposure_time = Some(30.0);
    image.set_flags(PixelFlags::of_non_finite(
        desc.size(),
        &[&[1.0, 2.0, f32::NAN, 4.0]],
    ));
    let keep = |name: &str, image: &LinearImage| {
        let path = dir.join(name);
        fs::write(&path, name.as_bytes()).unwrap();
        let source = CachedSource::of(&path, DecoderKind::Linear, &LoadCtx::default()).unwrap();
        let written = cache
            .keep(&source, image, Admitted::measure(image))
            .unwrap();
        (source, written)
    };

    let (source, written) = keep("masked", &image);
    let frame = reuse(&cache, &source).unwrap();
    for frame in [&written, &frame] {
        assert_eq!(frame.image.desc, desc);
        assert_eq!(frame.image.channels[0].chunk(0..4), &[1.0, 2.0, 3.0, 4.0]);
        assert_eq!(frame.quality.mask(), Some(QualityFlags::NO_DATA));
        assert!(frame.samples.is_none());
        assert_eq!(
            frame.flags().unwrap().chunk(0..4),
            &[0, 0, QualityFlags::NO_DATA.byte(), 0]
        );
        assert_eq!(frame.image.flag_counts(), image.flag_counts());
        assert_eq!(frame.admitted.stats.medians[0], 2.0);
        assert_eq!(frame.image.metadata.header.exposure_time, Some(30.0));
        assert_eq!(
            format!("{:?}", frame.image.metadata),
            format!("{:?}", image.metadata)
        );
    }
    drop((written, frame));
    // Read back whole, the frame is the image it was decoded to, flags and metadata with it; as a
    // mosaic, which the kept planes are not, it is none.
    assert!(restore::<MosaicPlane>(&cache, &source).is_none());
    let restored: LinearImage = restore(&cache, &source).unwrap();
    assert_eq!(restored.channel(0).pixels(), image.channel(0).pixels());
    assert_eq!(
        restored.flags().unwrap().bytes(),
        image.flags().unwrap().bytes()
    );
    assert_eq!(
        format!("{:?}", restored.metadata),
        format!("{:?}", image.metadata)
    );

    let key = source.key;
    let other_version = CacheKey {
        decode_version: key.decode_version ^ 1,
        ..key
    };
    let other_decoder = CacheKey {
        decoder: DecoderKind::Cfa,
        ..key
    };
    let three_passes = LoadCtx::new(
        DecodeConfig {
            xtrans_passes: MarkesteijnPasses::Three,
            ..DecodeConfig::default()
        },
        CancelToken::never(),
    );
    let second_hdu = LoadCtx::new(
        DecodeConfig {
            fits: FitsLoadConfig {
                hdu: FitsHduSelector::Idx(1),
                ..FitsLoadConfig::default()
            },
            ..DecodeConfig::default()
        },
        CancelToken::never(),
    );
    let other_options =
        [three_passes, second_hdu].map(|ctx| CacheKey::new(key.source, DecoderKind::Linear, &ctx));
    for other in [other_version, other_decoder]
        .into_iter()
        .chain(other_options)
    {
        let other = CachedSource {
            path: source.path.clone(),
            canonical: source.canonical.clone(),
            key: other,
        };
        assert!(reuse(&cache, &other).is_none());
    }

    fs::remove_file(cache.spill(&source).flags_path()).unwrap();
    assert!(reuse(&cache, &source).is_none(), "a mask without its flags");
    assert!(restore::<PlanarImage>(&cache, &source).is_none());

    // A frame of no mask keeps one slot of samples, on the first run as on a reuse.
    let plain = LinearImage::from_interleaved(desc, vec![1.0, 2.0, 3.0, 4.0]);
    let (source, written) = keep("plain", &plain);
    assert_eq!(written.samples.as_ref().map(ArrayVec::len), Some(1));
    drop(written);
    let frame = reuse(&cache, &source).unwrap();
    assert!(frame.quality.is_none());
    assert!(frame.image.flat_gain.is_none());
    assert_eq!(frame.samples.as_ref().map(ArrayVec::len), Some(1));
    drop(frame);
    fs::remove_file(cache.spill(&source).samples_path(0)).unwrap();
    assert!(reuse(&cache, &source).is_none(), "samples gone");
    // An image carries no samples, so it is read back whole without them.
    let restored: LinearImage = restore(&cache, &source).unwrap();
    assert_eq!(restored.channel(0).pixels(), plain.channel(0).pixels());

    // A frame a flat divided keeps its gain once, in a file named by the gain's key, which every
    // frame of that gain shares. A run reads it into RAM once: two frames of one gain reused in
    // one run hold one gain, the one image and frame alike, and the same grid as kept.
    let gain = Arc::new(FlatGain::of_divisor(
        &Buffer2::new((2, 2), vec![0.5, 0.25, 1.0, 0.5]),
        &CfaType::Mono,
        |_| false,
    ));
    let mut flattened = plain;
    flattened.set_flat_gain(Some(FrameGain::Shared(Arc::clone(&gain))));
    let (source, written) = keep("flattened", &flattened);
    drop(written);
    let (twin, written) = keep("twin", &flattened);
    drop(written);
    let gains = SharedGains::default();
    let committed = |source: &CachedSource| cache.committed(source).unwrap();
    let frame = cache.reuse(&source, committed(&source), &gains).unwrap();
    let Some(StoredGain::Shared(first)) = &frame.image.flat_gain else {
        panic!("a kept frame's gain is shared");
    };
    assert_eq!(frame.image.flat_gain.as_ref().unwrap().channels(), 1);
    assert!(first.planes().eq(gain.planes()));
    let restored: LinearImage = cache
        .restore(&twin, committed(&twin), &gains)
        .unwrap()
        .image;
    let Some(FrameGain::Shared(second)) = restored.flat_gain() else {
        panic!("a kept image's gain is shared");
    };
    assert!(Arc::ptr_eq(first, second), "one gain for the run");
    drop((frame, restored));
    let spill = cache.spill(&source);
    assert_eq!(
        spill.gain_path(gain.key()),
        cache.spill(&twin).gain_path(gain.key())
    );
    let nodes = fs::read(spill.gain_path(gain.key())).unwrap();
    fs::write(spill.gain_path(gain.key()), &nodes[..4]).unwrap();
    assert!(reuse(&cache, &source).is_none(), "a gain file cut short");
    assert!(restore::<PlanarImage>(&cache, &source).is_none());
    let mut other = nodes.clone();
    other[0] ^= 1;
    fs::write(spill.gain_path(gain.key()), &other).unwrap();
    assert!(
        reuse(&cache, &source).is_none(),
        "another gain under the key"
    );
    assert!(restore::<PlanarImage>(&cache, &source).is_none());
    fs::write(spill.gain_path(gain.key()), &nodes).unwrap();

    let channel = fs::read(spill.channel_path(0)).unwrap();
    fs::write(spill.channel_path(0), &channel[..12]).unwrap();
    assert!(
        reuse(&cache, &source).is_none(),
        "a plane shorter than the shape it was committed with"
    );
    assert!(restore::<PlanarImage>(&cache, &source).is_none());
    let mut flipped = channel.clone();
    flipped[0] ^= 1;
    fs::write(spill.channel_path(0), &flipped).unwrap();
    assert!(reuse(&cache, &source).is_none(), "a plane changed");
    assert!(restore::<PlanarImage>(&cache, &source).is_none());
    fs::write(spill.channel_path(0), &channel).unwrap();
    assert!(reuse(&cache, &source).is_some(), "the planes as committed");
    fs::remove_file(spill.channel_path(0)).unwrap();
    assert!(reuse(&cache, &source).is_none());
}

/// A published plane maps back as written, from the handle that wrote it: a plane published under
/// the same name after it replaces the name, and leaves the first map reading its own samples.
/// Each carries the digest of what it wrote, the bytes its map holds.
#[test]
fn a_published_plane_maps_back_what_its_writer_wrote() {
    let dir = TempDir::new("frame_store_plane");
    let path = dir.join("plane.bin");
    let pixels: Vec<f32> = (0..12).map(|value| value as f32).collect();
    let first = StoredPlane::publish(&path, &pixels).unwrap();
    let second = StoredPlane::publish(&path, &[7.0f32; 12]).unwrap();
    for published in [&first, &second] {
        assert_eq!(published.digest, PlaneDigest::of(published.plane.bytes()));
    }
    assert_ne!(first.digest, second.digest);
    let (first, second) = (first.plane, second.plane);
    assert_eq!(first.chunk(0..12), pixels);
    assert_eq!(second.chunk(0..12), &[7.0; 12]);
    let named = StoredPlane::<f32>::map(&path).unwrap();
    assert_eq!(named.chunk(0..12), &[7.0; 12]);
}

/// A frame kept of a source that changed since takes the place of the one before: one plane file,
/// which the next run reuses, and nothing of the source as it was.
#[test]
fn a_changed_source_replaces_its_kept_frame() {
    let dir = TempDir::new("frame_store_replaced");
    let cache = DecodeCache::open(dir.path()).unwrap();
    let path = dir.join("light");
    let desc = PlanarDesc::new((2, 2), ChannelLayout::Mono);
    let keep = |content: &[u8], level: f32| {
        fs::write(&path, content).unwrap();
        let source = CachedSource::of(&path, DecoderKind::Linear, &LoadCtx::default()).unwrap();
        let image = LinearImage::from_interleaved(desc, vec![level; 4]);
        cache
            .keep(&source, &image, Admitted::measure(&image))
            .unwrap();
        source
    };
    let before = keep(b"one", 1.0);
    let after = keep(b"other", 2.0);
    let planes = fs::read_dir(cache.path())
        .unwrap()
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            name.to_str().unwrap().ends_with("_c0.bin")
        })
        .count();
    assert_eq!(planes, 1);
    assert!(reuse(&cache, &before).is_none());
    let kept = reuse(&cache, &after).unwrap();
    assert_eq!(kept.image.channels[0].chunk(0..4), [2.0; 4]);
}

/// A cached frame's files are named by its source, its decoder and its options: another path,
/// decoder or options has files of its own, and another state of the source, decode version or
/// sample limit the same ones, whose commit tells them apart. Every file of one frame hangs off one
/// stem.
#[test]
fn spill_names_are_stable_per_source_and_decode_and_share_one_stem() {
    let path = Path::new("/test/deterministic.fits");
    let cache_dir = Path::new("/cache");
    let key = |decoder| {
        CacheKey::new(
            FileIdentity {
                len: 16,
                mtime_ns: 1,
                changed_ns: None,
            },
            decoder,
            &LoadCtx::default(),
        )
    };
    let linear = key(DecoderKind::Linear);
    let hashed = FrameSpill::cached(cache_dir, path, linear);
    let channel = hashed.channel_path(0);
    let stem = channel
        .file_name()
        .unwrap()
        .to_str()
        .unwrap()
        .strip_suffix("_c0.bin")
        .unwrap()
        .to_owned();
    assert_eq!(stem.len(), 16);
    assert!(
        stem.bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    );
    assert_eq!(
        FrameSpill::cached(cache_dir, path, linear).channel_path(0),
        channel
    );
    for other in [
        FrameSpill::cached(cache_dir, Path::new("/test/other.fits"), linear),
        FrameSpill::cached(cache_dir, path, key(DecoderKind::Cfa)),
        FrameSpill::cached(
            cache_dir,
            path,
            CacheKey {
                options: linear.options ^ 1,
                ..linear
            },
        ),
    ] {
        assert_ne!(other.channel_path(0), channel);
    }
    for replaced in [
        CacheKey {
            source: FileIdentity {
                len: 17,
                ..linear.source
            },
            ..linear
        },
        CacheKey {
            decode_version: linear.decode_version ^ 1,
            ..linear
        },
        CacheKey {
            sample_limit: linear.sample_limit + 1,
            ..linear
        },
    ] {
        let spill = FrameSpill::cached(cache_dir, path, replaced);
        assert_eq!(spill.channel_path(0), channel);
    }
    assert_eq!(
        hashed.flags_path(),
        cache_dir.join(format!("{stem}_flags.bin"))
    );
    assert_eq!(
        hashed.samples_path(1),
        cache_dir.join(format!("{stem}_s1.bin"))
    );
    let key = GainKey::from_hex(&"0f".repeat(32)).unwrap();
    assert_eq!(
        hashed.gain_path(key),
        cache_dir.join(format!("gain-{}.bin", "0f".repeat(32)))
    );

    let plain = FrameSpill::named(cache_dir, "frame", linear);
    assert_eq!(plain.channel_path(2), cache_dir.join("frame_c2.bin"));
    assert_eq!(plain.flags_path(), cache_dir.join("frame_flags.bin"));
}

/// A flat gain covers the image that holds it; one set on an image of another size, or of another
/// channel count, is refused where it is set, rather than read past its grid in the combine. A
/// grid over the right pixels and channels is taken.
#[test]
fn a_flat_gain_of_another_image_is_refused() {
    let store = |size: (usize, usize), channels: usize| {
        let gain = Arc::new(FlatGain::of_divisor(
            &Buffer2::new((size.0, size.1), vec![0.5; size.0 * size.1]),
            &CfaType::Mono,
            |_| false,
        ));
        catch_unwind(move || {
            let mut image = LinearImage::from_interleaved(
                PlanarDesc::new((8, 8), ChannelLayout::try_from(channels).unwrap()),
                vec![0.5; 64 * channels],
            );
            image.set_flat_gain(Some(FrameGain::Shared(gain)));
            let stats = Admitted::measure(&image);
            StoredFrame::from_memory(image, FrameQuality::None, stats);
        })
        .map_err(|payload| panic_message(payload.as_ref()))
    };
    assert!(store((8, 8), 1).is_ok());
    for (size, channels) in [((4, 4), 1), ((8, 8), 3)] {
        let message = store(size, channels).unwrap_err();
        assert!(
            message.contains("an image's flat gain covers another image's pixels"),
            "{size:?} × {channels}: {message}"
        );
    }
}
