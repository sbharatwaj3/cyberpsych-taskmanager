//! OS-supplied text is untrusted: strip anything that could move the cursor or reorder text.

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

fn is_misleading(c: char) -> bool {
    c.is_control()
        || matches!(c,
            '\u{00AD}' | '\u{061C}' | '\u{180E}' | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}'
            | '\u{FFF9}'..='\u{FFFB}' | '\u{E0000}'..='\u{E007F}')
}

/// Removes control, bidirectional and invisible formatting characters.
pub fn sanitize(text: &str) -> String {
    text.chars().filter(|c| !is_misleading(*c)).collect()
}

/// Sanitizes, then cuts to at most `max_width` terminal cells on a grapheme boundary,
/// ending in `…` when something was removed.
pub fn fit_text(text: &str, max_width: usize) -> String {
    let clean = sanitize(text);
    // Per grapheme, as ratatui draws it: some ligatures measure narrower as a whole string.
    if clean
        .graphemes(true)
        .map(UnicodeWidthStr::width)
        .sum::<usize>()
        <= max_width
    {
        return clean;
    }
    if max_width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for g in clean.graphemes(true) {
        let w = g.width();
        if used + w > max_width - 1 {
            break;
        }
        out.push_str(g);
        used += w;
    }
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_escape_and_bidi_controls() {
        assert_eq!(
            sanitize("ev\u{1b}[31mil\u{202E}exe.txt\n"),
            "ev[31milexe.txt"
        );
    }

    #[test]
    fn cuts_wide_text_without_splitting_a_grapheme() {
        assert_eq!(fit_text("日本語プロセス", 6), "日本…");
        assert_eq!(fit_text("rustc", 5), "rustc");
        assert_eq!(fit_text("rustc.exe", 5), "rust…");
        assert_eq!(fit_text("rustc", 0), "");
        // Measured as a whole string this ligature is one cell, but it is drawn as two.
        let drawn: usize = fit_text(&"لا".repeat(30), 31)
            .graphemes(true)
            .map(|g| g.width())
            .sum();
        assert!(drawn <= 31, "{drawn}");
        for w in 0..12 {
            assert!(fit_text("a日👩‍🚀éb語c", w).width() <= w);
        }
    }
}
