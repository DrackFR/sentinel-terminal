//! SPEC-0032 §4.2.4: `fold_for_search` lowercases, maps U+00C0–U+017F to ASCII base
//! letters by a fixed table, keeps `×`, `÷` and every other character.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use sentinel_core::news::fold_for_search;

#[test]
fn ascii_is_lowercased_only() {
    assert_eq!(
        fold_for_search("SYNTHETIC Fed Holds RATES 5.25%"),
        "synthetic fed holds rates 5.25%"
    );
    assert_eq!(fold_for_search(""), "");
    assert_eq!(fold_for_search("abc-123_,.;:!?"), "abc-123_,.;:!?");
}

#[test]
fn latin_samples_fold_to_ascii_base_letters() {
    let cases = [
        ('À', "a"),
        ('É', "e"),
        ('Î', "i"),
        ('Õ', "o"),
        ('Ü', "u"),
        ('Ç', "c"),
        ('ç', "c"),
        ('Ñ', "n"),
        ('ñ', "n"),
        ('ß', "ss"),
        ('æ', "ae"),
        ('Æ', "ae"),
        ('œ', "oe"),
        ('Œ', "oe"),
        ('Ł', "l"),
        ('ł', "l"),
        ('đ', "d"),
        ('Đ', "d"),
        ('ð', "d"),
        ('ı', "i"),
        ('İ', "i"),
        ('ſ', "s"),
        ('Ø', "o"),
        ('ø', "o"),
        ('Þ', "th"),
        ('þ', "th"),
        ('ÿ', "y"),
        ('Ÿ', "y"),
        ('Ý', "y"),
        ('Ĳ', "ij"),
        ('ĳ', "ij"),
        ('Ž', "z"),
        ('ž', "z"),
        ('Ğ', "g"),
        ('Ş', "s"),
        ('Ő', "o"),
        ('Ű', "u"),
        ('Ŵ', "w"),
        ('Ŷ', "y"),
        ('Ą', "a"),
        ('Č', "c"),
        ('Ď', "d"),
        ('Ě', "e"),
        ('Ħ', "h"),
        ('Ĵ', "j"),
        ('Ķ', "k"),
        ('ĸ', "k"),
        ('Ŀ', "l"),
        ('Ŋ', "n"),
        ('ŉ', "n"),
        ('Ř', "r"),
        ('Ť', "t"),
        ('Ů', "u"),
        ('Ã', "a"),
        ('å', "a"),
        ('Ö', "o"),
    ];
    for (c, want) in cases {
        assert_eq!(
            fold_for_search(&c.to_string()),
            want,
            "U+{:04X}",
            u32::from(c)
        );
    }
}

#[test]
fn words_fold_accent_insensitively() {
    assert_eq!(fold_for_search("SYNTHETIC Inflação"), "synthetic inflacao");
    assert_eq!(fold_for_search("São Paulo"), "sao paulo");
    assert_eq!(fold_for_search("Política Monetária"), "politica monetaria");
    assert_eq!(fold_for_search("Straße"), "strasse");
    assert_eq!(fold_for_search("Łódź"), "lodz");
    assert_eq!(fold_for_search("Œuvre"), "oeuvre");
    assert_eq!(fold_for_search("ÉCONOMIE"), "economie");
    assert_eq!(fold_for_search("İstanbul"), "istanbul");
}

#[test]
fn multiplication_and_division_signs_are_kept() {
    assert_eq!(fold_for_search("×"), "\u{d7}");
    assert_eq!(fold_for_search("÷"), "\u{f7}");
    assert_eq!(fold_for_search("A×B÷C"), "a\u{d7}b\u{f7}c");
}

#[test]
fn every_char_in_range_folds_to_lowercase_ascii_and_cases_agree() {
    for u in 0xc0u32..=0x17f {
        let c = char::from_u32(u).unwrap();
        let folded = fold_for_search(&c.to_string());
        if u == 0xd7 || u == 0xf7 {
            assert_eq!(folded, c.to_string());
            continue;
        }
        assert!(!folded.is_empty(), "U+{u:04X}");
        assert!(
            folded.bytes().all(|b| b.is_ascii_lowercase()),
            "U+{u:04X} folded to {folded:?}"
        );
        // Upper and lower case of an in-range letter fold alike.
        let mut lower = c.to_lowercase();
        if let (Some(l), None) = (lower.next(), lower.next()) {
            if (0xc0..=0x17f).contains(&u32::from(l)) {
                assert_eq!(fold_for_search(&l.to_string()), folded, "U+{u:04X}");
            }
        }
    }
}

#[test]
fn characters_outside_the_range_are_kept_after_lowercasing() {
    assert_eq!(
        fold_for_search("€ 日本 — “quoted” ¿¡ « » ° ±"),
        "€ 日本 — “quoted” ¿¡ « » ° ±"
    );
    assert_eq!(fold_for_search("ΩΣ"), "ωσ");
    assert_eq!(fold_for_search("ДОЛЛАР"), "доллар");
    // Just below and just above the folded range.
    assert_eq!(fold_for_search("\u{bf}\u{180}"), "\u{bf}\u{180}");
    // No Unicode normalization: decomposed combining marks are kept.
    assert_eq!(fold_for_search("Ac\u{327}a\u{303}o"), "ac\u{327}a\u{303}o");
}

#[test]
fn lowercasing_into_the_range_is_folded_too() {
    // "Lowercase, then map": U+1E9E (capital sharp s) lowercases to U+00DF, and
    // U+212B (Angstrom sign) lowercases to U+00E5; both then fold by the table.
    assert_eq!(fold_for_search("\u{1e9e}"), "ss");
    assert_eq!(fold_for_search("\u{212b}"), "a");
    // Kelvin sign lowercases to ASCII `k`.
    assert_eq!(fold_for_search("\u{212a}"), "k");
}

#[test]
fn folding_is_idempotent() {
    for text in [
        "SYNTHETIC Inflação",
        "Straße",
        "\u{1e9e}TRASSE",
        "Ångström \u{212b}",
        "×÷",
    ] {
        let once = fold_for_search(text);
        assert_eq!(fold_for_search(&once), once, "{text:?}");
    }
}
