//! The file name a download suggests, made safe to save on any system.

use reqwest::header::{CONTENT_DISPOSITION, HeaderMap};

/// The `filename` of a `Content-Disposition` header, if it has a plain one.
///
/// Only the file-name component is kept: whatever precedes the last `/`, `\` or `:` is dropped, so
/// a name like `../../x.pdf` or `C:\Windows\x.pdf` can never point outside the folder the user
/// saves into. The rest goes through [`safe_file_name`]; a name with nothing but dots and spaces
/// is no name.
pub(crate) fn attachment_name(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(CONTENT_DISPOSITION)?.to_str().ok()?;
    value.split(';').map(str::trim).find_map(|part| {
        let name = part.strip_prefix("filename=")?.trim_matches('"');
        file_component(name)
    })
}

fn file_component(name: &str) -> Option<String> {
    safe_file_name(name.rsplit(['/', '\\', ':']).next()?)
}

/// The device names Windows reserves, with or without an extension (`CON`, `con.pdf`).
const RESERVED: [&str; 4] = ["CON", "PRN", "AUX", "NUL"];

fn is_reserved(stem: &str) -> bool {
    let stem = stem.trim_end_matches(' ').to_ascii_uppercase();
    if RESERVED.contains(&stem.as_str()) {
        return true;
    }
    let numbered = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    numbered.is_some_and(|digit| matches!(digit.as_bytes(), [b'1'..=b'9']))
}

/// `name` as a file name every system can save: the characters Windows forbids (`<>:"/\|?*`
/// and control characters) become `_`, leading spaces and trailing dots and spaces go, and a
/// name Windows reserves for a device (`CON`, `PRN`, `AUX`, `NUL`, `COM1`–`COM9`,
/// `LPT1`–`LPT9`, with any extension) gets a leading `_`. `None` when nothing is left.
pub fn safe_file_name(name: &str) -> Option<String> {
    let replaced: String = name
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = replaced
        .trim_start_matches(' ')
        .trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        return None;
    }
    let stem = trimmed.split('.').next().unwrap_or_default();
    Some(if is_reserved(stem) {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::HeaderValue;

    fn name_of(value: &'static str) -> Option<String> {
        let mut headers = HeaderMap::new();
        headers.insert(CONTENT_DISPOSITION, HeaderValue::from_static(value));
        attachment_name(&headers)
    }

    #[test]
    fn attachment_names() {
        assert_eq!(attachment_name(&HeaderMap::new()), None);
        assert_eq!(
            name_of("attachment; filename=\"gridflow-backup-2027-01-31.db\"").as_deref(),
            Some("gridflow-backup-2027-01-31.db")
        );
        assert_eq!(
            name_of("attachment; filename=plain.pdf").as_deref(),
            Some("plain.pdf")
        );
        assert_eq!(name_of("attachment"), None);
        assert_eq!(name_of("attachment; filename=\"\""), None);
    }

    #[test]
    fn only_the_file_name_component_is_kept() {
        for (header, expected) in [
            ("attachment; filename=\"../../etc/x.pdf\"", Some("x.pdf")),
            ("attachment; filename=\"..\\..\\x.pdf\"", Some("x.pdf")),
            ("attachment; filename=\"/abs/path/x.pdf\"", Some("x.pdf")),
            ("attachment; filename=\"C:\\Windows\\x.pdf\"", Some("x.pdf")),
            ("attachment; filename=\"C:x.pdf\"", Some("x.pdf")),
            ("attachment; filename=\"dir/\"", None),
            ("attachment; filename=\"..\"", None),
            ("attachment; filename=\"../..\"", None),
            ("attachment; filename=\".\"", None),
            ("attachment; filename=\" .. \"", None),
            ("attachment; filename=\"...pdf\"", Some("...pdf")),
            ("attachment; filename=\"CON.pdf\"", Some("_CON.pdf")),
            (
                "attachment; filename=\"a<b>|c?.pdf. \"",
                Some("a_b__c_.pdf"),
            ),
        ] {
            assert_eq!(name_of(header).as_deref(), expected, "{header}");
        }
    }

    #[test]
    fn names_windows_cannot_hold_are_made_safe() {
        for (name, expected) in [
            (
                "estado-de-resultados-2026-03.pdf",
                Some("estado-de-resultados-2026-03.pdf"),
            ),
            ("CON", Some("_CON")),
            ("con.pdf", Some("_con.pdf")),
            ("Prn.tar.gz", Some("_Prn.tar.gz")),
            ("AUX", Some("_AUX")),
            ("nul.txt", Some("_nul.txt")),
            ("COM1.pdf", Some("_COM1.pdf")),
            ("com9", Some("_com9")),
            ("LPT1", Some("_LPT1")),
            ("lpt9.png", Some("_lpt9.png")),
            ("COM0.pdf", Some("COM0.pdf")),
            ("COM10.pdf", Some("COM10.pdf")),
            ("CONSOLE.pdf", Some("CONSOLE.pdf")),
            ("CON .pdf", Some("_CON .pdf")),
            ("a<b>c:d\"e/f\\g|h?i*j.pdf", Some("a_b_c_d_e_f_g_h_i_j.pdf")),
            ("tab\there.pdf", Some("tab_here.pdf")),
            ("report.pdf...", Some("report.pdf")),
            ("report.pdf . .", Some("report.pdf")),
            ("  report.pdf", Some("report.pdf")),
            ("...", None),
            ("", None),
            (" . ", None),
            ("Reporte 2026 ñ.pdf", Some("Reporte 2026 ñ.pdf")),
        ] {
            assert_eq!(safe_file_name(name).as_deref(), expected, "{name:?}");
        }
    }
}
