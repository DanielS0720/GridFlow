//! The notes of a version, for its users: short, in each language of the app.
//!
//! They come in the signed list as the text of `packaging/notes/<version>.md`: a `## ` title for each
//! language and bullets under it. This program will read the notes of versions that do not exist yet,
//! so it takes whatever there is: without a part in the language it shows another one, and without
//! parts it shows everything. The notes never stop an update.

/// The most characters that are shown.
pub const MAX_SHOWN: usize = 2_000;

/// The page of `version` with its full notes. It is made here and never comes from the list.
/// `version` is one that could be read as a version, so it adds nothing else to the address.
pub fn page(version: &str) -> String {
    format!("https://github.com/DanielS0720/GridFlow/releases/tag/v{version}")
}

/// The part of `notes` in `language` (`es` or `en`), without the marks of Markdown.
pub fn in_language(notes: &str, language: &str) -> String {
    let mut parts = [("es", String::new()), ("en", String::new())];
    let mut everything = String::new();
    // The part of the last title, if it is of one of those languages. Any other title of that size
    // starts something else.
    let mut current: Option<usize> = None;
    for line in notes.lines().map(str::trim_end) {
        let title = line.strip_prefix("## ").map(str::trim);
        if let Some(found) = title.map(language_of) {
            current = found.and_then(|found| parts.iter().position(|(code, _)| *code == found));
            if current.is_some() {
                continue;
            }
        }
        add_line(&mut everything, line);
        if let Some((_, part)) = current.and_then(|index| parts.get_mut(index)) {
            add_line(part, line);
        }
    }
    let wanted = parts.iter().find(|(code, _)| *code == language);
    let shown = wanted
        .into_iter()
        .chain(&parts)
        .map(|(_, part)| part)
        .find(|part| !part.trim().is_empty())
        .unwrap_or(&everything);
    shortened(shown.trim())
}

fn language_of(title: &str) -> Option<&'static str> {
    match title.to_lowercase().as_str() {
        "es" | "español" | "espanol" | "spanish" => Some("es"),
        "en" | "english" | "inglés" | "ingles" => Some("en"),
        _ => None,
    }
}

/// Adds `line` to `text` as it is read: bullets, titles without their marks, and a line that goes on
/// with the one before on the same line. Never more than one empty line.
fn add_line(text: &mut String, line: &str) {
    let trimmed = line.trim_start();
    let bullet = ["- ", "* ", "+ "]
        .iter()
        .find_map(|mark| trimmed.strip_prefix(mark));
    let title = trimmed.trim_start_matches('#');
    let (mark, words) = match bullet {
        Some(words) => ("• ", words),
        None if title.len() < trimmed.len() && title.starts_with(' ') => ("", title),
        None if trimmed.is_empty() => {
            if !text.is_empty() && !text.ends_with("\n\n") {
                text.push('\n');
            }
            return;
        }
        None => {
            let goes_on = text.ends_with('\n') && !text.ends_with("\n\n");
            if goes_on {
                text.pop();
                text.push(' ');
            }
            ("", trimmed)
        }
    };
    text.push_str(mark);
    text.push_str(&without_marks(words.trim()));
    text.push('\n');
}

/// `words` without bold, code or the addresses of links.
fn without_marks(words: &str) -> String {
    let mut plain = String::with_capacity(words.len());
    let mut rest = words;
    while let Some(start) = rest.find('[') {
        let (before, link) = rest.split_at(start);
        plain.push_str(before);
        // `[text](address)`
        let found = link[1..]
            .split_once("](")
            .filter(|(text, _)| !text.contains(['[', ']']))
            .and_then(|(text, after)| Some((text, after.split_once(')')?.1)));
        match found {
            Some((text, after)) => {
                plain.push_str(text);
                rest = after;
            }
            None => {
                plain.push('[');
                rest = &link[1..];
            }
        }
    }
    plain.push_str(rest);
    plain.replace("**", "").replace("__", "").replace('`', "")
}

fn shortened(text: &str) -> String {
    let mut characters = text.chars();
    let mut shown: String = characters.by_ref().take(MAX_SHOWN).collect();
    if characters.next().is_some() {
        shown.pop();
        shown.push('…');
    }
    shown
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTES: &str = "## Español\n\n- Reportes más rápidos.\n- Avisa antes de cerrar.\n\n\
                         ## English\n\n- Faster reports.\n- It asks before closing.\n";

    #[test]
    fn each_language_has_its_part() {
        let spanish = "• Reportes más rápidos.\n• Avisa antes de cerrar.";
        let english = "• Faster reports.\n• It asks before closing.";
        assert_eq!(in_language(NOTES, "es"), spanish);
        assert_eq!(in_language(NOTES, "en"), english);
        assert_eq!(in_language(&NOTES.replace('\n', "\r\n"), "en"), english);
        let odd = NOTES
            .replace("## Español", "# 0.4.0\n\n## ESPAÑOL ")
            .replace("## English", "## Français\n\n- Non.\n\n## English");
        assert_eq!(in_language(&odd, "es"), spanish);
        assert_eq!(in_language(&odd, "en"), english);
    }

    #[test]
    fn a_missing_part_shows_something_else() {
        let only_spanish = "## Español\n\n- Hola.\n\n## English\n\n";
        assert_eq!(in_language(only_spanish, "en"), "• Hola.");
        assert_eq!(in_language("## Español\n- Hola.", "xx"), "• Hola.");
        assert_eq!(in_language("## Added\n\n- New.\n", "es"), "Added\n\n• New.");
        assert_eq!(in_language("Just a text", "es"), "Just a text");
        for nothing in ["", "\n \n", "## Español\n\n## English\n"] {
            assert_eq!(in_language(nothing, "es"), "", "{nothing:?}");
        }
    }

    #[test]
    fn marks_are_not_shown() {
        let notes = "### Added\n\n\n- **Bold** and `code`, see\n  [the guide](https://a.example/x).\n\
                     * [not a link] [half](x\n#5 stays";
        assert_eq!(
            in_language(notes, "en"),
            "Added\n\n• Bold and code, see the guide.\n• [not a link] [half](x #5 stays"
        );
    }

    #[test]
    fn long_notes_are_cut() {
        let long = format!("## English\n\n- {}", "é".repeat(MAX_SHOWN));
        let shown = in_language(&long, "en");
        assert_eq!(shown.chars().count(), MAX_SHOWN);
        assert!(shown.ends_with("é…"));
    }

    #[test]
    fn the_notes_of_this_version_are_there() {
        let file = concat!(env!("CARGO_MANIFEST_DIR"), "/../../packaging/notes");
        let version = env!("CARGO_PKG_VERSION");
        let notes = std::fs::read_to_string(format!("{file}/{version}.md")).unwrap();
        let [spanish, english] = ["es", "en"].map(|language| in_language(&notes, language));
        assert_ne!(spanish, english);
        for part in [spanish, english] {
            assert!((3..=5).contains(&part.lines().count()), "{part}");
            assert!(part.lines().all(|line| line.starts_with("• ")), "{part}");
        }
        assert_eq!(
            page(version),
            format!("https://github.com/DanielS0720/GridFlow/releases/tag/v{version}")
        );
    }
}
