use crate::api::{compress_file, decompress_file, KompakError};
use std::fs;

#[test]
fn reject_partial_and_over_budget_files() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("source");
    let output = dir.path().join("result");
    let decode = |limit| {
        decompress_file(
            input.display().to_string(),
            output.display().to_string(),
            limit,
        )
    };
    let original = vec![42; 600_000];
    let bytes = kompak::compress(&original, &kompak::Config::auto()).unwrap();
    fs::write(&input, &bytes).unwrap();
    assert_eq!(decode(-1).err(), Some(KompakError::InvalidLimit));
    assert_eq!(decode(599_999).err(), Some(KompakError::OutputLimit));
    let mut bad_crc = bytes.clone();
    let last = bytes.len() - 10;
    bad_crc[last] ^= 1;
    fs::write(&input, bad_crc).unwrap();
    assert_eq!(decode(600_000).err(), Some(KompakError::Checksum));
    for malformed in [
        &bytes[..bytes.len() - 1],
        &[&bytes[..], b"x"].concat(),
        b"junk",
    ] {
        fs::write(&input, malformed).unwrap();
        assert_eq!(decode(600_000).err(), Some(KompakError::InvalidStream));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }
    fs::write(&input, bytes).unwrap();
    let report = decode(600_000).unwrap();
    assert!(report.output_written && report.blocks > 1);
    assert_eq!(fs::read(output).unwrap(), original);
}

#[test]
fn skip_unprofitable_files_and_preserve_existing_paths() {
    let dir = tempfile::tempdir().unwrap();
    let input = dir.path().join("source");
    let output = dir.path().join("result");
    let encode = |limit| {
        compress_file(
            input.display().to_string(),
            output.display().to_string(),
            limit,
        )
    };
    for data in [&b""[..], b"abc"] {
        fs::write(&input, data).unwrap();
        assert!(!encode(100).unwrap().output_written);
        assert!(!output.exists());
    }
    assert_eq!(encode(1).err(), Some(KompakError::OutputLimit));
    fs::write(&output, b"keep").unwrap();
    assert_eq!(encode(100).err(), Some(KompakError::DestinationExists));
    assert_eq!(fs::read(output).unwrap(), b"keep");
}

use crate::api::{compress_photo, PhotoReport};
use image::{GenericImageView, ImageDecoder};

fn photo(dir: &std::path::Path) -> Result<PhotoReport, KompakError> {
    let p = |name: &str| dir.join(name).display().to_string();
    compress_photo(p("source"), p("main.webp"), p("thumb.webp"))
}

#[test]
fn rotate_keep_time_and_remove_metadata() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let bytes = include_bytes!("../tests/orientation.jpg");
    fs::write(dir.join("source"), bytes).unwrap();
    let r = photo(dir).unwrap();
    assert!(!r.used_original);
    assert_eq!(r.captured_at.as_deref(), Some("2024-03-21T09:36:42"));
    for (name, dims) in [("main.webp", (400, 800)), ("thumb.webp", (200, 400))] {
        let f = fs::read(dir.join(name)).unwrap();
        let mut dec = image::codecs::webp::WebPDecoder::new(std::io::Cursor::new(f)).unwrap();
        assert_eq!(dec.dimensions(), dims);
        assert!(dec.exif_metadata().unwrap().is_none());
    }
    assert_eq!(photo(dir).err(), Some(KompakError::DestinationExists));
    assert_eq!(fs::read(dir.join("source")).unwrap(), bytes);
}

#[test]
fn transparent_png_and_clean_webp_fallback() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let input = dir.join("source");
    image::RgbaImage::from_pixel(3200, 800, image::Rgba([20, 40, 60, 120]))
        .save_with_format(&input, image::ImageFormat::Png)
        .unwrap();
    let r = photo(dir).unwrap();
    let img = image::open(r.selected_path).unwrap();
    assert_eq!(img.dimensions(), (2560, 640));
    assert_eq!(img.get_pixel(0, 0).0[3], 120);
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let bytes = webp::Encoder::from_rgb(&[0; 300], 10, 10).encode_lossless();
    fs::write(dir.join("source"), &*bytes).unwrap();
    let r = photo(dir).unwrap();
    assert!(r.used_original && !dir.join("main.webp").exists());
    assert_eq!(
        image::open(dir.join("thumb.webp")).unwrap().dimensions(),
        (10, 10)
    );
}

#[test]
fn invalid_photos_publish_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let path = dir.join("source");
    for invalid in [
        &b"invalid"[..],
        include_bytes!("../tests/animated.webp"),
        include_bytes!("../tests/animated.png"),
    ] {
        fs::write(&path, invalid).unwrap();
        assert_eq!(photo(dir).err(), Some(KompakError::InvalidPhoto));
    }
    fs::File::create(&path)
        .unwrap()
        .set_len((32 << 20) + 1)
        .unwrap();
    assert_eq!(photo(dir).err(), Some(KompakError::PhotoLimit));
    // Override JPEG SOF height and width without allocating a huge bitmap.
    let mut jpeg = include_bytes!("../tests/orientation.jpg").to_vec();
    let pos = jpeg.windows(2).position(|v| v == [255, 192]).unwrap();
    jpeg[pos + 5..pos + 9].copy_from_slice(&[32, 0, 32, 0]);
    fs::write(path, jpeg).unwrap();
    assert_eq!(photo(dir).err(), Some(KompakError::PhotoLimit));
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn noisy_photo_retries_with_smaller_dimensions() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut state = 42_u32;
    let mut noise = vec![0; 2560 * 2560 * 3];
    for byte in &mut noise {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        *byte = state as u8;
    }
    image::save_buffer_with_format(
        dir.join("source"),
        &noise,
        2560,
        2560,
        image::ColorType::Rgb8,
        image::ImageFormat::Png,
    )
    .unwrap();
    let report = photo(dir).unwrap();
    assert_eq!((report.width, report.height), (1920, 1920));
    assert!(report.output_bytes <= 5 << 20);
}
