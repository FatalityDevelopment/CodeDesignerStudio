//! The consoles' cheat code formats, ported from their packs' scripts (`packs/<console>/src/cheats/`) so Studio
//! reads and writes device codes without a browser: the PS2's (every device omniconvert knows: Action Replay v1/v2
//! and MAX, CodeBreaker v1 and v7, GameShark/Xploder, and raw codes for each), the DS's (Action Replay DS,
//! CodeBreaker DS, raw) and the Xbox's (raw). They go into the cheat format registry (`platform::cheats`).

mod nds;
mod ps2;
mod xbox;

use gpui_kit::App;

use crate::platform::cheats;

pub fn activate(cx: &mut App) {
    for format in ps2::formats()
        .into_iter()
        .chain(nds::formats())
        .chain(xbox::formats())
    {
        cheats::register(cx, format);
    }
}

#[cfg(test)]
mod tests {
    use crate::contrib::console::consoles::write_codes;

    #[test]
    fn ps2_raw_writes_put_whole_words_in_32_bit_codes_and_loose_bytes_in_8_bit_ones() {
        assert_eq!(
            write_codes("ps2", "ee-ram", 0x0010_0000, &[0x78, 0x56, 0x34, 0x12]).unwrap(),
            ["20100000 12345678"]
        );
        assert_eq!(
            write_codes("ps2", "ee", 0x8010_0003, &[0xaa, 1, 2, 3, 4]).unwrap(),
            ["00100003 000000AA", "20100004 04030201"]
        );
        assert!(write_codes("ps2", "iop-ram", 0, &[0; 4]).is_none());
    }
}
