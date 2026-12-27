//! The PDF engine hyphenates with the copy of `hypher` in `vendor/hypher`, which has no Slovak: its
//! patterns are only under the GPL (spec section 18, item 63).

use hypher::{Lang, hyphenate};

#[test]
fn slovak_is_not_there() {
    assert!(Lang::from_iso(*b"sk").is_none());
}

#[test]
fn spanish_and_english_are_hyphenated() {
    let split = |word, code| {
        hyphenate(word, Lang::from_iso(code).expect("the language is there"))
            .collect::<Vec<_>>()
            .join("-")
    };
    assert_eq!(split("contabilidad", *b"es"), "con-ta-bi-li-dad");
    assert_eq!(split("hyphenation", *b"en"), "hy-phen-ation");
}
