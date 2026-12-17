//! Code in the chat as the rest of Code Designer colours it. A fenced block in Code Designer's own languages (`cds`,
//! `mips`, `arm`, `x86`, `asm`) takes the shared code colours (Settings › Code Colors), as a `.cds` file in the
//! editor and the Disassembly do: `a0` is the same colour in a reply as in a listing. Any other language goes to the
//! editor's tree-sitter highlighter, in the editor's highlight theme.

use std::{cell::RefCell, ops::Range, sync::Arc};

use gpui_kit::{
    App, HighlightStyle,
    base::text::CodeBlock,
    component::{
        Theme,
        highlighter::{HighlightTheme, SyntaxHighlighter},
        input::Rope,
    },
};

use crate::platform::code_colors::{self, Palette};

/// What a text view calls to colour a code block.
pub type Highlighter = Arc<dyn Fn(&CodeBlock) -> Vec<(Range<usize>, HighlightStyle)> + Send + Sync>;

/// The styles of `code` in the language `lang`: Code Designer's languages in `palette`, the rest in `theme`.
pub fn styles(
    lang: &str,
    code: &str,
    palette: &Palette,
    theme: &HighlightTheme,
) -> Vec<(Range<usize>, HighlightStyle)> {
    if let Some(tokens) = crate::contrib::console::fence_tokens(lang, code) {
        return tokens
            .into_iter()
            .map(|(range, token)| {
                let style = HighlightStyle {
                    color: Some(palette.get(token).into()),
                    ..Default::default()
                };
                (range, style)
            })
            .collect();
    }
    let mut highlighter = SyntaxHighlighter::new(lang);
    highlighter.update(None, &Rope::from_str(code), None);
    highlighter.styles(&(0..code.len()), theme)
}

/// The highlighter for the code colours and the editor's theme now. The same one is handed out while neither
/// changes, because a text view keeps a block's colours only while its highlighter is the same; a changed colour
/// gives a new one, and every block is coloured again.
pub fn highlighter(cx: &App) -> Highlighter {
    type Shared = Option<(Palette, Arc<HighlightTheme>, Highlighter)>;
    thread_local! {
        static SHARED: RefCell<Shared> = const { RefCell::new(None) };
    }
    let theme = Theme::global(cx).highlight_theme.clone();
    let palette = code_colors::current();
    SHARED.with(|shared| {
        let mut shared = shared.borrow_mut();
        if let Some((p, t, h)) = shared.as_ref()
            && *p == palette
            && Arc::ptr_eq(t, &theme)
        {
            return h.clone();
        }
        let for_blocks = theme.clone();
        let h: Highlighter = Arc::new(move |block: &CodeBlock| match block.lang() {
            Some(lang) => styles(&lang, &block.code(), &palette, &for_blocks),
            None => Vec::new(),
        });
        *shared = Some((palette, theme, h.clone()));
        h
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::code_colors::{Role, Token};

    #[test]
    fn colours_code_designer_and_assembly_as_the_disassembly_does() {
        let theme = HighlightTheme::default_dark();
        let palette = Palette::default_colours();
        let code = "address $00100000\nlui a0, $0010 // pad\nbeq v0, zero, :loop\n";
        let cds = styles("cds", code, &palette, &theme);
        let at = |text: &str| {
            let start = code.find(text).unwrap();
            cds.iter()
                .find(|(r, _)| r.start == start)
                .and_then(|(_, s)| s.color)
        };
        let colour = |t: Token| Some(palette.get(t).into());
        assert_eq!(at("address"), colour(Token::Keyword));
        assert_eq!(at("lui"), colour(Token::Mnemonic));
        assert_eq!(at("beq"), colour(Token::Branch));
        assert_eq!(at("a0"), colour(Token::Register(Role::Argument)));
        assert_eq!(at("v0"), colour(Token::Register(Role::Return)));
        assert_eq!(at("$0010"), colour(Token::Number));
        assert_eq!(at("// pad"), colour(Token::Comment));
        // The same register is the colour the Disassembly gives it.
        assert_eq!(at("a0"), palette.register("a0").map(Into::into));
        // Languages that are not Code Designer's go to the editor's own highlighter.
        assert!(!styles("rust", "fn main() {}", &palette, &theme).is_empty());
        assert!(
            styles("no-such-language", "x", &palette, &theme)
                .iter()
                .all(|(_, s)| *s == HighlightStyle::default())
        );
    }
}
