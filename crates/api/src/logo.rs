//! Checking and sanitising an uploaded business logo (owner decision D6-A).
//!
//! The logo is untrusted input that ends up in reports and is served back to browsers, so it is
//! stored only after these checks:
//!
//! - PNG and JPEG: the magic bytes must match the declared type and the header must give a size
//!   of at most [`MAX_SIDE`] × [`MAX_SIDE`] pixels. The bytes are stored unchanged.
//! - SVG: parsed by `usvg` and written back out by it. `usvg` keeps only the drawing (shapes,
//!   paths, gradients, embedded raster images), so scripts, event handlers, `<foreignObject>`,
//!   links, styles and comments do not survive. Its image resolver here loads nothing from disk
//!   or the network and accepts only embedded `data:image/png` and `data:image/jpeg` images,
//!   which get the same checks as an uploaded PNG or JPEG. There are no fonts, so text is
//!   dropped. Compressed SVG (`svgz`) and XML entity declarations are refused before parsing:
//!   the first can inflate far beyond the upload limit, the second can expand a small file into
//!   gigabytes of text (the "billion laughs" attack).

use std::io::Cursor;
use std::sync::{Arc, Mutex};

use axum::http::HeaderMap;
use axum::http::header::CONTENT_TYPE;
use image::{ImageFormat, ImageReader};
use usvg::{ImageHrefResolver, ImageKind, Options, Tree, WriteOptions};

use crate::error::ApiError;

/// The largest logo accepted, in bytes (1 MiB), both as uploaded and, for SVG, as stored.
pub const MAX_BYTES: usize = 1_048_576;
/// The largest width or height of a logo, in pixels (SVG: in user units).
pub const MAX_SIDE: u32 = 4096;

pub const PNG: &str = "image/png";
pub const JPEG: &str = "image/jpeg";
pub const SVG: &str = "image/svg+xml";

const ACCEPTED: &str = "the logo must be image/png, image/jpeg or image/svg+xml";

/// The media type of an upload from its `Content-Type` header: one of [`PNG`], [`JPEG`] or
/// [`SVG`]. Parameters such as `; charset=utf-8` and the letter case are ignored.
pub fn media_type(headers: &HeaderMap) -> Result<&'static str, ApiError> {
    let value = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .ok_or_else(|| ApiError::Validation(ACCEPTED.into()))?;
    let essence = value.split(';').next().unwrap_or_default().trim();
    [PNG, JPEG, SVG]
        .into_iter()
        .find(|known| known.eq_ignore_ascii_case(essence))
        .ok_or_else(|| ApiError::Validation(ACCEPTED.into()))
}

/// The bytes to store for an upload of `media_type`, or `422 validation_error` if it is not an
/// acceptable logo. See the module documentation for the checks.
pub fn sanitize(media_type: &str, bytes: &[u8]) -> Result<Vec<u8>, ApiError> {
    match media_type {
        PNG => check_raster(ImageFormat::Png, bytes).map(|()| bytes.to_vec()),
        JPEG => check_raster(ImageFormat::Jpeg, bytes).map(|()| bytes.to_vec()),
        SVG => sanitize_svg(bytes),
        _ => Err(ApiError::Validation(ACCEPTED.into())),
    }
}

fn invalid(message: &str) -> ApiError {
    ApiError::Validation(message.to_owned())
}

fn check_raster(format: ImageFormat, bytes: &[u8]) -> Result<(), ApiError> {
    let name = if format == ImageFormat::Png {
        "PNG"
    } else {
        "JPEG"
    };
    if image::guess_format(bytes).ok() != Some(format) {
        return Err(ApiError::Validation(format!(
            "the logo is not a {name} file"
        )));
    }
    let (width, height) = ImageReader::with_format(Cursor::new(bytes), format)
        .into_dimensions()
        .map_err(|_| ApiError::Validation(format!("the {name} file cannot be read")))?;
    check_size(width as f32, height as f32)
}

fn check_size(width: f32, height: f32) -> Result<(), ApiError> {
    let side = MAX_SIDE as f32;
    if width > 0.0 && height > 0.0 && width <= side && height <= side {
        Ok(())
    } else {
        Err(ApiError::Validation(format!(
            "the logo must be at most {MAX_SIDE} × {MAX_SIDE} pixels"
        )))
    }
}

fn sanitize_svg(bytes: &[u8]) -> Result<Vec<u8>, ApiError> {
    if bytes.starts_with(&[0x1F, 0x8B]) {
        return Err(invalid("compressed SVG (svgz) is not accepted"));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| invalid("the SVG must be UTF-8 text"))?;
    if text.contains("<!ENTITY") {
        return Err(invalid("the SVG must not declare XML entities"));
    }
    let refused: Arc<Mutex<Option<ApiError>>> = Arc::new(Mutex::new(None));
    let resolver_refused = Arc::clone(&refused);
    let options = Options {
        resources_dir: None,
        image_href_resolver: ImageHrefResolver {
            resolve_data: Box::new(move |mime, data, _| {
                let kind = embedded_image(mime, data);
                match kind {
                    Ok(kind) => kind,
                    Err(error) => {
                        if let Ok(mut slot) = resolver_refused.lock() {
                            slot.get_or_insert(error);
                        }
                        None
                    }
                }
            }),
            resolve_string: Box::new(|_, _| None),
        },
        fontdb: Arc::new(usvg::fontdb::Database::new()),
        style_sheet: None,
        ..Options::default()
    };
    let tree = Tree::from_data(bytes, &options).map_err(|_| invalid("the SVG cannot be read"))?;
    if let Some(error) = refused.lock().ok().and_then(|mut slot| slot.take()) {
        return Err(error);
    }
    let size = tree.size();
    check_size(size.width(), size.height())?;
    let sanitized = tree.to_string(&WriteOptions::default()).into_bytes();
    if sanitized.len() > MAX_BYTES {
        return Err(invalid("the SVG is larger than 1 MiB once sanitised"));
    }
    Ok(sanitized)
}

/// What an embedded `data:` image becomes: kept if it is a PNG or JPEG that passes the same
/// checks as an uploaded one, dropped (`Ok(None)`) if it is any other type, refused if it claims
/// to be a PNG or JPEG and is not an acceptable one.
fn embedded_image(mime: &str, data: Arc<Vec<u8>>) -> Result<Option<ImageKind>, ApiError> {
    match mime {
        PNG => {
            check_raster(ImageFormat::Png, &data)?;
            Ok(Some(ImageKind::PNG(data)))
        }
        JPEG | "image/jpg" => {
            check_raster(ImageFormat::Jpeg, &data)?;
            Ok(Some(ImageKind::JPEG(data)))
        }
        _ => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::HeaderValue;

    fn headers(content_type: Option<&'static str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(value) = content_type {
            headers.insert(CONTENT_TYPE, HeaderValue::from_static(value));
        }
        headers
    }

    #[test]
    fn media_types_ignore_parameters_and_case() {
        assert_eq!(media_type(&headers(Some("image/png"))).unwrap(), PNG);
        assert_eq!(media_type(&headers(Some("IMAGE/JPEG"))).unwrap(), JPEG);
        assert_eq!(
            media_type(&headers(Some("image/svg+xml; charset=utf-8"))).unwrap(),
            SVG
        );
        for bad in [None, Some("image/gif"), Some("image/svg"), Some("")] {
            assert!(
                matches!(media_type(&headers(bad)), Err(ApiError::Validation(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn sizes_must_be_positive_and_at_most_4096() {
        assert!(check_size(4096.0, 4096.0).is_ok());
        assert!(check_size(0.5, 1.0).is_ok());
        for (width, height) in [(4096.5, 1.0), (1.0, 4097.0), (0.0, 1.0), (f32::NAN, 1.0)] {
            assert!(check_size(width, height).is_err(), "{width} {height}");
        }
    }

    #[test]
    fn unknown_media_types_are_refused() {
        assert!(matches!(
            sanitize("image/gif", b"GIF89a"),
            Err(ApiError::Validation(_))
        ));
    }
}
