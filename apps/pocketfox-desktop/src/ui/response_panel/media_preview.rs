use eframe::egui;
use image::{ImageFormat, ImageReader, Limits};
use pocketfox_core::ResponseBody;
use std::{
    io::Cursor,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::Duration,
};

const MAX_ENCODED_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u32 = 8192;
const MAX_IMAGE_PIXELS: u64 = 8 * 1024 * 1024;
const MAX_DECODED_IMAGE_BYTES: u64 = 40 * 1024 * 1024;

pub(in crate::ui) struct Cache {
    body_pointer: usize,
    body_length: usize,
    pending: Option<Receiver<Result<DecodedPixels, String>>>,
    decoded: Option<Result<DecodedImage, String>>,
}

struct DecodedImage {
    texture: egui::TextureHandle,
    width: u32,
    height: u32,
    format: ImageFormat,
}

type DecodedPixels = (egui::ColorImage, u32, u32, ImageFormat);

pub(super) fn render(ui: &mut egui::Ui, body: &ResponseBody, cache: &mut Option<Cache>) {
    let body_pointer = body as *const ResponseBody as usize;
    let body_length = usize::try_from(body.len()).unwrap_or(usize::MAX);
    if cache.as_ref().is_none_or(|existing| {
        existing.body_pointer != body_pointer || existing.body_length != body_length
    }) {
        let (pending, decoded) = if body_length > MAX_ENCODED_IMAGE_BYTES {
            (None, Some(Err(oversized_image_message(body_length))))
        } else {
            match body.read_all() {
                Ok(body) => {
                    let (sender, receiver) = mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = sender.send(decode_image(&body));
                    });
                    (Some(receiver), None)
                }
                Err(error) => (
                    None,
                    Some(Err(format!("Could not read response body: {error}"))),
                ),
            }
        };
        *cache = Some(Cache {
            body_pointer,
            body_length,
            pending,
            decoded,
        });
    }

    let cache = cache.as_mut().expect("image preview cache is initialized");
    if let Some(receiver) = cache.pending.as_ref() {
        match receiver.try_recv() {
            Ok(Ok((image, width, height, format))) => {
                cache.decoded = Some(Ok(DecodedImage {
                    texture: ui.ctx().load_texture(
                        format!("response-image-{body_pointer}-{body_length}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    ),
                    width,
                    height,
                    format,
                }));
                cache.pending = None;
            }
            Ok(Err(error)) => {
                cache.decoded = Some(Err(error));
                cache.pending = None;
            }
            Err(TryRecvError::Disconnected) => {
                cache.decoded = Some(Err("Image decoder stopped unexpectedly.".into()));
                cache.pending = None;
            }
            Err(TryRecvError::Empty) => {
                ui.ctx().request_repaint_after(Duration::from_millis(50));
            }
        }
    }

    match &cache.decoded {
        None => {
            ui.label("Decoding image preview…");
        }
        Some(Ok(decoded)) => {
            ui.label(format!(
                "{} · {} × {}",
                image_format_label(decoded.format),
                decoded.width,
                decoded.height
            ));
            let max_size = preview_max_size(ui.available_width(), decoded.height);
            ui.add(egui::Image::new(&decoded.texture).max_size(max_size));
        }
        Some(Err(error)) => {
            ui.colored_label(egui::Color32::from_rgb(242, 122, 122), error);
        }
    }
}

fn preview_max_size(available_width: f32, image_height: u32) -> egui::Vec2 {
    egui::vec2(available_width.max(1.0), image_height as f32)
}

fn decode_image(body: &[u8]) -> Result<(egui::ColorImage, u32, u32, ImageFormat), String> {
    if body.len() > MAX_ENCODED_IMAGE_BYTES {
        return Err(oversized_image_message(body.len()));
    }

    let dimension_reader = ImageReader::new(Cursor::new(body))
        .with_guessed_format()
        .map_err(|error| format!("Could not inspect image: {error}"))?;
    let format = dimension_reader.format().ok_or_else(|| {
        "Unsupported image format; save the raw response to open it externally.".to_owned()
    })?;
    if !matches!(
        format,
        ImageFormat::Png
            | ImageFormat::Jpeg
            | ImageFormat::Bmp
            | ImageFormat::Gif
            | ImageFormat::Ico
            | ImageFormat::Tiff
            | ImageFormat::WebP
    ) {
        return Err(format!(
            "{} preview is not supported yet; save the raw response to open it externally.",
            image_format_label(format)
        ));
    }
    let (width, height) = dimension_reader
        .into_dimensions()
        .map_err(|error| format!("Could not read image dimensions: {error}"))?;
    let pixels = u64::from(width) * u64::from(height);
    if width > MAX_IMAGE_DIMENSION || height > MAX_IMAGE_DIMENSION || pixels > MAX_IMAGE_PIXELS {
        return Err(format!(
            "Image dimensions {width} × {height} exceed the inline preview limit. Save the raw response to open it externally."
        ));
    }

    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODED_IMAGE_BYTES);
    let mut reader = ImageReader::new(Cursor::new(body))
        .with_guessed_format()
        .map_err(|error| format!("Could not inspect image: {error}"))?;
    reader.limits(limits);
    let decoded = reader
        .decode()
        .map_err(|error| format!("Could not decode image: {error}"))?;
    let rgba = decoded.to_rgba8();
    let image =
        egui::ColorImage::from_rgba_unmultiplied([width as usize, height as usize], rgba.as_raw());
    Ok((image, width, height, format))
}

fn oversized_image_message(body_length: usize) -> String {
    format!(
        "Image is {} MiB; inline preview is limited to {} MiB. Save the raw response to view it externally.",
        body_length.div_ceil(1024 * 1024),
        MAX_ENCODED_IMAGE_BYTES / 1024 / 1024
    )
}

fn image_format_label(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Bmp => "BMP",
        ImageFormat::Gif => "GIF",
        ImageFormat::Ico => "ICO",
        ImageFormat::Tiff => "TIFF",
        ImageFormat::WebP => "WebP",
        _ => "Image",
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_ENCODED_IMAGE_BYTES, decode_image, preview_max_size};
    use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
    use std::io::Cursor;

    #[test]
    fn preview_uses_scrollable_height_and_fits_the_available_width() {
        assert_eq!(
            preview_max_size(200.0, 160),
            eframe::egui::vec2(200.0, 160.0)
        );
        assert_eq!(preview_max_size(0.0, 160).x, 1.0);
    }

    #[test]
    fn decodes_small_png_and_reports_dimensions() {
        let source = DynamicImage::ImageRgba8(RgbaImage::from_pixel(2, 1, Rgba([10, 20, 30, 255])));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::Png).unwrap();

        let (image, width, height, format) = decode_image(bytes.get_ref()).unwrap();
        assert_eq!((width, height), (2, 1));
        assert_eq!(format, ImageFormat::Png);
        assert_eq!(image.size, [2, 1]);
    }

    #[test]
    fn decodes_small_jpeg_and_reports_format() {
        let source = DynamicImage::ImageRgb8(RgbImage::from_pixel(3, 2, Rgb([10, 20, 30])));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::Jpeg).unwrap();

        let (image, width, height, format) = decode_image(bytes.get_ref()).unwrap();
        assert_eq!((width, height), (3, 2));
        assert_eq!(format, ImageFormat::Jpeg);
        assert_eq!(image.size, [3, 2]);
    }

    #[test]
    fn decodes_small_gif_and_reports_format() {
        let body = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";
        let (image, width, height, format) = decode_image(body).unwrap();
        assert_eq!((width, height), (1, 1));
        assert_eq!(format, ImageFormat::Gif);
        assert_eq!(image.size, [1, 1]);
    }

    #[test]
    fn decodes_small_webp_and_reports_format() {
        let source = DynamicImage::ImageRgb8(RgbImage::from_pixel(3, 2, Rgb([10, 20, 30])));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::WebP).unwrap();

        let (image, width, height, format) = decode_image(bytes.get_ref()).unwrap();
        assert_eq!((width, height), (3, 2));
        assert_eq!(format, ImageFormat::WebP);
        assert_eq!(image.size, [3, 2]);
    }

    #[test]
    fn decodes_small_tiff_and_reports_format() {
        let source = DynamicImage::ImageRgb8(RgbImage::from_pixel(3, 2, Rgb([10, 20, 30])));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::Tiff).unwrap();

        let (image, width, height, format) = decode_image(bytes.get_ref()).unwrap();
        assert_eq!((width, height), (3, 2));
        assert_eq!(format, ImageFormat::Tiff);
        assert_eq!(image.size, [3, 2]);
    }

    #[test]
    fn decodes_small_bmp_and_reports_format() {
        let source = DynamicImage::ImageRgb8(RgbImage::from_pixel(3, 2, Rgb([10, 20, 30])));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::Bmp).unwrap();

        let (image, width, height, format) = decode_image(bytes.get_ref()).unwrap();
        assert_eq!((width, height), (3, 2));
        assert_eq!(format, ImageFormat::Bmp);
        assert_eq!(image.size, [3, 2]);
    }

    #[test]
    fn decodes_small_ico_with_png_payload() {
        let source = DynamicImage::ImageRgba8(RgbaImage::from_pixel(1, 1, Rgba([10, 20, 30, 255])));
        let mut png = Cursor::new(Vec::new());
        source.write_to(&mut png, ImageFormat::Png).unwrap();
        let png = png.into_inner();
        let mut ico = Vec::with_capacity(22 + png.len());
        ico.extend_from_slice(&[0, 0, 1, 0, 1, 0]);
        ico.extend_from_slice(&[1, 1, 0, 0, 1, 0, 32, 0]);
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&22_u32.to_le_bytes());
        ico.extend_from_slice(&png);

        let (image, width, height, format) = decode_image(&ico).unwrap();
        assert_eq!((width, height), (1, 1));
        assert_eq!(format, ImageFormat::Ico);
        assert_eq!(image.size, [1, 1]);
    }

    #[test]
    fn rejects_oversized_image_before_decoding() {
        let body = vec![0; MAX_ENCODED_IMAGE_BYTES + 1];
        assert!(
            decode_image(&body)
                .unwrap_err()
                .contains("inline preview is limited")
        );
    }

    #[test]
    fn rejects_image_exceeding_dimension_limit_before_decoding() {
        let source = DynamicImage::ImageRgb8(RgbImage::from_pixel(
            super::MAX_IMAGE_DIMENSION + 1,
            1,
            Rgb([10, 20, 30]),
        ));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::Png).unwrap();

        let error = decode_image(bytes.get_ref()).unwrap_err();
        assert!(error.contains("dimensions"));
        assert!(error.contains("exceed the inline preview limit"));
    }

    #[test]
    fn rejects_image_exceeding_pixel_limit_before_decoding() {
        let source = DynamicImage::ImageRgb8(RgbImage::from_pixel(3000, 3000, Rgb([10, 20, 30])));
        let mut bytes = Cursor::new(Vec::new());
        source.write_to(&mut bytes, ImageFormat::Png).unwrap();

        let error = decode_image(bytes.get_ref()).unwrap_err();
        assert!(error.contains("dimensions"));
        assert!(error.contains("exceed the inline preview limit"));
    }

    #[test]
    fn rejects_unknown_image_format() {
        assert!(
            decode_image(b"not an image")
                .unwrap_err()
                .contains("Unsupported image format")
        );
    }
}
