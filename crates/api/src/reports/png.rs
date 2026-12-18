//! A report SVG as a PNG (spec §8.3): the Sankey the app, the SVG endpoint and the PDF draw,
//! rasterised on the server with `resvg` so that the picture looks the same on every machine.
//!
//! Only the bundled Inter fonts ([`FONTS`]) are known to the renderer: no system font is ever
//! loaded, and the SVG can load nothing from disk or the network, so the PNG never depends on
//! the machine it was made on.

use std::sync::{Arc, LazyLock};

use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use resvg::tiny_skia::{Pixmap, Transform};
use usvg::fontdb::{Database, Source};
use usvg::{ImageHrefResolver, Options, Tree};

use super::fonts::{FONT_FAMILY, FONTS};
use crate::error::ApiError;

/// The most pixels a PNG may have, width × height after scaling. At 4 bytes a pixel the pixmap
/// takes 64 MB at the limit; the default 2400 × 1200 takes 11.5 MB.
pub const MAX_PIXELS: u64 = 16_000_000;

/// Whether a picture of `width` × `height` pixels is within [`MAX_PIXELS`] and not empty.
pub fn fits(width: u64, height: u64) -> bool {
    width > 0 && height > 0 && width.saturating_mul(height) <= MAX_PIXELS
}

/// The font database of the renderer: the bundled fonts and nothing else. Parsed once.
static FONT_DATABASE: LazyLock<Arc<Database>> = LazyLock::new(|| {
    let mut database = Database::new();
    for font in FONTS {
        database.load_font_source(Source::Binary(Arc::new(font)));
    }
    Arc::new(database)
});

/// The options of the parser: the bundled fonts, Inter as the default family, no resources
/// directory, and every `<image>` refused, so that an SVG can load nothing.
fn options() -> Options<'static> {
    Options {
        resources_dir: None,
        font_family: FONT_FAMILY.to_owned(),
        fontdb: Arc::clone(&FONT_DATABASE),
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(|_, _, _| None),
            resolve_string: Box::new(|_, _| None),
        },
        style_sheet: None,
        ..Options::default()
    }
}

/// Renders `svg` as a PNG, `scale` times as large as the SVG's own size in px, on the white
/// background the SVG paints.
///
/// The picture is `width × scale` by `height × scale` pixels and must not have more than
/// [`MAX_PIXELS`]; a larger one, or a `scale` of 0, is `422 validation_error`. An SVG that
/// cannot be read is a fault of the server (`500`), not of the client: the SVG is always our
/// own.
pub fn svg_to_png(svg: &str, scale: u32) -> Result<Vec<u8>, ApiError> {
    let tree = Tree::from_str(svg, &options())
        .map_err(|error| ApiError::Backend(format!("the report SVG cannot be read: {error}")))?;
    let natural = tree.size().to_int_size();
    let size = natural
        .width()
        .checked_mul(scale)
        .zip(natural.height().checked_mul(scale))
        .filter(|(width, height)| fits(u64::from(*width), u64::from(*height)));
    let Some((width, height)) = size else {
        return Err(ApiError::Validation(format!(
            "the picture must have at least 1 and at most {MAX_PIXELS} pixels"
        )));
    };
    let mut pixmap = Pixmap::new(width, height)
        .ok_or_else(|| ApiError::Backend(format!("a {width} x {height} pixmap cannot be made")))?;
    let factor = scale as f32;
    resvg::render(
        &tree,
        Transform::from_scale(factor, factor),
        &mut pixmap.as_mut(),
    );
    // The SVG paints an opaque background, so the pixels are the same demultiplied or not.
    // Consuming the pixmap avoids the copy `Pixmap::encode_png` makes.
    let rgba = pixmap.take_demultiplied();
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&rgba, width, height, ExtendedColorType::Rgba8)
        .map_err(|error| ApiError::Backend(format!("the PNG cannot be encoded: {error}")))?;
    Ok(png)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED_SQUARE: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"30\" \
        viewBox=\"0 0 40 30\"><rect width=\"40\" height=\"30\" fill=\"#FFFFFF\"/>\
        <rect x=\"10\" y=\"10\" width=\"10\" height=\"10\" fill=\"#C62828\"/></svg>";

    fn decode(png: &[u8]) -> image::RgbaImage {
        image::load_from_memory(png).unwrap().to_rgba8()
    }

    #[test]
    fn renders_at_the_scale() {
        for scale in 1..=3 {
            let image = decode(&svg_to_png(RED_SQUARE, scale).unwrap());
            assert_eq!(image.dimensions(), (40 * scale, 30 * scale));
            assert_eq!(image.get_pixel(1, 1).0, [255, 255, 255, 255]);
            let inside = 15 * scale;
            assert_eq!(image.get_pixel(inside, inside).0, [0xC6, 0x28, 0x28, 255]);
        }
    }

    #[test]
    fn the_pixel_limit_is_16_million() {
        assert!(fits(4000, 4000));
        assert!(fits(8000, 2000));
        assert!(!fits(4000, 4001));
        assert!(!fits(0, 10));
        assert!(!fits(10, 0));
        assert!(!fits(u64::MAX, u64::MAX));
    }

    #[test]
    fn refuses_zero_scale_and_oversize() {
        for scale in [0, 5_000, u32::MAX] {
            assert!(
                matches!(svg_to_png(RED_SQUARE, scale), Err(ApiError::Validation(_))),
                "{scale}"
            );
        }
        let wide = RED_SQUARE.replace(
            "width=\"40\" height=\"30\" viewBox",
            "width=\"4000\" height=\"4001\" viewBox",
        );
        assert!(matches!(svg_to_png(&wide, 1), Err(ApiError::Validation(_))));
    }

    #[test]
    fn unreadable_svg_is_a_server_fault() {
        assert!(matches!(svg_to_png("<svg", 1), Err(ApiError::Backend(_))));
    }

    #[test]
    fn only_the_bundled_fonts_are_known() {
        assert_eq!(FONT_DATABASE.len(), 4);
        assert!(
            FONT_DATABASE
                .faces()
                .all(|face| face.families.iter().any(|(name, _)| name == FONT_FAMILY))
        );
    }

    #[test]
    fn images_are_not_loaded() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" \
            xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"20\" height=\"20\" \
            viewBox=\"0 0 20 20\"><rect width=\"20\" height=\"20\" fill=\"#FFFFFF\"/>\
            <image width=\"20\" height=\"20\" xlink:href=\"file:///etc/passwd\"/>\
            <image width=\"20\" height=\"20\" xlink:href=\"https://example.invalid/x.png\"/></svg>";
        let image = decode(&svg_to_png(svg, 1).unwrap());
        assert!(image.pixels().all(|pixel| pixel.0 == [255, 255, 255, 255]));
    }

    #[test]
    fn text_is_drawn_with_the_bundled_font() {
        let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"60\" \
            viewBox=\"0 0 200 60\"><rect width=\"200\" height=\"60\" fill=\"#FFFFFF\"/>\
            <text x=\"10\" y=\"40\" font-family=\"Inter\" font-size=\"32\" fill=\"#000000\">Hola</text>\
            </svg>";
        let image = decode(&svg_to_png(svg, 2).unwrap());
        assert!(image.pixels().any(|pixel| pixel.0[0] < 64));
    }
}
