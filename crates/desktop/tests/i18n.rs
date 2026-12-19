use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    context: String,
    msgid: String,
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

fn tr_keys(source: &str) -> Vec<Key> {
    let chars: Vec<char> = source.chars().collect();
    let mut keys = Vec::new();
    let mut i = 0;
    while i + 4 <= chars.len() {
        if chars[i..i + 4] != ['@', 't', 'r', '('] {
            i += 1;
            continue;
        }
        let start = skip_space(&chars, i + 4);
        let (first, after) = read_literal(&chars, start).expect("@tr starts with a string");
        let arrow = skip_space(&chars, after);
        let key = if chars.get(arrow..arrow + 2) == Some(&['=', '>']) {
            let second = skip_space(&chars, arrow + 2);
            let (msgid, _) =
                read_literal(&chars, second).expect("@tr context is followed by a string");
            Key {
                context: first,
                msgid,
            }
        } else {
            Key {
                context: String::new(),
                msgid: first,
            }
        };
        keys.push(key);
        i = after;
    }
    keys
}

fn po_unescape(quoted: &str) -> String {
    let chars: Vec<char> = quoted.trim().chars().collect();
    read_literal(&chars, 0).expect("a quoted .po string").0
}

fn po_entries(source: &str) -> BTreeMap<Key, (String, bool)> {
    let mut entries = BTreeMap::new();
    let mut context = String::new();
    let mut msgid = String::new();
    let mut msgstr = String::new();
    let mut fuzzy = false;
    let mut field = "";
    let mut flush =
        |context: &mut String, msgid: &mut String, msgstr: &mut String, fuzzy: &mut bool| {
            if !msgid.is_empty() {
                entries.insert(
                    Key {
                        context: std::mem::take(context),
                        msgid: std::mem::take(msgid),
                    },
                    (std::mem::take(msgstr), *fuzzy),
                );
            }
            context.clear();
            msgid.clear();
            msgstr.clear();
            *fuzzy = false;
        };
    for line in source.lines().map(str::trim) {
        let starts_entry = line.is_empty()
            || line.starts_with('#')
            || line.starts_with("msgctxt ")
            || line.starts_with("msgid ");
        if starts_entry && field == "msgstr" {
            flush(&mut context, &mut msgid, &mut msgstr, &mut fuzzy);
            field = "";
        }
        if line.is_empty() {
        } else if line.starts_with("#,") {
            fuzzy |= line.contains("fuzzy");
        } else if line.starts_with('#') {
        } else if let Some(rest) = line.strip_prefix("msgctxt ") {
            context = po_unescape(rest);
            field = "msgctxt";
        } else if let Some(rest) = line.strip_prefix("msgid ") {
            msgid = po_unescape(rest);
            field = "msgid";
        } else if let Some(rest) = line.strip_prefix("msgstr ") {
            msgstr = po_unescape(rest);
            field = "msgstr";
        } else if line.starts_with('"') {
            let more = po_unescape(line);
            match field {
                "msgctxt" => context.push_str(&more),
                "msgid" => msgid.push_str(&more),
                "msgstr" => msgstr.push_str(&more),
                _ => panic!("a continuation line outside an entry: {line}"),
            }
        } else {
            panic!("an unexpected .po line: {line}");
        }
    }
    flush(&mut context, &mut msgid, &mut msgstr, &mut fuzzy);
    entries
}

fn placeholders(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let Some(close) = rest[open..].find('}') else {
            break;
        };
        found.push(rest[open..=open + close].to_owned());
        rest = &rest[open + close + 1..];
    }
    found.sort();
    found
}

#[test]
fn tr_keys_handle_context_placeholders_and_escaped_quotes() {
    let keys =
        tr_keys(r#"text: @tr("Say \"hi\" to {}"); label: @tr( "Menu" => "Open {0} of {1}" );"#);
    assert_eq!(
        keys,
        vec![
            Key {
                context: String::new(),
                msgid: "Say \"hi\" to {}".to_owned()
            },
            Key {
                context: "Menu".to_owned(),
                msgid: "Open {0} of {1}".to_owned()
            },
        ]
    );
    assert_eq!(placeholders("Open {1} of {0}"), vec!["{0}", "{1}"]);
}

#[test]
fn po_entries_read_multiline_and_fuzzy() {
    let po = "msgid \"\"\nmsgstr \"Content-Type: text/plain\\n\"\n\nmsgid \"\"\n\"Long \\\"one\\\"\"\nmsgstr \"Larga\"\n\n#, fuzzy\nmsgid \"Draft\"\nmsgstr \"Borrador\"\n";
    let entries = po_entries(po);
    assert_eq!(
        entries.get(&Key {
            context: String::new(),
            msgid: "Long \"one\"".to_owned()
        }),
        Some(&("Larga".to_owned(), false))
    );
    assert_eq!(
        entries.get(&Key {
            context: String::new(),
            msgid: "Draft".to_owned()
        }),
        Some(&("Borrador".to_owned(), true))
    );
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
        match entries.get(key) {
            None => problems.push(format!("missing: {key:?}")),
            Some((msgstr, _)) if msgstr.is_empty() => problems.push(format!("empty: {key:?}")),
            Some((_, true)) => problems.push(format!("fuzzy: {key:?}")),
            Some((msgstr, false)) if placeholders(msgstr) != placeholders(&key.msgid) => {
                problems.push(format!("placeholders differ: {key:?} -> {msgstr:?}"))
            }
            Some(_) => {}
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
