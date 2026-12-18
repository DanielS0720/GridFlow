//! The fonts every report is drawn with (owner decision D5-A): Inter 4.1, SIL Open Font
//! License 1.1, bundled in the program so that the SVG, the PNG and the PDF look the same on
//! every machine and never fall back to a system font. Provenance and checksums are in
//! `assets/fonts/README.md`; the licence is `assets/fonts/OFL.txt`.

/// The family name every report text uses.
pub const FONT_FAMILY: &str = "Inter";

/// The static Inter TTFs, in weight order: Regular (400), Medium (500), SemiBold (600) and
/// Bold (700).
pub static FONTS: [&[u8]; 4] = [
    include_bytes!("../../../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../../../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../../../../assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("../../../../assets/fonts/Inter-Bold.ttf"),
];

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;

    const README: &str = include_str!("../../../../assets/fonts/README.md");

    /// The SHA-256 of each file of [`FONTS`], as recorded in `assets/fonts/README.md`.
    const SHA256: [(&str, &str); 4] = [
        (
            "Inter-Regular.ttf",
            "40d692fce188e4471e2b3cba937be967878f631ad3ebbbdcd587687c7ebe0c82",
        ),
        (
            "Inter-Medium.ttf",
            "97ad806f526e41546d46365bb3a393145f75b7b1568913db74549ad8b8dba872",
        ),
        (
            "Inter-SemiBold.ttf",
            "78a843fade9d4612a5567302fb595b56976eb5fcebf4fea5a5912d638bafcde3",
        ),
        (
            "Inter-Bold.ttf",
            "288316099b1e0a47a4716d159098005eef7c0066921f34e3200393dbdb01947f",
        ),
    ];

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The four-letter tags of the tables of a TrueType font.
    fn table_tags(font: &[u8]) -> Vec<String> {
        let count = usize::from(u16::from_be_bytes([font[4], font[5]]));
        (0..count)
            .map(|index| {
                let start = 12 + 16 * index;
                String::from_utf8_lossy(&font[start..start + 4]).into_owned()
            })
            .collect()
    }

    #[test]
    fn fonts_match_the_recorded_checksums() {
        for (font, (file, sha)) in FONTS.iter().zip(SHA256) {
            assert_eq!(hex(&Sha256::digest(font)), sha, "{file}");
            let line = README
                .lines()
                .find(|line| line.contains(file))
                .unwrap_or_else(|| panic!("{file} is not in assets/fonts/README.md"));
            assert!(line.contains(sha), "{file}: README has {line}");
        }
    }

    #[test]
    fn fonts_are_static_truetype() {
        for font in FONTS {
            assert_eq!(&font[..4], &[0, 1, 0, 0], "not a TrueType font");
            let tags = table_tags(font);
            assert!(tags.iter().any(|tag| tag == "glyf"), "{tags:?}");
            assert!(!tags.iter().any(|tag| tag == "fvar"), "variable font");
            assert!(font.len() < 600_000, "{} bytes", font.len());
        }
    }

    #[test]
    fn licence_is_bundled() {
        let ofl = include_str!("../../../../assets/fonts/OFL.txt");
        assert!(ofl.contains("SIL OPEN FONT LICENSE Version 1.1"));
        assert!(ofl.contains("The Inter Project Authors"));
        assert_eq!(FONT_FAMILY, "Inter");
    }
}
