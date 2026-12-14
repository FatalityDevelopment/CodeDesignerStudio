//! The hex view for binary files (`web/src/contrib/files/hexView.tsx`): offset, 16 bytes in hex and their ASCII.
//! Only the rows on screen are laid out, so large files scroll smoothly.

use std::sync::Arc;

use gpui_kit::{
    ElementId, InteractiveElement, IntoElement, ParentElement, Styled, div, px, rgb, uniform_list,
};

use crate::theme;

const ROW_BYTES: usize = 16;
const ROW_HEIGHT: f32 = 20.;

/// One row: the bytes in hex (a wider gap after the eighth) and their printable ASCII.
pub fn hex_row(bytes: &[u8], offset: usize) -> (String, String) {
    let mut hex = String::new();
    let mut ascii = String::new();
    for i in 0..ROW_BYTES {
        match bytes.get(offset + i) {
            Some(b) => {
                hex.push_str(&format!("{b:02X}"));
                hex.push_str(if i == 7 { "  " } else { " " });
                ascii.push(if (0x20..0x7f).contains(b) {
                    *b as char
                } else {
                    '.'
                });
            }
            None => hex.push_str("   "),
        }
    }
    (hex.trim_end().to_owned(), ascii)
}

fn row(offset: String, hex: String, ascii: String) -> gpui_kit::Div {
    div()
        .h(px(ROW_HEIGHT))
        .flex()
        .gap(px(24.))
        .px(px(20.))
        .whitespace_nowrap()
        .child(div().text_color(rgb(0x6e7681)).child(offset))
        .child(div().w(px(49. * 8.)).child(hex))
        .child(div().text_color(rgb(0xce9178)).child(ascii))
}

pub fn hex_view(id: impl Into<ElementId>, bytes: Arc<Vec<u8>>) -> impl IntoElement {
    let rows = bytes.len().div_ceil(ROW_BYTES);
    let digits = format!("{:X}", bytes.len()).len().max(8);
    div()
        .size_full()
        .flex()
        .flex_col()
        .font_family(theme::MONO_FONT)
        .text_size(px(13.))
        .line_height(px(ROW_HEIGHT))
        .child(
            row(
                format!("{:<digits$}", "Offset"),
                "00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F".into(),
                "Decoded Text".into(),
            )
            .flex_shrink_0()
            .text_color(theme::description_foreground())
            .border_b_1()
            .border_color(theme::panel_border()),
        )
        .child(
            uniform_list(id, rows, move |range, _, _| {
                range
                    .map(|r| {
                        let (hex, ascii) = hex_row(&bytes, r * ROW_BYTES);
                        row(format!("{:0digits$X}", r * ROW_BYTES), hex, ascii)
                            .id(r)
                            .hover(|s| s.bg(theme::list_hover()))
                    })
                    .collect()
            })
            .flex_1(),
        )
}

#[cfg(test)]
mod tests {
    use super::hex_row;

    #[test]
    fn formats_a_row_as_the_web_build() {
        let bytes: Vec<u8> = (0x41..0x51).collect();
        let (hex, ascii) = hex_row(&bytes, 0);
        assert_eq!(hex, "41 42 43 44 45 46 47 48  49 4A 4B 4C 4D 4E 4F 50");
        assert_eq!(ascii, "ABCDEFGHIJKLMNOP");
        let (hex, ascii) = hex_row(&[0x00, 0x7f], 0);
        assert_eq!(hex, "00 7F");
        assert_eq!(ascii, "..");
    }
}
