use super::fold_search_text;

#[test]
fn folds_turkish_dotted_and_dotless_i_together() {
    assert_eq!(fold_search_text("İstanbul"), "istanbul");
    assert_eq!(fold_search_text("Istanbul"), "istanbul");
    assert_eq!(fold_search_text("ISTANBUL"), "istanbul");
    assert_eq!(fold_search_text("istanbul"), "istanbul");
    assert_eq!(fold_search_text("İzmir"), "izmir");
    assert_eq!(fold_search_text("izmir"), "izmir");
    assert_eq!(fold_search_text("Isparta"), "isparta");
    assert_eq!(fold_search_text("ısparta"), "isparta");
}

#[test]
fn folds_country_accents_and_case() {
    assert_eq!(fold_search_text("Türkiye"), "turkiye");
    assert_eq!(fold_search_text("turkiye"), "turkiye");
    assert_eq!(fold_search_text("TÜRKİYE"), "turkiye");
    assert_eq!(fold_search_text("Åland Islands"), "aland islands");
}

#[test]
fn folds_international_latin_and_combining_marks() {
    assert_eq!(fold_search_text("São Paulo"), "sao paulo");
    assert_eq!(fold_search_text("Zürich"), "zurich");
    assert_eq!(fold_search_text("Malmö"), "malmo");
    assert_eq!(fold_search_text("Reykjavík"), "reykjavik");
    assert_eq!(fold_search_text("Łódź"), "lodz");
    assert_eq!(fold_search_text("Đà Nẵng"), "da nang");
    assert_eq!(fold_search_text("A Coruña"), "a coruna");
    assert_eq!(fold_search_text("Straße"), "strasse");
    assert_eq!(fold_search_text("Ærø"), "aero");
    assert_eq!(
        fold_search_text("Zürich"),
        fold_search_text("zu\u{308}rich")
    );
}

#[test]
fn leaves_non_latin_scripts_searchable() {
    assert_eq!(fold_search_text("東京"), "東京");
    assert_eq!(fold_search_text("Москва"), "москва");
    assert_eq!(fold_search_text("Αθήνα"), "αθηνα");
}

#[test]
fn uses_unicode_decomposition_for_compatibility_forms_and_marks() {
    assert_eq!(fold_search_text("café"), fold_search_text("cafe\u{301}"));
    assert_eq!(fold_search_text("ＡＢＣ"), "abc");
    assert_eq!(fold_search_text("ﬃ"), "ffi");
    assert_eq!(fold_search_text("ἌΘΗΝΑ"), fold_search_text("αθηνα"));
    assert_eq!(fold_search_text("ẞtraße"), "sstrasse");
}

#[test]
fn grapheme_segmentation_handles_indic_conjuncts_zwj_and_flags() {
    use super::*;
    // Devanagari GB9c conjunct क्ष (ka + virama + ssa) = 1 cluster.
    let ksha = "\u{0915}\u{094D}\u{0937}";
    assert_eq!(grapheme_count(ksha), 1);
    assert_eq!(prev_grapheme_boundary(ksha, ksha.len()), 0);
    assert_eq!(truncate_graphemes(&format!("{ksha}a"), 1), ksha);
    // Tamil virama + consonant conjunct க்ஷ = 1 cluster.
    let ta_conj = "\u{0B95}\u{0BCD}\u{0BB7}";
    assert_eq!(grapheme_count(ta_conj), 1);
    // Sinhala ZWJ conjunct + long vowel sign U+0DF2.
    let si_zwj = "\u{0D9A}\u{0DCA}\u{200D}\u{0DBB}";
    assert_eq!(grapheme_count(si_zwj), 1);
    assert_eq!(grapheme_count("\u{0D9A}\u{0DF2}"), 1);
    // Arabic harakat attach to base letter.
    let ar = "\u{0645}\u{064E}\u{0631}\u{0652}";
    assert_eq!(grapheme_count(ar), 2);
    // ZWJ followed by space must NOT glue the space into the cluster.
    assert_eq!(grapheme_count("a\u{200D} b"), 3);
    // Regional indicator flag pair = 1 cluster, two flags = 2 clusters.
    assert_eq!(grapheme_count("\u{1F1F9}\u{1F1F7}\u{1F1FA}\u{1F1F8}"), 2);
    // Hangul L + V + T jamo = 1 cluster.
    assert_eq!(grapheme_count("\u{1100}\u{1161}\u{11A8}"), 1);
    // Secret masking uses grapheme count consistently.
    assert_eq!(mask_secret_graphemes("\u{1F1F9}\u{1F1F7}a", '•'), "••");
    // Bidi control stripping + Unicode decimal digit normalization.
    assert_eq!(
        sanitize_input_text("ab\u{202E}cd\u{2066}ef\u{061C}"),
        "abcdef"
    );
    assert_eq!(normalize_decimal_digit('٥'), Some('5'));
    assert_eq!(normalize_decimal_digit('५'), Some('5'));
    assert_eq!(normalize_decimal_digit('５'), Some('5'));
    assert_eq!(normalize_decimal_digit('௫'), Some('5'));
    // UAX #29 GB4/GB5: controls/CR/LF break around combining marks and ZWJ
    assert_eq!(grapheme_count("\n\u{0301}"), 2);
    assert_eq!(grapheme_count("\u{200D}\u{200B}"), 2);
    // UAX #29 GB9b: Prepend attaches to following base char
    assert_eq!(grapheme_count("\u{0600}1"), 1);
    assert_eq!(grapheme_count("\u{0D4E}\u{0D15}"), 1);
    // UAX #29 GB9 vs SpacingMark: AA (U+093E) breaks GB9c conjunct chain
    assert_eq!(grapheme_count("\u{0915}\u{094D}\u{093E}\u{0915}"), 2);
    // UAX #29 GB11: non-pictographic ZWJ does NOT merge; emoji ZWJ DOES merge
    assert_eq!(grapheme_count("a\u{200D}b"), 2);
    assert_eq!(grapheme_count("👩\u{200D}🚀"), 1);
    // U+1F9B0 is GCB=Other (not Extend)
    assert_eq!(grapheme_count("a\u{1F9B0}"), 2);
    // Safe bidi stripping keeps LRM/RLM/ALM while removing overrides/embeddings
    assert_eq!(
        strip_unsafe_bidi_controls("a\u{202E}b\u{200E}c\u{200F}d\u{061C}"),
        "ab\u{200E}c\u{200F}d\u{061C}"
    );
    // Strict UAX #29 (Unicode 18.0.0) vs editing tailoring separation:
    // Devanagari ka + virama + ssa is standard GB9c (1 cluster in both).
    assert_eq!(grapheme_boundaries_standard(ksha), vec![0, ksha.len()]);
    // Tamil/Sinhala linkers (U+0BCD/U+0DCA) are outside standard InCB=Linker,
    // so standard splits before the second consonant while editing tailoring keeps 1 cluster.
    assert!(grapheme_boundaries_standard(ta_conj).len() > 2);
    assert_eq!(grapheme_boundaries(ta_conj), vec![0, ta_conj.len()]);
    assert!(grapheme_boundaries_standard(si_zwj).len() > 2);
    assert_eq!(grapheme_boundaries(si_zwj), vec![0, si_zwj.len()]);
}
