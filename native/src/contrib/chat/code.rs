//! Code in the chat as the editor colours it. A fenced block in Code Designer's own languages (`cds`, `mips`,
//! `arm`, `x86`, `asm`) is coloured as the editor colours a `.cds` file; any other language goes to the editor's
//! tree-sitter highlighter. Both take the editor's highlight theme, so a reply's code looks as it would in a tab.

use std::{cell::RefCell, ops::Range, sync::Arc};

use gpui_kit::{
    App, HighlightStyle,
    base::text::CodeBlock,
    component::{
        Theme,
        highlighter::{HighlightTheme, SyntaxHighlighter},
        input::{HighlightStyleResolver, Rope},
    },
};

/// What a text view calls to colour a code block.
pub type Highlighter = Arc<dyn Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync>;

/// The styles of `code` in the language `lang`, in `theme`.
pub fn styles(
    lang: &str,
    code: &str,
    theme: &HighlightTheme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if let Some(tokens) = crate::contrib::console::fence_tokens(lang, code) {
        // As the editor does: a name the theme has no colour for is plain text.
        return tokens
            .into_iter()
            .map(|(range, name)| (range, theme.style(name).unwrap_or_default()))
            .collect();
    }
    let mut highlighter = SyntaxHighlighter::new(lang);
    highlighter.update(None, &Rope::from_str(code), None);
    highlighter.styles(&(0..code.len()), theme)
}

/// The highlighter for the editor's current theme. The same one is handed out while the theme stays, because a
/// text view keeps a block's colours only while its highlighter is the same.
pub fn highlighter(cx: &App) -> Highlighter {
    thread_local! {
        static SHARED: RefCell<Option<(Arc<HighlightTheme>, Highlighter)>> = const { RefCell::new(None) };
    }
    let theme = Theme::global(cx).highlight_theme.clone();
    SHARED.with(|shared| {
        let mut shared = shared.borrow_mut();
        if let Some((t, h)) = shared.as_ref()
            && Arc::ptr_eq(t, &theme)
        {
            return h.clone();
        }
        let for_blocks = theme.clone();
        let h: Highlighter = Arc::new(move |block: &CodeBlock| match block.lang() {
            Some(lang) => styles(&lang, &block.code(), &for_blocks),
            None => Vec::new(),
        });
        *shared = Some((theme, h.clone()));
        h
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(theme: &HighlightTheme, name: &str) -> HighlightStyle {
        theme.style(name).unwrap_or_default()
    }

    #[test]
    fn colours_code_designer_and_assembly_as_the_editor_does() {
        let theme = HighlightTheme::default_dark();
        let code = "address $00100000\nlui v0, $0010 // pad\n";
        let cds = styles("cds", code, &theme);
        let at = |text: &str| {
            let start = code.find(text).unwrap();
            cds.iter().find(|(r, _)| r.start == start).map(|(_, s)| *s)
        };
        assert_eq!(at("address"), Some(named(&theme, "keyword")));
        assert_eq!(at("lui"), Some(named(&theme, "function")));
        assert_eq!(at("v0"), Some(named(&theme, "variable")));
        assert_eq!(at("// pad"), Some(named(&theme, "comment")));
        assert_ne!(named(&theme, "keyword"), HighlightStyle::default());
        // Languages that are not Code Designer's go to the editor's own highlighter.
        assert!(!styles("rust", "fn main() {}", &theme).is_empty());
        assert!(
            styles("no-such-language", "x", &theme)
                .iter()
                .all(|(_, s)| *s == HighlightStyle::default())
        );
    }
}
