//! The Xbox's cheat code format (`packs/xbox/src/cheats/formats.ts`): raw codes in CodeBreaker's layout on the CPU's
//! linear addresses (`TAAAAAAA VVVVVVVV`), as XboxEmulator's cheat engine runs them (`xbox-raw`): 0/1/2 write
//! 8/16/32 bits, 3 increments, 4 slides, 5 copies, 6 pointer writes, 7 bitwise, C every Nth frame, D/E conditions
//! (D over the rest of its cheat, E over the next lines).

use super::nds::code_line;
use crate::platform::cheats::{CheatFormat, OptionValues};

/// How much `text` looks like raw Xbox codes: the share of its code lines whose type the engine runs.
fn detect_raw(text: &str) -> f64 {
    let codes: Vec<(u32, u32)> = text.lines().filter_map(code_line).collect();
    if codes.is_empty() {
        return 0.;
    }
    let known = codes
        .iter()
        .filter(|(a, _)| matches!(a >> 28, 0..=7 | 0xc..=0xe))
        .count();
    known as f64 / codes.len() as f64
}

fn convert(text: &str, _: &str, _: &str, _: &OptionValues) -> Result<String, String> {
    Ok(text.to_owned())
}

/// The Xbox's format.
pub fn formats() -> Vec<CheatFormat> {
    vec![CheatFormat {
        description: "CodeBreaker's raw layout on the CPU's linear addresses: 0/1/2 write 8/16/32 bits, 3 increment, 4 slide, 5 copy, 6 pointer write, 7 bitwise, C every Nth frame, D and E conditions. Code Designer's patches compile to it.",
        raw: true,
        convert: Some(convert),
        detect: Some(|text, _| detect_raw(text)),
        ..CheatFormat::new("xbox.raw", "xbox", "Raw")
    }]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contrib::console::consoles::write_codes;

    #[test]
    fn write_bytes_at_linear_addresses_with_the_widest_aligned_writes() {
        assert_eq!(
            write_codes("xbox", "ia32", 0x0012_3456, &[1, 2, 3, 4, 5]).unwrap(),
            [
                "10123456 00000201",
                "10123458 00000403",
                "0012345A 00000005"
            ]
        );
        assert_eq!(
            write_codes("xbox", "x86", 0x0010_0000, &[0x78, 0x56, 0x34, 0x12]).unwrap(),
            ["20100000 12345678"]
        );
    }

    #[test]
    fn write_only_in_the_cpus_space_below_28_bits() {
        assert!(write_codes("xbox", "ram", 0x100, &[1]).is_none());
        assert!(write_codes("xbox", "ia32", 0x8001_0000, &[1]).is_none());
    }

    #[test]
    fn are_detected_by_their_code_types() {
        assert_eq!(
            detect_raw("Infinite ammo\n2012ABC0 00000063\nD0100000 00000001"),
            1.
        );
        assert_eq!(detect_raw("C0010000 00000003\n2012ABC0 00000063"), 1.);
        assert_eq!(detect_raw("F0000000 00000000"), 0.);
        assert_eq!(detect_raw("no codes here"), 0.);
    }

    #[test]
    fn are_the_raw_format_for_the_engines_xbox_raw() {
        let f = formats();
        assert_eq!(
            f.iter()
                .map(|f| (f.id, f.console, f.raw))
                .collect::<Vec<_>>(),
            [("xbox.raw", "xbox", true)]
        );
    }
}
