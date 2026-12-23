//! Makes the icon files from `packaging/icon/gridflow.svg`: run
//! `cargo run -p gridflow-desktop --example make_icons` after changing the SVG and commit the
//! result. It writes, beside the SVG:
//!
//! - `gridflow-256.png`: the window's icon and the Linux packages;
//! - `gridflow.ico`: the Windows executable and installer;
//! - `gridflow.icns`: the macOS app.
//!
//! ICO and ICNS are only containers of images, so they are written here by hand.

use std::error::Error;
use std::io::Cursor;
use std::path::Path;

use image::{ImageFormat, RgbaImage};
use resvg::tiny_skia::{Pixmap, Transform};
use usvg::{Options, Tree};

const ICO_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// The types of an ICNS that hold a PNG, with their size in pixels.
const ICNS_TYPES: [(&[u8; 4], u32); 8] = [
    (b"ic11", 32),
    (b"ic12", 64),
    (b"ic07", 128),
    (b"ic13", 256),
    (b"ic08", 256),
    (b"ic14", 512),
    (b"ic09", 512),
    (b"ic10", 1024),
];

fn main() -> Result<(), Box<dyn Error>> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packaging/icon");
    let svg = std::fs::read(folder.join("gridflow.svg"))?;
    let tree = Tree::from_data(&svg, &Options::default())?;
    std::fs::write(folder.join("gridflow-256.png"), png(&draw(&tree, 256)?)?)?;
    std::fs::write(folder.join("gridflow.ico"), ico(&tree)?)?;
    std::fs::write(folder.join("gridflow.icns"), icns(&tree)?)?;
    Ok(())
}

fn draw(tree: &Tree, size: u32) -> Result<RgbaImage, Box<dyn Error>> {
    let mut pixels = Pixmap::new(size, size).ok_or("no size")?;
    let scale = size as f32 / tree.size().width();
    resvg::render(
        tree,
        Transform::from_scale(scale, scale),
        &mut pixels.as_mut(),
    );
    let plain = pixels
        .pixels()
        .iter()
        .flat_map(|pixel| {
            let color = pixel.demultiply();
            [color.red(), color.green(), color.blue(), color.alpha()]
        })
        .collect();
    Ok(RgbaImage::from_raw(size, size, plain).ok_or("bad size")?)
}

fn png(image: &RgbaImage) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png)?;
    Ok(bytes.into_inner())
}

/// A bitmap as an ICO holds it: a header that counts the mask in the height, BGRA rows from the
/// bottom up, and an empty mask (the alpha channel says what is transparent).
fn bitmap(image: &RgbaImage) -> Vec<u8> {
    let (width, height) = image.dimensions();
    let mut bytes = Vec::new();
    for field in [40, width, height * 2] {
        bytes.extend(field.to_le_bytes());
    }
    bytes.extend(1u16.to_le_bytes());
    bytes.extend(32u16.to_le_bytes());
    bytes.extend([0; 24]);
    for row in (0..height).rev() {
        for column in 0..width {
            let [red, green, blue, alpha] = image.get_pixel(column, row).0;
            bytes.extend([blue, green, red, alpha]);
        }
    }
    let mask_row = width.div_ceil(32) * 4;
    bytes.resize(bytes.len() + (mask_row * height) as usize, 0);
    bytes
}

/// Bitmaps for the small sizes, which some Windows programs read only in that form, and a PNG
/// for 256 px.
fn ico(tree: &Tree) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut directory = Vec::new();
    for field in [0, 1, ICO_SIZES.len() as u16] {
        directory.extend(field.to_le_bytes());
    }
    let first = 6 + 16 * ICO_SIZES.len();
    let mut images = Vec::new();
    for size in ICO_SIZES {
        let image = draw(tree, size)?;
        let bytes = if size == 256 {
            png(&image)?
        } else {
            bitmap(&image)
        };
        let side = u8::try_from(size).unwrap_or(0); // 0 means 256
        directory.extend([side, side, 0, 0]);
        directory.extend(1u16.to_le_bytes());
        directory.extend(32u16.to_le_bytes());
        directory.extend(u32::try_from(bytes.len())?.to_le_bytes());
        directory.extend(u32::try_from(first + images.len())?.to_le_bytes());
        images.extend(bytes);
    }
    directory.extend(images);
    Ok(directory)
}

fn icns(tree: &Tree) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut entries = Vec::new();
    for (kind, size) in ICNS_TYPES {
        let bytes = png(&draw(tree, size)?)?;
        entries.extend(kind);
        entries.extend(u32::try_from(bytes.len() + 8)?.to_be_bytes());
        entries.extend(bytes);
    }
    let mut file = b"icns".to_vec();
    file.extend(u32::try_from(entries.len() + 8)?.to_be_bytes());
    file.extend(entries);
    Ok(file)
}
