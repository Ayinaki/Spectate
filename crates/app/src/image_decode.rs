//! Decode images with hard limits so a hostile or accidental payload cannot
//! occupy unbounded memory. The returned byte count is the RGBA size of the
//! decoded frames and feeds the image cache's byte budget.

use std::io::Cursor;
use std::sync::Arc;

use gpui::RenderImage;
use image::AnimationDecoder;
use image::Frame;
use image::ImageDecoder;
use image::ImageFormat;
use smallvec::SmallVec;

/// The largest download that will be sent to the decoder.
pub const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;
/// The largest edge for emotes, avatars and thumbnails.
pub const MAX_DIMENSION: u32 = 1024;
/// Storyboard sheets are grids of tiles, so a full sheet is much wider and
/// taller than one emote. Twitch's low-quality sheet is 800x3600.
pub const MAX_STORYBOARD_DIMENSION: u32 = 4096;
/// A GIF with more frames than this is rejected rather than cached. 7TV accepts
/// uploads up to 1000 frames, and a busy channel set reaches 471, so the cap
/// stays above those while the decoded-byte cap blocks an oversized payload.
pub const MAX_FRAMES: usize = 1024;
/// The total decoded RGBA size of one image. A frame cap alone still allows
/// 1024 frames at 1024x1024 to allocate four gigabytes before the cache sees
/// it.
pub const MAX_DECODED_BYTES: usize = 32 * 1024 * 1024;

pub struct DecodedImage {
    pub image: Arc<RenderImage>,
    pub bytes: usize,
}

#[cfg(test)]
pub fn decode_image(bytes: &[u8]) -> Result<DecodedImage, String> {
    decode_image_with_dimension(bytes, MAX_DIMENSION)
}

/// Decode with a caller-supplied edge limit. The download and decoded-byte
/// caps still apply, so a larger sheet cannot evade the memory budget.
pub fn decode_image_with_dimension(
    bytes: &[u8],
    max_dimension: u32,
) -> Result<DecodedImage, String> {
    if bytes.is_empty() {
        return Err("image was empty".to_string());
    }
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(format!(
            "image download is {} bytes, over the {} byte limit",
            bytes.len(),
            MAX_INPUT_BYTES
        ));
    }

    let format =
        image::guess_format(bytes).map_err(|err| format!("unknown image format: {err}"))?;
    if format == ImageFormat::Gif {
        decode_gif(bytes, max_dimension)
    } else {
        decode_still(bytes, format, max_dimension)
    }
}

fn decode_still(
    bytes: &[u8],
    format: ImageFormat,
    max_dimension: u32,
) -> Result<DecodedImage, String> {
    let reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let (width, height) = reader
        .into_dimensions()
        .map_err(|err| format!("could not read image dimensions: {err}"))?;
    check_dimensions(width, height, max_dimension)?;
    check_decoded_bytes(width as usize * height as usize * 4)?;

    let image = image::load_from_memory_with_format(bytes, format)
        .map_err(|err| format!("could not decode image: {err}"))?;
    let rgba = image.to_rgba8();
    let (width, height) = rgba.dimensions();
    check_dimensions(width, height, max_dimension)?;
    let bytes = rgba.as_raw().len();
    check_decoded_bytes(bytes)?;
    let frame = Frame::new(rgba);

    Ok(DecodedImage {
        image: bgra_image(smallvec::smallvec![frame]),
        bytes,
    })
}

fn decode_gif(bytes: &[u8], max_dimension: u32) -> Result<DecodedImage, String> {
    let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))
        .map_err(|err| format!("could not start GIF decode: {err}"))?;
    let (width, height) = decoder.dimensions();
    check_dimensions(width, height, max_dimension)?;
    check_decoded_bytes(width as usize * height as usize * 4)?;

    let mut frames: SmallVec<[Frame; 1]> = SmallVec::new();
    let mut decoded_bytes = 0usize;
    for frame in decoder.into_frames() {
        if frames.len() == MAX_FRAMES {
            return Err(format!("GIF has more than {MAX_FRAMES} frames"));
        }
        let frame = frame.map_err(|err| format!("could not decode GIF frame: {err}"))?;
        decoded_bytes += frame.buffer().as_raw().len();
        check_decoded_bytes(decoded_bytes)?;
        frames.push(frame);
    }
    if frames.is_empty() {
        return Err("image had no frames".to_string());
    }

    Ok(DecodedImage {
        image: bgra_image(frames),
        bytes: decoded_bytes,
    })
}

fn check_dimensions(width: u32, height: u32, max_dimension: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("image had an empty dimension".to_string());
    }
    if width > max_dimension || height > max_dimension {
        return Err(format!(
            "image is {width}x{height}, over the {max_dimension}px limit"
        ));
    }
    Ok(())
}

fn check_decoded_bytes(bytes: usize) -> Result<(), String> {
    if bytes > MAX_DECODED_BYTES {
        return Err(format!(
            "decoded image is {bytes} bytes, over the {MAX_DECODED_BYTES} byte limit"
        ));
    }
    Ok(())
}

/// GPUI's RenderImage is BGRA; the image crate decodes RGBA.
pub(crate) fn bgra_image(mut frames: SmallVec<[Frame; 1]>) -> Arc<RenderImage> {
    for frame in &mut frames {
        for pixel in frame.buffer_mut().as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
    Arc::new(RenderImage::new(frames))
}

#[cfg(test)]
mod tests {
    use super::{
        MAX_DECODED_BYTES, MAX_DIMENSION, MAX_FRAMES, MAX_INPUT_BYTES, MAX_STORYBOARD_DIMENSION,
        check_decoded_bytes, decode_image, decode_image_with_dimension,
    };
    use std::io::Cursor;
    use std::time::Duration;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(width, height, image::Rgba([40, 80, 120, 255]));
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    fn error(bytes: &[u8]) -> String {
        match decode_image(bytes) {
            Ok(_) => panic!("image should have been rejected"),
            Err(err) => err,
        }
    }

    fn gif(frames: usize) -> Vec<u8> {
        gif_at(2, 2, frames)
    }

    fn gif_at(width: u32, height: u32, frames: usize) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut out);
            for index in 0..frames {
                let pixel = image::Rgba([(index % 255) as u8, 20, 30, 255]);
                let frame = image::Frame::from_parts(
                    image::RgbaImage::from_pixel(width, height, pixel),
                    0,
                    0,
                    image::Delay::from_saturating_duration(Duration::from_millis(20)),
                );
                encoder.encode_frame(frame).unwrap();
            }
        }
        out
    }

    #[test]
    fn decodes_a_normal_png() {
        let decoded = decode_image(&png(64, 32)).unwrap();
        assert_eq!(decoded.bytes, 64 * 32 * 4);
        assert_eq!(decoded.image.frame_count(), 1);
        assert_eq!(decoded.image.size(0).width.0, 64);
        assert_eq!(decoded.image.size(0).height.0, 32);
    }

    #[test]
    fn decoded_pixels_are_bgra() {
        let mut source = image::RgbaImage::new(2, 1);
        source.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
        source.put_pixel(1, 0, image::Rgba([0, 0, 255, 128]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(source)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();

        let decoded = decode_image(png.get_ref()).unwrap();
        assert_eq!(
            decoded.image.as_bytes(0).unwrap(),
            &[0, 0, 255, 255, 255, 0, 0, 128]
        );
    }

    #[test]
    fn keeps_animation_frames() {
        let decoded = decode_image(&gif(3)).unwrap();
        assert_eq!(decoded.image.frame_count(), 3);
        assert_eq!(decoded.bytes, 3 * 2 * 2 * 4);
    }

    #[test]
    fn accepts_the_largest_7tv_animation() {
        let decoded = decode_image(&gif_at(57, 32, 1000)).unwrap();
        assert_eq!(decoded.image.frame_count(), 1000);
        assert_eq!(decoded.bytes, 1000 * 57 * 32 * 4);
    }

    #[test]
    fn rejects_too_many_frames_without_decoding_the_rest() {
        let err = error(&gif(MAX_FRAMES + 1));
        assert!(err.contains("more than"), "{err}");
    }

    #[test]
    fn rejects_oversized_dimensions() {
        let err = error(&png(MAX_DIMENSION + 1, 1));
        assert!(err.contains("over the"), "{err}");
    }

    #[test]
    fn accepts_a_storyboard_sheet_at_its_own_limit() {
        let decoded =
            decode_image_with_dimension(&png(1100, 1240), MAX_STORYBOARD_DIMENSION).unwrap();
        assert_eq!(decoded.image.size(0).width.0, 1100);
        assert_eq!(decoded.image.size(0).height.0, 1240);
        assert_eq!(decoded.bytes, 1100 * 1240 * 4);

        let low = decode_image_with_dimension(&png(800, 3600), MAX_STORYBOARD_DIMENSION).unwrap();
        assert_eq!(low.image.size(0).height.0, 3600);
    }

    #[test]
    fn still_rejects_a_storyboard_over_its_limit() {
        let err = match decode_image_with_dimension(
            &png(MAX_STORYBOARD_DIMENSION + 1, 1),
            MAX_STORYBOARD_DIMENSION,
        ) {
            Ok(_) => panic!("storyboard should have been rejected"),
            Err(err) => err,
        };
        assert!(err.contains("over the"), "{err}");
    }

    #[test]
    fn rejects_oversized_downloads_before_decoding() {
        let err = error(&vec![0u8; MAX_INPUT_BYTES + 1]);
        assert!(err.contains("byte limit"), "{err}");
    }

    #[test]
    fn rejects_a_decoded_image_over_the_total_budget() {
        let err = check_decoded_bytes(MAX_DECODED_BYTES + 1).unwrap_err();
        assert!(err.contains("decoded image"), "{err}");
        assert!(check_decoded_bytes(MAX_DECODED_BYTES).is_ok());
    }
}
