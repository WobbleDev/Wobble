//! The value a text Attribute holds for one Worker: one trimmed line, at most
//! [`TEXT_ATTRIBUTE_MAX_CHARS`] characters. Empty text is no answer.

/// The longest text, in characters.
pub const TEXT_ATTRIBUTE_MAX_CHARS: usize = 200;

/// `text` as one trimmed line: each run of line breaks becomes a space.
pub fn one_line(text: &str) -> String {
    let breaks = |c| {
        matches!(
            c,
            '\n' | '\r' | '\u{b}' | '\u{c}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        )
    };
    let lines: Vec<&str> = text.split(breaks).filter(|line| !line.is_empty()).collect();
    lines.join(" ").trim().to_owned()
}

/// What a text from Sync is stored as. A save refuses a long text; Sync cuts it, so that two
/// devices always agree.
pub fn cut_to_limit(text: &str) -> String {
    let line = one_line(text);
    let cut: String = line.chars().take(TEXT_ATTRIBUTE_MAX_CHARS).collect();
    cut.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_one_trimmed_line_and_cutting_it_twice_changes_nothing() {
        assert_eq!(
            one_line("  Night\r\n\n shift \u{2028}lead \n"),
            "Night  shift  lead"
        );
        assert_eq!(one_line(" \n "), "");
        let long = format!("{} {}", "é".repeat(199), "tail");
        assert_eq!(cut_to_limit(&long), "é".repeat(199));
        assert_eq!(cut_to_limit(&cut_to_limit(&long)), cut_to_limit(&long));
    }
}
