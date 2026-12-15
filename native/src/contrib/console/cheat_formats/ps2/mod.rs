//! The PS2's cheat code formats (`packs/ps2/src/cheats/formats.ts`): every device and encryption omniconvert knows
//! (raw for each device, Action Replay 1/2 and MAX, CodeBreaker v1 and v7, GameShark/Xploder), converted device to
//! device (engine.rs).

mod ar2;
mod armax;
#[rustfmt::skip]
mod armax_tables;
#[rustfmt::skip]
mod cb_tables;
mod codebreaker;
mod engine;
mod gs3;
mod translate;

use std::cell::RefCell;

use crate::platform::cheats::{CheatFormat, CheatOption, OptionKind, OptionValue, OptionValues};

const ARMAX_GAME_ID: CheatOption = CheatOption {
    id: "armaxGameId",
    label: "AR MAX game id",
    kind: OptionKind::Hex,
    default: OptionValue::Number(0x1b00),
    help: Some(
        "For new verifier lines (13 bits). Read from the codes when converting from AR MAX.",
    ),
};
const ARMAX_REGION: CheatOption = CheatOption {
    id: "armaxRegion",
    label: "AR MAX region",
    kind: OptionKind::Select(&[(0, "USA"), (1, "PAL"), (2, "Japan")]),
    default: OptionValue::Number(0),
    help: None,
};
const ARMAX_OPTIONS: &[CheatOption] = &[ARMAX_GAME_ID, ARMAX_REGION];
const MAXRAW_OPTIONS: &[CheatOption] = &[
    ARMAX_GAME_ID,
    ARMAX_REGION,
    CheatOption {
        id: "maxRawHasVerifier",
        label: "Raw AR MAX cheats start with their verifier",
        kind: OptionKind::Boolean,
        default: OptionValue::Bool(false),
        help: None,
    },
];
const GS3_KEY: &[CheatOption] = &[CheatOption {
    id: "gs3Key",
    label: "GameShark key",
    kind: OptionKind::Select(&[(1, "Key 1"), (2, "Key 2"), (3, "Key 3"), (4, "Key 4")]),
    default: OptionValue::Number(4),
    help: Some("Key 4 is the one in public use."),
}];
const AR2_OPTIONS: &[CheatOption] = &[CheatOption {
    id: "ar2Seed",
    label: "Action Replay v2 seed",
    kind: OptionKind::Hex,
    default: OptionValue::Number(0x0510_0518),
    help: Some("Goes in the DEADFACE key code."),
}];

fn options_of(id: &str) -> &'static [CheatOption] {
    match id {
        "ps2.armax" => ARMAX_OPTIONS,
        "ps2.maxraw" => MAXRAW_OPTIONS,
        "ps2.gs3" | "ps2.gs5" => GS3_KEY,
        "ps2.ar2" => AR2_OPTIONS,
        _ => &[],
    }
}

/// Random numbers 0-32767 for AR MAX code ids (xorshift, seeded from the clock).
fn clock_random() -> impl FnMut() -> u32 {
    let mut x = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u32)
        .unwrap_or(1)
        | 1;
    move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x & 0x7fff
    }
}

fn convert(text: &str, from: &str, to: &str, values: &OptionValues) -> Result<String, String> {
    let mut random = clock_random();
    let mut options = engine::ConvertOptions::new(&mut random);
    let number = |id: &str| values.get(id).map(|v| v.number());
    if let Some(v) = number("armaxGameId") {
        options.armax_game_id = v;
    }
    if let Some(v) = number("armaxRegion") {
        options.armax_region = v;
    }
    if let Some(v) = values.get("maxRawHasVerifier") {
        options.max_raw_has_verifier = v.flag();
    }
    if let Some(v) = number("gs3Key") {
        options.gs3_key = v;
    }
    if let Some(v) = number("ar2Seed") {
        options.ar2_seed = v;
    }
    engine::convert(text, from, to, &mut options)
}

thread_local! {
    /// The last text detected and what it is: every format asks about the same text in turn.
    static DETECTED: RefCell<Option<(String, Option<&'static str>)>> = const { RefCell::new(None) };
}

fn detect(text: &str, id: &str) -> f64 {
    let found = DETECTED.with(|d| {
        if let Some((last, found)) = d.borrow().as_ref()
            && last == text
        {
            return *found;
        }
        let found = engine::detect(text);
        *d.borrow_mut() = Some((text.to_owned(), found));
        found
    });
    if found == Some(id) { 0.8 } else { 0. }
}

/// The PS2's formats, raw first.
pub fn formats() -> Vec<CheatFormat> {
    engine::PS2_FORMATS
        .iter()
        .map(|f| CheatFormat {
            description: f.description,
            raw: f.id == "ps2.raw",
            convert: Some(convert),
            detect: Some(detect),
            options: options_of(f.id),
            ..CheatFormat::new(f.id, "ps2", f.name)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// MSVC's rand() after srand(1), which the reference conversions used for AR MAX code ids.
    fn msvc_rand() -> impl FnMut() -> u32 {
        let mut state: u32 = 1;
        move || {
            state = state.wrapping_mul(214_013).wrapping_add(2_531_011);
            (state >> 16) & 0x7fff
        }
    }

    fn run(text: &str, from: &str, to: &str) -> String {
        let mut random = msvc_rand();
        engine::convert(
            text,
            from,
            to,
            &mut engine::ConvertOptions::new(&mut random),
        )
        .unwrap()
    }

    /// The reference's "!<state>" lines as the port writes errors.
    fn expected_text(text: &str) -> String {
        text.split('\n')
            .map(|l| match l.strip_prefix('!') {
                Some(n) => format!("// {}", translate::translate_error(n.parse().unwrap_or(0))),
                None => l.to_owned(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Where the port knowingly differs from omniconvert: the slips fixed in translate.rs. Each entry names a case
    /// ("from>to") and the cheats whose result differs.
    fn known_differences(from: &str, to: &str) -> &'static [&'static str] {
        // omniconvert computes `address & 0xFFFFFF + load offset` (the mask plus the offset); the port adds them.
        if ["ps2.raw", "ps2.ar-raw", "ps2.ar1", "ps2.ar2"].contains(&from)
            && ["ps2.maxraw", "ps2.armax"].contains(&to)
        {
            return &["Pointer"];
        }
        // omniconvert keeps AR hook codes for AR2 only (it tests DEV_AR2 twice); the port keeps them for AR1 as well.
        if from == "ps2.raw" && to == "ps2.ar1" {
            return &["Enable (AR hook)"];
        }
        &[]
    }

    fn reference() -> Vec<Value> {
        let json = include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../packs/ps2/src/cheats/omni/fixtures/omniconvert-reference.json"
        ));
        let v: Value = serde_json::from_str(json).unwrap();
        v["cases"].as_array().unwrap().clone()
    }

    fn field<'a>(c: &'a Value, k: &str) -> &'a str {
        c[k].as_str().unwrap()
    }

    #[test]
    fn converts_as_omniconvert_does_in_all_144_reference_cases() {
        let cases = reference();
        assert_eq!(cases.len(), 144);
        let mut failed = Vec::new();
        for c in &cases {
            let (from, to) = (field(c, "from"), field(c, "to"));
            let actual = run(field(c, "input").trim_end(), from, to);
            let expected = expected_text(field(c, "expected"));
            let known = known_differences(from, to);
            let blocks = |t: &str| -> Vec<String> {
                t.trim_end()
                    .split("\n\n")
                    .filter(|b| {
                        !known
                            .iter()
                            .any(|name| b.starts_with(&format!("{name}\n")) || b == name)
                    })
                    .map(str::to_owned)
                    .collect()
            };
            if blocks(&actual) != blocks(&expected) {
                failed.push(format!("{from} > {to}"));
            }
        }
        assert!(failed.is_empty(), "differ from omniconvert: {failed:?}");
    }

    fn join(l: &[&str]) -> String {
        l.join("\n")
    }

    #[test]
    fn adds_the_load_offset_of_a_pointer_write_to_its_address() {
        // 6: pointer write, size 0 (8-bit), address 0x345678, load offset 0x10.
        let mut random = || 0;
        let out = engine::convert(
            &join(&["Pointer", "60345678 00000010", "00010001 00000004"]),
            "ps2.raw",
            "ps2.maxraw",
            &mut engine::ConvertOptions::new(&mut random),
        )
        .unwrap();
        assert_eq!(out.split('\n').nth(2), Some("40345688 00010004"));
    }

    #[test]
    fn keeps_ar_hook_codes_for_action_replay_v1() {
        let hook = join(&["Hook", "80100008 00100008", "0C041234 00000000"]);
        let via_ar1 = run(&run(&hook, "ps2.raw", "ps2.ar1"), "ps2.ar1", "ps2.raw");
        assert_eq!(
            via_ar1.split('\n').skip(1).collect::<Vec<_>>(),
            ["80100008 00100008", "0C041234 00000000"]
        );
    }

    #[test]
    fn recognises_each_format_as_omniconvert_writes_it() {
        let cases = reference();
        // omniconvert's encryption of the corpus, as each format writes it.
        let encrypted = |to: &str| -> String {
            let c = cases
                .iter()
                .find(|c| field(c, "from") == "ps2.raw" && field(c, "to") == to)
                .unwrap();
            field(c, "expected")
                .split('\n')
                .filter(|l| !l.starts_with('!'))
                .collect::<Vec<_>>()
                .join("\n")
        };
        for id in [
            "ps2.raw",
            "ps2.ar1",
            "ps2.ar2",
            "ps2.armax",
            "ps2.cb",
            "ps2.cb7-common",
            "ps2.gs3",
            "ps2.gs5",
        ] {
            assert_eq!(engine::detect(&encrypted(id)), Some(id), "{id}");
        }
    }

    // ── CodeBreaker: cb2util's test lists, through the converter ──

    fn fixture(name: &str) -> String {
        let text = match name {
            "beef.enc" => include_str!("../../../../../../packs/ps2/src/cheats/fixtures/beef.enc"),
            "beef.txt" => include_str!("../../../../../../packs/ps2/src/cheats/fixtures/beef.txt"),
            "games3.enc" => {
                include_str!("../../../../../../packs/ps2/src/cheats/fixtures/games3.enc")
            }
            "games3.txt" => {
                include_str!("../../../../../../packs/ps2/src/cheats/fixtures/games3.txt")
            }
            "gtlcpimp.enc" => {
                include_str!("../../../../../../packs/ps2/src/cheats/fixtures/gtlcpimp.enc")
            }
            "gtlcpimp.txt" => {
                include_str!("../../../../../../packs/ps2/src/cheats/fixtures/gtlcpimp.txt")
            }
            _ => unreachable!(),
        };
        text.replace("\r\n", "\n").trim_end().to_owned()
    }

    /// One test block of beef.enc / beef.txt, by its title.
    fn block(text: &str, title: &str) -> String {
        let start = text.find(&format!("\"{title}\"")).unwrap();
        match text[start..].find("\n\n\"") {
            Some(end) => text[start..start + end].to_owned(),
            None => text[start..].to_owned(),
        }
    }

    fn decrypt_code_list(text: &str) -> String {
        run(text, "ps2.cb", "ps2.cb-raw")
    }

    fn encrypt_code_list(text: &str, v7: bool) -> String {
        run(text, "ps2.cb-raw", if v7 { "ps2.cb7" } else { "ps2.cb" })
    }

    #[test]
    fn decrypts_cb2utils_fixtures_exactly_as_cb2util_does() {
        for name in ["beef", "gtlcpimp", "games3"] {
            assert_eq!(
                decrypt_code_list(&fixture(&format!("{name}.enc"))),
                fixture(&format!("{name}.txt")),
                "{name}"
            );
        }
    }

    #[test]
    fn encrypts_raw_codes_to_the_same_v1_and_v7_lists() {
        let enc = fixture("beef.enc");
        let raw = block(&fixture("beef.txt"), "Test 1: raw");
        assert_eq!(
            encrypt_code_list(&raw, false).replace("Test 1: raw", "Test 2: v1 encrypted"),
            block(&enc, "Test 2: v1 encrypted")
        );
        assert_eq!(
            encrypt_code_list(&raw, true).replace("Test 1: raw", "Test 3: v7 encrypted"),
            block(&enc, "Test 3: v7 encrypted")
        );
    }

    #[test]
    fn round_trips_v7_lists_including_a_rekey_and_beefc0df() {
        let raw = join(&[
            "\"Game\"",
            "Codes",
            "2096F5B8 000000BE",
            "BEEFC0DF 12345678",
            "00000000 00000000",
            "201F6024 00000000",
            "4011A050 00020001",
            "00000000 00000000",
        ]);
        let encrypted = encrypt_code_list(&raw, true);
        // The keying lines (the beefcodes, and the line after BEEFC0DF) are left out of the decrypted list.
        assert_eq!(
            decrypt_code_list(&encrypted),
            join(&[
                "\"Game\"",
                "Codes",
                "2096F5B8 000000BE",
                "201F6024 00000000",
                "4011A050 00020001",
                "00000000 00000000",
            ])
        );
    }

    #[test]
    fn tells_raw_lists_from_encrypted_ones() {
        let enc = fixture("beef.enc");
        assert_eq!(engine::detect(&block(&enc, "Test 1: raw")), Some("ps2.raw"));
        assert_eq!(
            engine::detect(&block(&enc, "Test 2: v1 encrypted")),
            Some("ps2.cb")
        );
        assert_eq!(
            engine::detect(&block(&enc, "Test 3: v7 encrypted")),
            Some("ps2.cb")
        );
        assert_eq!(engine::detect("no codes here"), None);
    }

    #[test]
    fn are_registered_with_their_options() {
        let all = formats();
        assert_eq!(all.len(), 13);
        assert_eq!(all[0].id, "ps2.raw");
        assert!(all[0].raw && all.iter().filter(|f| f.raw).count() == 1);
        let maxraw = all.iter().find(|f| f.id == "ps2.maxraw").unwrap();
        assert_eq!(maxraw.options.len(), 3);
        let v7 = "B4336FA9 4DFEFB79\nD08F3A49 00078A53";
        let found = crate::platform::cheats::detect(&all, v7).map(|f| f.id);
        assert_eq!(found, Some("ps2.cb"));
    }
}
