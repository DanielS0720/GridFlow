use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    context: String,
    msgid: String,
    plural: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Entry {
    forms: Vec<String>,
    fuzzy: bool,
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn slint_files(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("the ui folder is readable") {
        let path = entry.expect("a readable entry").path();
        if path.is_dir() {
            slint_files(&path, found);
        } else if path.extension().is_some_and(|ext| ext == "slint") {
            found.push(path);
        }
    }
}

fn read_literal(chars: &[char], start: usize) -> Option<(String, usize)> {
    if chars.get(start) != Some(&'"') {
        return None;
    }
    let mut text = String::new();
    let mut i = start + 1;
    while let Some(&c) = chars.get(i) {
        match c {
            '"' => return Some((text, i + 1)),
            '\\' => {
                let next = *chars.get(i + 1)?;
                text.push(match next {
                    'n' => '\n',
                    't' => '\t',
                    other => other,
                });
                i += 2;
            }
            other => {
                text.push(other);
                i += 1;
            }
        }
    }
    None
}

fn skip_space(chars: &[char], mut i: usize) -> usize {
    while chars.get(i).is_some_and(|c| c.is_whitespace()) {
        i += 1;
    }
    i
}

fn skip_comment(chars: &[char], i: usize) -> Option<usize> {
    match chars.get(i..i + 2) {
        Some(['/', '/']) => Some(
            (i..chars.len())
                .find(|&j| chars[j] == '\n')
                .unwrap_or(chars.len()),
        ),
        Some(['/', '*']) => Some(
            (i + 2..chars.len().saturating_sub(1))
                .find(|&j| chars[j] == '*' && chars[j + 1] == '/')
                .map_or(chars.len(), |j| j + 2),
        ),
        _ => None,
    }
}

fn tr_keys(source: &str) -> Vec<Key> {
    let chars: Vec<char> = source.chars().collect();
    let mut keys = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        if let Some(next) = skip_comment(&chars, i) {
            i = next;
            continue;
        }
        if chars[i] == '"' {
            i = read_literal(&chars, i).map_or(chars.len(), |(_, after)| after);
            continue;
        }
        if chars.get(i..i + 4) != Some(&['@', 't', 'r', '(']) {
            i += 1;
            continue;
        }
        let start = skip_space(&chars, i + 4);
        let (first, mut after) = read_literal(&chars, start).expect("@tr starts with a string");
        let mut key = Key {
            msgid: first,
            ..Key::default()
        };
        let arrow = skip_space(&chars, after);
        if chars.get(arrow..arrow + 2) == Some(&['=', '>']) {
            let second = skip_space(&chars, arrow + 2);
            let (msgid, end) =
                read_literal(&chars, second).expect("@tr context is followed by a string");
            key.context = std::mem::replace(&mut key.msgid, msgid);
            after = end;
        }
        let bar = skip_space(&chars, after);
        if chars.get(bar) == Some(&'|') {
            let third = skip_space(&chars, bar + 1);
            let (plural, end) =
                read_literal(&chars, third).expect("@tr plural is followed by a string");
            key.plural = plural;
            after = end;
        }
        keys.push(key);
        i = after;
    }
    keys
}

fn po_unescape(quoted: &str) -> String {
    let chars: Vec<char> = quoted.trim().chars().collect();
    read_literal(&chars, 0)
        .unwrap_or_else(|| panic!("a quoted .po string expected: {quoted}"))
        .0
}

fn po_entries(source: &str) -> BTreeMap<Key, Entry> {
    let mut entries = BTreeMap::new();
    let mut key = Key::default();
    let mut entry = Entry::default();
    let mut field = String::new();
    let mut flush = |key: &mut Key, entry: &mut Entry| {
        let key = std::mem::take(key);
        let entry = std::mem::take(entry);
        if !key.msgid.is_empty() {
            entries.insert(key, entry);
        }
    };
    for line in source.lines().map(str::trim) {
        let starts_entry = line.is_empty()
            || line.starts_with('#')
            || line.starts_with("msgctxt ")
            || line.starts_with("msgid ");
        if starts_entry && field.starts_with("msgstr") {
            flush(&mut key, &mut entry);
            field.clear();
        }
        if line.is_empty() || (line.starts_with('#') && !line.starts_with("#,")) {
            continue;
        }
        if line.starts_with("#,") {
            entry.fuzzy |= line.contains("fuzzy");
            continue;
        }
        if line.starts_with('"') {
            let more = po_unescape(line);
            match field.as_str() {
                "msgctxt" => key.context.push_str(&more),
                "msgid" => key.msgid.push_str(&more),
                "msgid_plural" => key.plural.push_str(&more),
                f if f.starts_with("msgstr") => entry
                    .forms
                    .last_mut()
                    .expect("a msgstr form exists")
                    .push_str(&more),
                _ => panic!("a continuation line outside an entry: {line}"),
            }
            continue;
        }
        let (keyword, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("an unsupported .po line: {line}"));
        let value = po_unescape(rest);
        match keyword {
            "msgctxt" => key.context = value,
            "msgid" => key.msgid = value,
            "msgid_plural" => key.plural = value,
            "msgstr" => entry.forms = vec![value],
            indexed if indexed.starts_with("msgstr[") && indexed.ends_with(']') => {
                let index: usize = indexed["msgstr[".len()..indexed.len() - 1]
                    .parse()
                    .unwrap_or_else(|_| panic!("a bad plural index: {line}"));
                assert_eq!(
                    index,
                    entry.forms.len(),
                    "plural forms out of order: {line}"
                );
                entry.forms.push(value);
            }
            _ => panic!("an unsupported .po keyword: {line}"),
        }
        field = keyword.to_owned();
    }
    flush(&mut key, &mut entry);
    entries
}

fn placeholders(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        match chars.get(i..i + 2) {
            Some(['{', '{']) | Some(['}', '}']) => {
                i += 2;
                continue;
            }
            _ => {}
        }
        if chars[i] == '{'
            && let Some(close) = (i + 1..chars.len()).find(|&j| chars[j] == '}')
        {
            found.push(chars[i..=close].iter().collect());
            i = close + 1;
            continue;
        }
        i += 1;
    }
    found.sort();
    found
}

fn key(context: &str, msgid: &str, plural: &str) -> Key {
    Key {
        context: context.to_owned(),
        msgid: msgid.to_owned(),
        plural: plural.to_owned(),
    }
}

#[test]
fn tr_keys_handle_context_placeholders_and_escaped_quotes() {
    let keys =
        tr_keys(r#"text: @tr("Say \"hi\" to {}"); label: @tr( "Menu" => "Open {0} of {1}" );"#);
    assert_eq!(
        keys,
        vec![
            key("", "Say \"hi\" to {}", ""),
            key("Menu", "Open {0} of {1}", "")
        ]
    );
    assert_eq!(placeholders("Open {1} of {0}"), vec!["{0}", "{1}"]);
}

#[test]
fn tr_keys_skip_comments_and_plain_strings() {
    let source = "// @tr(\"line comment\")\n/* @tr(\"block\n comment\") */\nurl: \"https://example.com // @tr(\\\"no\\\")\";\ntext: @tr(\"Kept\"); // trailing\n";
    assert_eq!(tr_keys(source), vec![key("", "Kept", "")]);
}

#[test]
fn tr_keys_read_plurals_and_brace_escapes() {
    let source =
        r#"text: @tr("{n} row" | "{n} rows" % count); other: @tr("Use {{braces}} for {}", x);"#;
    assert_eq!(
        tr_keys(source),
        vec![
            key("", "{n} row", "{n} rows"),
            key("", "Use {{braces}} for {}", "")
        ]
    );
    assert_eq!(placeholders("Use {{braces}} for {}"), vec!["{}"]);
    assert_eq!(placeholders("{{}}"), Vec::<String>::new());
}

#[test]
fn po_entries_read_multiline_and_fuzzy() {
    let po = "msgid \"\"\nmsgstr \"Content-Type: text/plain\\n\"\n\nmsgid \"\"\n\"Long \\\"one\\\"\"\nmsgstr \"Larga\"\n\n#, fuzzy\nmsgid \"Draft\"\nmsgstr \"Borrador\"\n";
    let entries = po_entries(po);
    assert_eq!(
        entries.get(&key("", "Long \"one\"", "")),
        Some(&Entry {
            forms: vec!["Larga".to_owned()],
            fuzzy: false
        })
    );
    assert_eq!(
        entries.get(&key("", "Draft", "")),
        Some(&Entry {
            forms: vec!["Borrador".to_owned()],
            fuzzy: true
        })
    );
}

#[test]
fn po_entries_read_plural_forms() {
    let po = "msgctxt \"Table\"\nmsgid \"{n} row\"\nmsgid_plural \"{n} rows\"\nmsgstr[0] \"{n} fila\"\nmsgstr[1] \"\"\n\"{n} filas\"\n";
    assert_eq!(
        po_entries(po).get(&key("Table", "{n} row", "{n} rows")),
        Some(&Entry {
            forms: vec!["{n} fila".to_owned(), "{n} filas".to_owned()],
            fuzzy: false
        })
    );
}

#[test]
#[should_panic(expected = "an unsupported .po keyword")]
fn po_entries_reject_unknown_keywords() {
    po_entries("msgid \"A\"\nmsgfoo \"B\"\n");
}

#[test]
fn po_translates_every_tr_string() {
    let mut files = Vec::new();
    slint_files(&crate_dir().join("ui"), &mut files);
    files.sort();
    let mut keys = Vec::new();
    for file in &files {
        let source = std::fs::read_to_string(file).expect("a readable .slint file");
        keys.extend(tr_keys(&source));
    }
    assert!(!keys.is_empty(), "no @tr strings found under ui/");

    let po_path = crate_dir().join("lang/es/LC_MESSAGES/gridflow-desktop.po");
    let po = std::fs::read_to_string(&po_path).expect("the Spanish .po file exists");
    let entries = po_entries(&po);

    let mut problems = Vec::new();
    for key in &keys {
        let Some(entry) = entries.get(key) else {
            problems.push(format!("missing: {key:?}"));
            continue;
        };
        let expected_forms = if key.plural.is_empty() { 1 } else { 2 };
        let expected = placeholders(if key.plural.is_empty() {
            &key.msgid
        } else {
            &key.plural
        });
        if entry.fuzzy {
            problems.push(format!("fuzzy: {key:?}"));
        } else if entry.forms.len() != expected_forms || entry.forms.iter().any(String::is_empty) {
            problems.push(format!("untranslated: {key:?}"));
        } else if entry
            .forms
            .iter()
            .any(|form| placeholders(form) != expected)
        {
            problems.push(format!("placeholders differ: {key:?} -> {:?}", entry.forms));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn help_keys_are_unique() {
    use gridflow_desktop::help::HelpTopic;
    let keys: Vec<&str> = HelpTopic::ALL.iter().map(|topic| topic.key()).collect();
    let unique: std::collections::BTreeSet<&str> = keys.iter().copied().collect();
    assert_eq!(unique.len(), keys.len(), "duplicate help keys: {keys:?}");
    assert_eq!(keys.len(), 29);
    for key in keys {
        assert!(
            !key.is_empty() && key.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "help key not snake_case: {key:?}"
        );
    }
}
