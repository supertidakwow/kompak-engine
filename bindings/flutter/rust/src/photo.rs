use crate::api::{KompakError as E, PhotoReport};
use image::{imageops::FilterType, DynamicImage, ImageDecoder, ImageFormat};
use std::{
    fs::File,
    io::{Cursor, Read, Write},
    path::Path,
};
use tempfile::NamedTempFile;

const INPUT: u64 = 32 << 20;
const OUTPUT: usize = 5 << 20;

fn capture_time(raw: Vec<u8>) -> Option<String> {
    let tags = exif::Reader::new().read_raw(raw).ok()?;
    let field = tags.get_field(exif::Tag::DateTimeOriginal, exif::In::PRIMARY)?;
    let exif::Value::Ascii(values) = &field.value else {
        return None;
    };
    let t = exif::DateTime::from_ascii(values.first()?).ok()?;
    Some(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        t.year, t.month, t.day, t.hour, t.minute, t.second
    ))
}

fn decode(mut decoder: impl ImageDecoder) -> Result<(DynamicImage, Option<String>), E> {
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 40_000_000 {
        return Err(E::PhotoLimit);
    }
    let orientation = decoder.orientation().map_err(|_| E::InvalidPhoto)?;
    let time = decoder
        .exif_metadata()
        .map_err(|_| E::InvalidPhoto)?
        .and_then(capture_time);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|_| E::InvalidPhoto)?;
    img.apply_orientation(orientation);
    Ok((img, time))
}

// Reuse only containers that cannot carry additional metadata chunks.
// Unknown chunks or bytes after the image force a fresh pixel-only encode.
fn clean(data: &[u8], format: ImageFormat) -> bool {
    match format {
        ImageFormat::Png => {
            let mut rest = data.get(8..).unwrap_or_default();
            while let [a, b, c, d, kind @ ..] = rest {
                let len = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
                if len > rest.len().saturating_sub(12) {
                    return false;
                }
                match kind.get(..4) {
                    Some(b"IEND") => return rest.len() == 12 && len == 0,
                    Some(b"IHDR" | b"PLTE" | b"IDAT" | b"tRNS" | b"sRGB" | b"gAMA" | b"cHRM") => (),
                    _ => return false,
                }
                let Some(next) = rest.get(len + 12..) else {
                    return false;
                };
                rest = next;
            }
            false
        }
        ImageFormat::WebP => {
            // Simple VP8/VP8L only, no extended container.
            let Some(header) = data.first_chunk::<20>() else {
                return false;
            };
            let len = u32::from_le_bytes([header[16], header[17], header[18], header[19]]) as u64;
            matches!(&header[12..16], b"VP8 " | b"VP8L")
                && len + (len % 2) + 20 == data.len() as u64
        }
        ImageFormat::Jpeg => {
            // Reject all application segments except a standard thumbnail-free JFIF.
            let mut jfif = false;
            for (i, pair) in data.windows(2).enumerate() {
                match pair {
                    [255, 224]
                        if !jfif
                            && i == 2
                            && data.get(4..11) == Some(b"\x00\x10JFIF\0")
                            && data.get(18..20) == Some(&[0, 0]) =>
                    {
                        jfif = true
                    }
                    [255, 224..=239 | 254] => return false,
                    [255, 217] => return i + 2 == data.len(),
                    _ => (),
                }
            }
            false
        }
        _ => false,
    }
}

fn fit(img: DynamicImage, side: u32) -> DynamicImage {
    if img.width().max(img.height()) > side {
        img.resize(side, side, FilterType::Triangle)
    } else {
        img
    }
}

fn encode(img: &DynamicImage, quality: f32) -> Result<webp::WebPMemory, E> {
    let pixels = img.to_rgba8();
    webp::Encoder::from_rgba(&pixels, img.width(), img.height())
        .encode_simple(false, quality)
        .map_err(|_| E::Encode)
}

fn stage(path: &str, bytes: &[u8]) -> Result<NamedTempFile, E> {
    let dir = Path::new(path)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    Ok(tmp)
}

pub(super) fn prepare(input: String, output: String, thumb: String) -> Result<PhotoReport, E> {
    if output == thumb || Path::new(&output).try_exists()? || Path::new(&thumb).try_exists()? {
        return Err(E::DestinationExists);
    }
    let file = File::open(&input)?;
    let size = file.metadata()?.len();
    if size > INPUT {
        return Err(E::PhotoLimit);
    }
    let mut data = Vec::with_capacity(size as usize);
    file.take(INPUT + 1).read_to_end(&mut data)?;
    if data.len() as u64 > INPUT {
        return Err(E::PhotoLimit);
    }
    let format = image::guess_format(&data).map_err(|_| E::InvalidPhoto)?;
    let cursor = Cursor::new(&data);
    let (img, captured_at) = match format {
        ImageFormat::Jpeg => {
            decode(image::codecs::jpeg::JpegDecoder::new(cursor).map_err(|_| E::InvalidPhoto)?)?
        }
        ImageFormat::Png => {
            let dec = image::codecs::png::PngDecoder::new(cursor).map_err(|_| E::InvalidPhoto)?;
            if dec.is_apng().map_err(|_| E::InvalidPhoto)? {
                return Err(E::InvalidPhoto);
            }
            decode(dec)?
        }
        ImageFormat::WebP => {
            let dec = image::codecs::webp::WebPDecoder::new(cursor).map_err(|_| E::InvalidPhoto)?;
            if dec.has_animation() {
                return Err(E::InvalidPhoto);
            }
            decode(dec)?
        }
        _ => return Err(E::InvalidPhoto),
    };
    let small = img.width().max(img.height()) <= 2560;
    let mut img = fit(img, 2560);
    let mut bytes = encode(&img, 90.)?;
    let used_original =
        small && data.len() <= OUTPUT && data.len() <= bytes.len() && clean(&data, format);
    if !used_original && bytes.len() > OUTPUT {
        img = fit(img, 1920);
        bytes = encode(&img, 85.)?;
        if bytes.len() > OUTPUT {
            return Err(E::OutputLimit);
        }
    }
    let (width, height) = (img.width(), img.height());
    let preview = encode(&fit(img, 400), 80.)?;
    let thumbnail = stage(&thumb, &preview)?;
    let main = if used_original {
        None
    } else {
        Some(stage(&output, &bytes)?)
    };
    // Roll back our preview if another writer claims the main destination.
    drop(thumbnail.persist_noclobber(&thumb).map_err(|e| e.error)?);
    if let Some(tmp) = main {
        if let Err(err) = tmp.persist_noclobber(&output) {
            std::fs::remove_file(&thumb)?;
            return Err(err.error.into());
        }
    }
    Ok(PhotoReport {
        original_bytes: data.len() as u32,
        output_bytes: if used_original {
            data.len()
        } else {
            bytes.len()
        } as u32,
        thumbnail_bytes: preview.len() as u32,
        width,
        height,
        used_original,
        captured_at,
        selected_path: if used_original { input } else { output },
        format: match (used_original, format) {
            (true, ImageFormat::Jpeg) => "jpeg",
            (true, ImageFormat::Png) => "png",
            _ => "webp",
        }
        .into(),
    })
}
