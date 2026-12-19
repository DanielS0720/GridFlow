//! The file name a download suggests.

use reqwest::header::{CONTENT_DISPOSITION, HeaderMap};

/// The `filename` of a `Content-Disposition` header, if it has a plain one.
///
/// Only the file-name component is kept: whatever precedes the last `/`, `\` or `:` is dropped, so
/// a name like `../../x.pdf` or `C:\Windows\x.pdf` can never point outside the folder the user
/// saves into. A name with nothing but dots and spaces is no name.
pub(crate) fn attachment_name(headers: &HeaderMap) -> Option<String> {
    let value = headers.get(CONTENT_DISPOSITION)?.to_str().ok()?;
    value.split(';').map(str::trim).find_map(|part| {
        let name = part.strip_prefix("filename=")?.trim_matches('"');
        file_component(name)
    })
}

fn file_component(name: &str) -> Option<String> {
    let name = name.rsplit(['/', '\\', ':']).next()?.trim();
    let is_name = name.chars().any(|c| c != '.');
    is_name.then(|| name.to_owned())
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
        ] {
            assert_eq!(name_of(header).as_deref(), expected, "{header}");
        }
    }
}
