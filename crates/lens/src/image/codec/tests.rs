use std::any::Any;
use std::borrow::Cow;
use std::io::{self, Cursor, Write};
use std::sync::Arc;

use common::{Buffer2, ErrorChain, SerdeFormat, USize2};
use imaginarium::{ChannelLayout, ColorFormat, InterleavedDesc, InterleavedImage, PlanarDesc};
use lumos::internals::metadata;
use lumos::{FlatGain, FrameGain, ImageMetadata, LinearImage, PixelFlags};
use scenarium::{CustomValue, CustomValueCodec, Library, RamCounter};

use crate::image::codec::{HEADER_LEN, ImageCodec, ImageRecord, SampleOrder, image_type};
use crate::image::{IMAGE_TYPE_ID, Image, Pixels};

fn header_len() -> usize {
    usize::try_from(HEADER_LEN).unwrap()
}

fn encoded(image: &Image) -> Vec<u8> {
    let mut bytes = Vec::new();
    ImageCodec
        .encode(image, &mut bytes)
        .expect("a CPU-resident image encodes");
    bytes
}

fn decoded(bytes: Vec<u8>) -> Image {
    let byte_len = u64::try_from(bytes.len()).unwrap();
    let value = ImageCodec
        .decode(&mut Cursor::new(bytes), byte_len)
        .expect("image decodes");
    let any: Arc<dyn Any + Send + Sync> = value;
    let image = any
        .downcast::<Image>()
        .expect("decoded back into a lens Image");
    Arc::try_unwrap(image).expect("the decode holds the only reference")
}

/// The CPU RAM `images` hold together.
fn cpu_bytes(images: &[&Image]) -> usize {
    let mut ram = RamCounter::default();
    for image in images {
        image.count_ram(&mut ram);
    }
    ram.usage()
}

fn record(order: SampleOrder, flat_gain: Option<FlatGain>, flagged: bool) -> Vec<u8> {
    SerdeFormat::Bitcode
        .serialize(&ImageRecord {
            order,
            metadata: Cow::Owned(ImageMetadata::default()),
            flat_gain: flat_gain.map(Cow::Owned),
            flagged,
        })
        .unwrap()
}

fn record_len(bytes: &[u8]) -> usize {
    usize::try_from(u64::from_le_bytes(bytes[18..26].try_into().unwrap())).unwrap()
}

/// Metadata a test tells apart from the default: an object name.
fn named(object: &str) -> ImageMetadata {
    let mut metadata = ImageMetadata::default();
    metadata.header.object = Some(object.to_owned());
    metadata
}

/// The 2×1 one-channel gain of nodes 1.5 and 2: a 2-pixel row takes nodes at 0 and 4, a 1-pixel
/// column one node.
fn gain() -> FlatGain {
    SerdeFormat::Ron
        .deserialize(
            b"(width: 2, height: 1, nodes: [[1.5, 2.0]], \
              bins: [(bounds: (1.5, 1.5, 1.5, 2.0, 2.0, 2.0, 2.0))])",
        )
        .unwrap()
}

/// Two images of 2 `f32`s, 8 bytes each, one flat divided: each holds its gain's 8 bytes, and the
/// two of them hold the gain once.
#[test]
fn a_gain_two_images_share_counts_once() {
    let gain = Arc::new(gain());
    let divided = || {
        let mut image = LinearImage::from_planar_channels(
            PlanarDesc::new((2, 1), ChannelLayout::Mono),
            [vec![0.5, 1.0]],
        );
        image.set_flat_gain(Some(FrameGain::Shared(Arc::clone(&gain))));
        Image::from(image)
    };
    let (first, second) = (divided(), divided());
    assert_eq!(cpu_bytes(&[&first]), 8 + 8);
    assert_eq!(cpu_bytes(&[&first, &second]), 8 + 8 + 8);
}

/// Every interleaved format comes back with its descriptor, bytes, metadata, flags and flat gain,
/// still interleaved. The header is two format bytes, then the width, the height and the record's
/// length as little-endian `u64`s; the flag plane follows the samples.
#[test]
fn every_interleaved_format_round_trips_pixel_exact() {
    for format in ColorFormat::ALL {
        let desc = InterleavedDesc::new(USize2::new(3, 2), format);
        let pixels: Vec<u8> = (0..desc.byte_len())
            .map(|i| u8::try_from(i * 37 % 251).unwrap())
            .collect();
        let image = Image {
            pixels: Pixels::Interleaved(
                InterleavedImage::new_with_data(desc, pixels.clone()).unwrap(),
            ),
            metadata: named("M31"),
            flags: None,
            flat_gain: None,
        };
        let image = decoded(encoded(&image));
        let Pixels::Interleaved(samples) = &image.pixels else {
            panic!("{format} came back planar");
        };
        assert_eq!(samples.desc(), desc, "{format}");
        assert_eq!(samples.bytes(), pixels, "{format}");
        assert_eq!(
            image.metadata.header.object.as_deref(),
            Some("M31"),
            "{format}"
        );
    }

    // A 2×1 mono u16 image: 4 sample bytes, then the 2 flag bytes.
    let desc = InterleavedDesc::new(USize2::new(2, 1), ColorFormat::MONO_U16);
    let samples = vec![1, 2, 3, 4];
    let image = Image {
        pixels: Pixels::Interleaved(
            InterleavedImage::new_with_data(desc, samples.clone()).unwrap(),
        ),
        metadata: ImageMetadata::default(),
        flags: PixelFlags::from_bytes(Buffer2::new((2, 1), vec![0, 5])),
        flat_gain: Some(FrameGain::Own(Box::new(gain()))),
    };
    let bytes = encoded(&image);
    let body = &bytes[header_len() + record_len(&bytes)..];
    assert_eq!(body, [1, 2, 3, 4, 0, 5], "the samples, then the flag plane");
    let image = decoded(bytes);
    let Pixels::Interleaved(read) = &image.pixels else {
        panic!("the samples came back planar");
    };
    assert_eq!(read.bytes(), samples);
    assert_eq!(
        image.flags.as_ref().map(PixelFlags::bytes),
        Some(&[0, 5][..])
    );
    assert_eq!(
        image
            .flat_gain
            .as_ref()
            .map(|gain| SerdeFormat::Ron.serialize(&**gain).unwrap()),
        Some(SerdeFormat::Ron.serialize(&gain()).unwrap())
    );

    let desc = InterleavedDesc::new(USize2::new(2, 1), ColorFormat::RGB_U8);
    let pixels = vec![10, 20, 30, 40, 50, 60];
    let bytes = encoded(&Image::from(
        InterleavedImage::new_with_data(desc, pixels.clone()).unwrap(),
    ));
    assert_eq!(
        &bytes[..18],
        &[3, 0, 2, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]
    );
    assert_eq!(
        bytes.len(),
        header_len() + record_len(&bytes) + pixels.len()
    );
    assert_eq!(&bytes[header_len() + record_len(&bytes)..], pixels);
}

/// A planar image keeps its planes, flags, flat gain and metadata: the planes are written one
/// after another as little-endian `f32`s, then the flag plane, and read back planar.
#[test]
fn a_planar_image_round_trips_whole() {
    let planes = [vec![0.125_f32, 0.5], vec![0.25, 0.625], vec![0.375, 0.75]];
    let planar = LinearImage::from_planar_channels(
        PlanarDesc::new((2, 1), ChannelLayout::Rgb),
        planes.clone(),
    );
    let bytes = encoded(&Image::from(planar));
    assert_eq!(&bytes[..2], &[3, 2], "three channels, f32");
    let body: Vec<f32> = bytes[header_len() + record_len(&bytes)..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    assert_eq!(
        body,
        planes.concat(),
        "plane after plane, and no flag plane"
    );

    let image = decoded(bytes);
    let Pixels::Planar(planar) = &image.pixels else {
        panic!("the planes came back interleaved");
    };
    for (channel, plane) in planes.iter().enumerate() {
        assert_eq!(planar.channel(channel).pixels(), plane);
    }
    assert!(image.flags.is_none() && image.flat_gain.is_none());

    let mut mono = LinearImage::from_planar_channels(
        PlanarDesc::new((2, 1), ChannelLayout::Mono),
        [vec![0.5, 1.0]],
    );
    mono.metadata = metadata::full();
    mono.set_flags(PixelFlags::from_bytes(Buffer2::new((2, 1), vec![0, 5])));
    mono.set_flat_gain(Some(FrameGain::Own(Box::new(gain()))));
    let mono = Image::from(mono);
    // Two `f32` samples, two flag bytes, and the gain's 2 nodes of one channel, 4 bytes each.
    assert_eq!(cpu_bytes(&[&mono]), 8 + 2 + 8);
    let bytes = encoded(&mono);
    assert_eq!(
        &bytes[bytes.len() - 2..],
        &[0, 5],
        "the flag plane comes last"
    );
    let decoded = decoded(bytes);
    assert_eq!(
        cpu_bytes(&[&decoded, &mono]),
        2 * (8 + 2 + 8),
        "the read-back gain is the image's own"
    );
    let Pixels::Planar(mono) = &decoded.pixels else {
        panic!("the plane came back interleaved");
    };
    assert_eq!(mono.channel(0).pixels(), &[0.5, 1.0]);
    let ron = |metadata: &ImageMetadata| SerdeFormat::Ron.serialize(metadata).unwrap();
    assert_eq!(ron(&decoded.metadata), ron(&metadata::full()));
    assert_eq!(
        decoded.flags.as_ref().map(PixelFlags::bytes),
        Some(&[0, 5][..])
    );
    assert_eq!(
        decoded
            .flat_gain
            .as_ref()
            .map(|gain| SerdeFormat::Ron.serialize(&**gain).unwrap()),
        Some(SerdeFormat::Ron.serialize(&gain()).unwrap())
    );
}

/// A plane crosses to the stream 256 KiB at a time: the 4 MiB of a 1024 × 1024 mono plane in 16
/// writes, after the header's and the record's.
#[test]
fn a_plane_is_written_in_large_pieces() {
    #[derive(Debug, Default)]
    struct WriteLens(Vec<usize>);

    impl Write for WriteLens {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.push(bytes.len());
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let desc = PlanarDesc::new((1024, 1024), ChannelLayout::Mono);
    let image = Image::from(LinearImage::from_planar_channels(
        desc,
        [vec![0.5; 1024 * 1024]],
    ));
    let mut lens = WriteLens::default();
    ImageCodec.encode(&image, &mut lens).unwrap();
    assert_eq!(lens.0.len(), 2 + 16);
    assert_eq!(lens.0[2..], [256 * 1024; 16]);
}

/// Each malformed payload is refused by the guard meant for it.
#[test]
fn decode_rejects_short_unknown_and_mismatched_payloads() {
    fn error(bytes: Vec<u8>) -> String {
        let byte_len = u64::try_from(bytes.len()).unwrap();
        let error = ImageCodec
            .decode(&mut Cursor::new(bytes), byte_len)
            .map(|_| ())
            .expect_err("the payload is refused");
        ErrorChain::new(&*error).to_string()
    }
    let raster = record(SampleOrder::Interleaved, None, false);
    let planes = |flat_gain, flagged| record(SampleOrder::Planar, flat_gain, flagged);
    let payload = |format: [u8; 2], width: u64, height: u64, record: &[u8]| {
        let mut payload = format.to_vec();
        payload.extend(width.to_le_bytes());
        payload.extend(height.to_le_bytes());
        payload.extend(u64::try_from(record.len()).unwrap().to_le_bytes());
        payload.extend(record);
        payload
    };

    assert_eq!(
        error(vec![0; header_len() - 1]),
        "image cache payload is only 25 bytes"
    );
    for format in [[0, 0], [2, 0], [3, 3]] {
        assert_eq!(
            error(payload(format, 1, 1, &raster)),
            "image cache payload names an unknown color format",
            "{format:?}"
        );
    }
    let mut overlong = payload([3, 0], 1, 1, &raster);
    overlong[18] = u8::MAX;
    assert_eq!(
        error(overlong.clone()),
        format!("image cache payload is only {} bytes", overlong.len())
    );
    assert!(error(payload([3, 0], 1, 1, &[0xFF])).starts_with("image cache record does not read"));
    let mut short = payload([3, 0], 2, 1, &raster);
    short.extend([10, 20, 30, 40, 50]);
    let expected = header_len() + raster.len() + 6;
    assert_eq!(
        error(short),
        format!(
            "image cache payload has length {}, expected {expected}",
            expected - 1
        )
    );
    // 2⁶⁴ − 1 square at 3 bytes a pixel, and a zero side: no image has either.
    assert_eq!(
        error(payload([3, 0], u64::MAX, u64::MAX, &raster)),
        "invalid cached image: 18446744073709551615x18446744073709551615 pixels of 3 bytes \
         overflow usize"
    );
    assert_eq!(
        error(payload([3, 0], 0, 1, &raster)),
        "invalid cached image: width must be positive"
    );
    let mut planar_u8 = payload([1, 0], 1, 1, &planes(None, false));
    planar_u8.push(0);
    assert_eq!(
        error(planar_u8),
        "planar image cache payload has format Mono u8"
    );
    let mut empty_flags = payload([1, 2], 2, 1, &planes(None, true));
    empty_flags.extend([0; 8]);
    empty_flags.extend([0, 0]);
    assert_eq!(
        error(empty_flags),
        "image cache payload is flagged, and its flag plane holds no flag"
    );
    let mut other_gain = payload([1, 2], 3, 1, &planes(Some(gain()), false));
    other_gain.extend([0; 12]);
    assert_eq!(
        error(other_gain),
        "image cache flat gain covers another image"
    );
    // An RGBA image has three planes, its alpha left out, and the gain covers one.
    let mut interleaved_gain = payload(
        [4, 0],
        2,
        1,
        &record(SampleOrder::Interleaved, Some(gain()), false),
    );
    interleaved_gain.extend([0; 8]);
    assert_eq!(
        error(interleaved_gain),
        "image cache flat gain covers another image"
    );
    let zero_side = payload([1, 2], 0, 1, &planes(None, false));
    assert_eq!(
        error(zero_side),
        "invalid cached image: width must be positive"
    );
}

/// Bitcode is not self-describing, so a record from another layout would decode into plausible
/// nonsense. A change of the layout fails this until the pin moves with a bump of `VERSION`;
/// a change of the fixture moves the pin alone.
#[test]
fn record_layout_is_pinned() {
    let bytes = SerdeFormat::Bitcode
        .serialize(&ImageRecord {
            order: SampleOrder::Planar,
            metadata: Cow::Owned(metadata::full()),
            flat_gain: Some(Cow::Owned(gain())),
            flagged: true,
        })
        .unwrap();
    assert_eq!(
        &blake3::hash(&bytes).to_hex()[..16],
        "289e7481d598f989",
        "the record layout moved: bump VERSION and set this pin to the digest, or the pin alone \
         where `metadata::full` changed"
    );
}

/// The registered type carries this codec.
#[test]
fn register_image_type_wires_the_codec() {
    let mut library = Library::default();
    library.add_custom_type(IMAGE_TYPE_ID, image_type());
    let entry = library.custom_type(IMAGE_TYPE_ID).unwrap();
    assert_eq!(entry.name(), "Image");
    assert!(
        format!("{entry:?}").contains("ImageCodec"),
        "the entry holds the codec: {entry:?}"
    );
}
