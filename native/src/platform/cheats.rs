//! Cheat code formats (`web/src/platform/cheats.ts`), contributed by the consoles' features. A format converts its
//! device's codes either straight to another format of its console (`convert`, when a console converts device to
//! device, as the PS2's does) or through the console's raw form (`to_raw` / `from_raw`). Titles and descriptions
//! between the codes are kept. Formats can ask for options (an AR MAX game id, a GameShark key).

use std::collections::BTreeMap;

use gpui_kit::{App, Global};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OptionKind {
    Hex,
    // No format asks for a plain number yet (the web build's kinds, for those that will).
    #[allow(dead_code)]
    Number,
    /// Values and their labels.
    Select(&'static [(u32, &'static str)]),
    Boolean,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptionValue {
    Number(u32),
    Bool(bool),
}

impl OptionValue {
    pub fn number(self) -> u32 {
        match self {
            Self::Number(n) => n,
            Self::Bool(b) => u32::from(b),
        }
    }

    pub fn flag(self) -> bool {
        match self {
            Self::Number(n) => n != 0,
            Self::Bool(b) => b,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheatOption {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: OptionKind,
    pub default: OptionValue,
    pub help: Option<&'static str>,
}

pub type OptionValues = BTreeMap<String, OptionValue>;

/// Converts `text` from the format `from` (an id) to the format `to`, with the options' values.
pub type ConvertFn =
    fn(text: &str, from: &str, to: &str, options: &OptionValues) -> Result<String, String>;
pub type RawFn = fn(text: &str) -> Result<String, String>;
/// How sure it is that `text` is in the format `id`, 0 to 1 (for Auto-detect).
pub type DetectFn = fn(text: &str, id: &str) -> f64;

#[derive(Clone, Copy)]
pub struct CheatFormat {
    /// Unique, by convention "<console>.<format>": "ps2.cb7".
    pub id: &'static str,
    /// The console id it is for.
    pub console: &'static str,
    pub name: &'static str,
    /// Empty when there is none.
    pub description: &'static str,
    /// The raw format itself (converting to or from it changes nothing).
    pub raw: bool,
    /// Converts this format's text to another format of the same console that also has `convert`.
    pub convert: Option<ConvertFn>,
    /// This format's code list as raw codes; an error when the text cannot be read.
    pub to_raw: Option<RawFn>,
    /// Raw codes in this format.
    pub from_raw: Option<RawFn>,
    pub detect: Option<DetectFn>,
    /// Settings this format needs when it is read or written.
    pub options: &'static [CheatOption],
}

impl CheatFormat {
    /// A format with nothing but its names; the rest is filled in with struct update syntax.
    pub const fn new(id: &'static str, console: &'static str, name: &'static str) -> Self {
        Self {
            id,
            console,
            name,
            description: "",
            raw: false,
            convert: None,
            to_raw: None,
            from_raw: None,
            detect: None,
            options: &[],
        }
    }
}

impl std::fmt::Debug for CheatFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.id)
    }
}

impl PartialEq for CheatFormat {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

#[derive(Default)]
struct Registry(Vec<CheatFormat>);
impl Global for Registry {}

/// Adds a format, in the place of one with its id.
pub fn register(cx: &mut App, format: CheatFormat) {
    let list = &mut cx.default_global::<Registry>().0;
    list.retain(|f| f.id != format.id);
    list.push(format);
}

/// The formats of a console (or every format), the raw one first, in the order registered.
pub fn formats(cx: &App, console: Option<&str>) -> Vec<CheatFormat> {
    let all = cx
        .try_global::<Registry>()
        .map(|r| r.0.as_slice())
        .unwrap_or_default();
    sorted(all, console)
}

fn sorted(all: &[CheatFormat], console: Option<&str>) -> Vec<CheatFormat> {
    let mut list: Vec<CheatFormat> = all
        .iter()
        .filter(|f| console.is_none_or(|c| f.console == c))
        .copied()
        .collect();
    list.sort_by_key(|f| !f.raw);
    list
}

/// The format the text most likely is in, among `formats` (a console's).
pub fn detect(formats: &[CheatFormat], text: &str) -> Option<CheatFormat> {
    let mut best: Option<(CheatFormat, f64)> = None;
    for f in formats {
        let score = f.detect.map(|d| d(text, f.id)).unwrap_or(0.);
        if score > 0. && best.is_none_or(|(_, s)| score > s) {
            best = Some((*f, score));
        }
    }
    best.map(|(f, _)| f)
}

/// The options some formats need, each once.
pub fn options(list: &[Option<&CheatFormat>]) -> Vec<CheatOption> {
    let mut out: Vec<CheatOption> = Vec::new();
    for o in list.iter().flatten().flat_map(|f| f.options) {
        if !out.iter().any(|seen| seen.id == o.id) {
            out.push(*o);
        }
    }
    out
}

/// Converts a code list between two formats of a console: directly when both can, else through raw. Options not in
/// `values` take their defaults.
pub fn convert(
    text: &str,
    from: &CheatFormat,
    to: &CheatFormat,
    values: &OptionValues,
) -> Result<String, String> {
    if from.console != to.console {
        return Err(format!(
            "{} is for {}, {} for {}.",
            from.name, from.console, to.name, to.console
        ));
    }
    let values: OptionValues = options(&[Some(from), Some(to)])
        .into_iter()
        .map(|o| {
            (
                o.id.to_owned(),
                values.get(o.id).copied().unwrap_or(o.default),
            )
        })
        .collect();
    if let (Some(convert), Some(_)) = (from.convert, to.convert) {
        return convert(text, from.id, to.id, &values);
    }
    let raw = if from.raw {
        text.to_owned()
    } else if let Some(to_raw) = from.to_raw {
        to_raw(text)?
    } else {
        return Err(format!("{} cannot be read as raw codes.", from.name));
    };
    if to.raw {
        return Ok(raw);
    }
    match to.from_raw {
        Some(from_raw) => from_raw(&raw),
        None => Err(format!("{} cannot be written from raw codes.", to.name)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: CheatFormat = CheatFormat {
        raw: true,
        to_raw: Some(|t| Ok(t.to_owned())),
        from_raw: Some(|t| Ok(t.to_owned())),
        detect: Some(|_, _| 0.1),
        ..CheatFormat::new("x.raw", "x", "Raw")
    };
    const UPPER: CheatFormat = CheatFormat {
        to_raw: Some(|t| Ok(t.to_lowercase())),
        from_raw: Some(|t| Ok(t.to_uppercase())),
        detect: Some(|t, _| if t == t.to_uppercase() { 0.8 } else { 0. }),
        ..CheatFormat::new("x.upper", "x", "Upper")
    };
    const OTHER: CheatFormat = CheatFormat {
        raw: true,
        to_raw: Some(|t| Ok(t.to_owned())),
        from_raw: Some(|t| Ok(t.to_owned())),
        ..CheatFormat::new("y.raw", "y", "Raw")
    };

    #[test]
    fn convert_through_raw_and_detect_the_likeliest_format() {
        let all = [UPPER, RAW, OTHER];
        let x = sorted(&all, Some("x"));
        assert_eq!(
            x.iter().map(|f| f.id).collect::<Vec<_>>(),
            ["x.raw", "x.upper"]
        );
        let none = OptionValues::new();
        assert_eq!(convert("abc 123", &RAW, &UPPER, &none).unwrap(), "ABC 123");
        assert_eq!(convert("ABC 123", &UPPER, &RAW, &none).unwrap(), "abc 123");
        assert_eq!(detect(&x, "ABC").map(|f| f.id), Some("x.upper"));
        assert_eq!(detect(&x, "abc").map(|f| f.id), Some("x.raw"));
        assert!(
            convert("a", &RAW, &OTHER, &none)
                .unwrap_err()
                .contains("is for x")
        );
        assert!(sorted(&[], None).is_empty());
    }

    const KEY: &[CheatOption] = &[CheatOption {
        id: "key",
        label: "Key",
        kind: OptionKind::Number,
        default: OptionValue::Number(4),
        help: None,
    }];
    const KEY_ON: &[CheatOption] = &[
        CheatOption {
            id: "key",
            label: "Key again",
            kind: OptionKind::Number,
            default: OptionValue::Number(9),
            help: None,
        },
        CheatOption {
            id: "on",
            label: "On",
            kind: OptionKind::Boolean,
            default: OptionValue::Bool(false),
            help: None,
        },
    ];

    fn direct(text: &str, _: &str, to: &str, values: &OptionValues) -> Result<String, String> {
        Ok(format!("{text}>{to} {values:?}"))
    }

    #[test]
    fn convert_directly_when_both_formats_can_with_their_options_and_defaults() {
        let a = CheatFormat {
            convert: Some(direct),
            options: KEY,
            ..CheatFormat::new("z.a", "z", "z.a")
        };
        let b = CheatFormat {
            convert: Some(direct),
            options: KEY_ON,
            ..CheatFormat::new("z.b", "z", "z.b")
        };
        assert_eq!(
            options(&[Some(&a), Some(&b)])
                .iter()
                .map(|o| o.label)
                .collect::<Vec<_>>(),
            ["Key", "On"]
        );
        let mut values = OptionValues::new();
        values.insert("on".into(), OptionValue::Bool(true));
        assert_eq!(
            convert("codes", &a, &b, &values).unwrap(),
            r#"codes>z.b {"key": Number(4), "on": Bool(true)}"#
        );
    }
}
