//! Cheat text files as the cheat archive keeps them (`web/src/contrib/console/cheatArchiveModel.ts`), read into
//! folders of cheats and written back in the same form:
//!
//! - CMP (".CMP.txt", the CheatCodeArchive's databases): `^1 = Hash: …` header lines, `!Folder:` … `!!` folders,
//!   `+Name` cheats, `%Credit: …` credits, `$AAAAAAAA VVVVVVVV` codes;
//! - Code Designer's cheat files: `[--SectionStart:Folder--]` sections, `[Name]` cheats, `// Description:` and
//!   `// Author:` lines, code lines;
//! - anything else: plain text, a name line then its code lines (as pasted cheats).

use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Cmp,
    Cd,
    Plain,
}

impl Format {
    pub fn name(self) -> &'static str {
        match self {
            Format::Cmp => "CMP",
            Format::Cd => "Code Designer",
            Format::Plain => "text",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArchiveCheat {
    pub name: String,
    /// Who made it (CMP %Credit, Code Designer // Author).
    pub credits: Vec<String>,
    /// Other comments (Code Designer // Description).
    pub notes: Vec<String>,
    /// Code lines, as written ("2010DE30 34842710", "0023EC82 0000[Joker:PS2]").
    pub codes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArchiveFolder {
    pub name: String,
    pub cheats: Vec<ArchiveCheat>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArchiveDoc {
    pub format: Format,
    /// Header lines kept as they are (CMP ^ lines).
    pub header: Vec<String>,
    /// Folders in order; cheats outside any folder are in one named "".
    pub folders: Vec<ArchiveFolder>,
    /// How the file labels credits (CMP: "Credit" or "Credits").
    pub credit_label: Option<String>,
}

/// A code line: eight hex digits, space or tab, then something.
fn is_code(line: &str) -> bool {
    let b = line.as_bytes();
    b.len() > 9
        && b[..8].iter().all(u8::is_ascii_hexdigit)
        && (b[8] == b' ' || b[8] == b'\t')
        && line[9..]
            .trim_start()
            .chars()
            .next()
            .is_some_and(|c| !c.is_whitespace())
}

pub fn detect_format(text: &str) -> Format {
    let lines: Vec<&str> = text.lines().map(str::trim_start).collect();
    let lower = |l: &str| l.to_lowercase();
    if lines.iter().any(|l| l.starts_with("[--SectionStart:"))
        || lines.iter().any(|l| {
            let l = lower(l);
            let rest = l.strip_prefix("//").map(str::trim_start).unwrap_or("");
            l.starts_with("//") && (rest.starts_with("description:") || rest.starts_with("author:"))
        })
    {
        return Format::Cd;
    }
    if lines
        .iter()
        .any(|l| l.starts_with(['+', '$', '!', '^', '%']))
        && lines.iter().any(|l| {
            l.strip_prefix('$').is_some_and(|r| {
                r.len() >= 8 && r.as_bytes()[..8].iter().all(u8::is_ascii_hexdigit)
            })
        })
    {
        return Format::Cmp;
    }
    if lines.iter().any(|l| {
        let t = l.trim_end();
        t.starts_with('[') && t.ends_with(']') && t.len() > 2 && !t[1..t.len() - 1].contains(']')
    }) {
        return Format::Cd;
    }
    Format::Plain
}

/// A cheat file's text as folders of cheats.
pub fn parse_archive(text: &str) -> ArchiveDoc {
    let format = detect_format(text);
    let mut doc = ArchiveDoc {
        format,
        header: Vec::new(),
        folders: Vec::new(),
        credit_label: None,
    };
    // Indexes of the folder and cheat being filled.
    let mut folder: Option<usize> = None;
    let mut cheat: Option<usize> = None;

    fn named(
        doc: &mut ArchiveDoc,
        folder: &mut Option<usize>,
        cheat: &mut Option<usize>,
        name: String,
    ) {
        doc.folders.push(ArchiveFolder {
            name,
            cheats: Vec::new(),
        });
        *folder = Some(doc.folders.len() - 1);
        *cheat = None;
    }
    fn start(
        doc: &mut ArchiveDoc,
        folder: &mut Option<usize>,
        cheat: &mut Option<usize>,
        name: String,
    ) {
        if folder.is_none() {
            named(doc, folder, cheat, String::new());
        }
        let f = &mut doc.folders[folder.expect("a folder")];
        f.cheats.push(ArchiveCheat {
            name,
            ..Default::default()
        });
        *cheat = Some(f.cheats.len() - 1);
    }
    fn add_code(
        doc: &mut ArchiveDoc,
        folder: &mut Option<usize>,
        cheat: &mut Option<usize>,
        code: String,
    ) {
        if cheat.is_none() {
            start(doc, folder, cheat, "Codes".into());
        }
        doc.folders[folder.expect("a folder")].cheats[cheat.expect("a cheat")]
            .codes
            .push(code);
    }
    fn current(
        doc: &mut ArchiveDoc,
        folder: Option<usize>,
        cheat: Option<usize>,
    ) -> Option<&mut ArchiveCheat> {
        doc.folders.get_mut(folder?)?.cheats.get_mut(cheat?)
    }

    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        match format {
            Format::Cmp => {
                if line.starts_with('^') {
                    doc.header.push(line.to_owned());
                } else if line == "!!" {
                    folder = None;
                    cheat = None;
                } else if let Some(name) = line.strip_prefix('!') {
                    let name = name.trim_end().trim_end_matches(':').trim().to_owned();
                    named(&mut doc, &mut folder, &mut cheat, name);
                } else if let Some(name) = line.strip_prefix('+') {
                    start(&mut doc, &mut folder, &mut cheat, name.trim().to_owned());
                } else if let Some(rest) = line.strip_prefix('%') {
                    let rest = rest.trim_start();
                    let lower = rest.to_lowercase();
                    let label = ["credits", "credit"]
                        .into_iter()
                        .find(|l| {
                            lower.starts_with(l) && lower[l.len()..].trim_start().starts_with(':')
                        })
                        .map(|l| rest[..l.len()].to_owned());
                    let credit = match &label {
                        Some(l) => rest[l.len()..].trim_start()[1..].trim().to_owned(),
                        None => rest.trim().to_owned(),
                    };
                    if doc.credit_label.is_none() {
                        doc.credit_label = label;
                    }
                    if let Some(c) = current(&mut doc, folder, cheat) {
                        c.credits.push(credit);
                    }
                } else if let Some(code) = line.strip_prefix('$') {
                    add_code(&mut doc, &mut folder, &mut cheat, code.trim().to_owned());
                } else if let Some(c) = current(&mut doc, folder, cheat) {
                    let note = line
                        .strip_prefix('#')
                        .map(str::trim_start)
                        .unwrap_or(line)
                        .to_owned();
                    c.notes.push(note);
                }
            }
            Format::Cd => {
                if let Some(section) = line
                    .strip_prefix("[--SectionStart:")
                    .and_then(|r| r.strip_suffix("--]"))
                {
                    named(&mut doc, &mut folder, &mut cheat, section.trim().to_owned());
                } else if let Some(name) = line.strip_prefix('[').and_then(|r| r.strip_suffix(']'))
                {
                    start(&mut doc, &mut folder, &mut cheat, name.trim().to_owned());
                } else if let Some(comment) = line.strip_prefix("//") {
                    let comment = comment.trim_start();
                    let lower = comment.to_lowercase();
                    let tagged = ["description", "author"].into_iter().find(|t| {
                        lower.starts_with(t) && lower[t.len()..].trim_start().starts_with(':')
                    });
                    if let Some(c) = current(&mut doc, folder, cheat) {
                        match tagged {
                            Some(t) => {
                                let value = comment[t.len()..].trim_start()[1..].trim().to_owned();
                                if t == "author" {
                                    c.credits.push(value)
                                } else {
                                    c.notes.push(value)
                                }
                            }
                            None => c.notes.push(comment.to_owned()),
                        }
                    }
                } else {
                    add_code(&mut doc, &mut folder, &mut cheat, line.to_owned());
                }
            }
            Format::Plain => {
                if is_code(line) {
                    add_code(&mut doc, &mut folder, &mut cheat, line.to_owned());
                } else {
                    let name = line
                        .trim_start_matches(['#', '['])
                        .trim_start()
                        .trim_end_matches(']')
                        .trim_end()
                        .to_owned();
                    start(&mut doc, &mut folder, &mut cheat, name);
                }
            }
        }
    }
    doc.folders
        .retain(|f| !f.cheats.is_empty() || !f.name.is_empty());
    doc
}

/// The file's text again, in its own format (the round trip the tests hold the reader to).
#[cfg_attr(not(test), allow(dead_code))]
pub fn serialize_archive(doc: &ArchiveDoc) -> String {
    let mut out: Vec<String> = Vec::new();
    match doc.format {
        Format::Cmp => {
            out.extend(doc.header.iter().cloned());
            let label = doc.credit_label.as_deref().unwrap_or("Credit");
            for f in &doc.folders {
                if !f.name.is_empty() {
                    out.push(format!("!{}:", f.name));
                }
                for c in &f.cheats {
                    out.push(format!("+{}", c.name));
                    out.extend(c.notes.iter().map(|n| format!("# {n}")));
                    out.extend(c.credits.iter().map(|cr| format!("%{label}: {cr}")));
                    out.extend(c.codes.iter().map(|code| format!("${code}")));
                }
                if !f.name.is_empty() {
                    out.push("!!".into());
                }
            }
            format!("{}\n", out.join("\n"))
        }
        Format::Cd => {
            for f in &doc.folders {
                if !out.is_empty() {
                    out.push(String::new());
                }
                if !f.name.is_empty() {
                    out.push(format!("[--SectionStart:{}--]", f.name));
                    out.push(String::new());
                }
                for c in &f.cheats {
                    out.push(format!("[{}]", c.name));
                    out.extend(c.notes.iter().map(|n| format!("// Description: {n}")));
                    out.extend(c.credits.iter().map(|cr| format!("// Author: {cr}")));
                    out.extend(c.codes.iter().cloned());
                    out.push(String::new());
                }
            }
            format!("{}\n", out.join("\n").trim_end())
        }
        Format::Plain => {
            for f in &doc.folders {
                for c in &f.cheats {
                    out.push(c.name.clone());
                    out.extend(c.codes.iter().cloned());
                    out.push(String::new());
                }
            }
            format!("{}\n", out.join("\n").trim_end())
        }
    }
}

/// What the header lines say (`^2 = GameID: SLUS_216.93` → "gameid": "SLUS_216.93").
pub fn header_fields(doc: &ArchiveDoc) -> HashMap<String, String> {
    let mut fields = HashMap::new();
    for line in &doc.header {
        let rest = line
            .trim_start_matches('^')
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .trim_start();
        let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
        if let Some((k, v)) = rest.split_once(':') {
            fields.insert(k.trim().to_lowercase(), v.trim().to_owned());
        }
    }
    fields
}

/// A serial written anywhere in `text` ("SLUS_216.93", "slus-21693"), normalized ("SLUS-21693").
pub fn serial_in(text: &str) -> Option<String> {
    let t = text.to_uppercase();
    let b = t.as_bytes();
    let word = |i: usize| i >= b.len() || !(b[i].is_ascii_alphanumeric() || b[i] == b'_');
    for i in 0..b.len() {
        if i > 0 && !word(i - 1) {
            continue;
        }
        let Some(rest) = b.get(i..) else { break };
        if rest.len() < 9
            || !rest[..4].iter().all(u8::is_ascii_uppercase)
            || !matches!(rest[4], b'-' | b'_' | b' ')
        {
            continue;
        }
        let digits = &rest[5..];
        let (a, after) = (digits.get(..3), 3);
        let Some(a) = a.filter(|d| d.iter().all(u8::is_ascii_digit)) else {
            continue;
        };
        let skip = usize::from(digits.get(after) == Some(&b'.'));
        let Some(c) = digits
            .get(after + skip..after + skip + 2)
            .filter(|d| d.iter().all(u8::is_ascii_digit))
        else {
            continue;
        };
        let end = i + 5 + after + skip + 2;
        if !word(end) {
            continue;
        }
        return Some(format!(
            "{}-{}{}",
            &t[i..i + 4],
            std::str::from_utf8(a).unwrap_or_default(),
            std::str::from_utf8(c).unwrap_or_default()
        ));
    }
    None
}

/// A file's title and serial from its name ("007 Agent Under Fire (NTSC-U) - SLUS_202.65.CMP.txt").
pub fn describe_file(file_name: &str) -> (String, Option<String>) {
    let lower = file_name.to_lowercase();
    let mut base = file_name;
    for ext in [".txt", ".cht", ".cmp", ".cb", ".pnach"] {
        if lower.ends_with(ext) {
            base = &file_name[..file_name.len() - ext.len()];
            break;
        }
    }
    if base.to_lowercase().ends_with(".cmp") {
        base = &base[..base.len() - 4];
    }
    if let Some((title, serial)) = base.rsplit_once(" - ") {
        let s = serial.trim();
        let b = s.as_bytes();
        let ok = (b.len() == 10 || b.len() == 11)
            && b[..4].iter().all(u8::is_ascii_alphabetic)
            && matches!(b[4], b'_' | b'-')
            && b[5..8].iter().all(u8::is_ascii_digit)
            && {
                let tail = &b[8..];
                (tail.len() == 2 && tail.iter().all(u8::is_ascii_digit))
                    || (tail.len() == 3
                        && tail[0] == b'.'
                        && tail[1..].iter().all(u8::is_ascii_digit))
            };
        if ok {
            return (title.trim().to_owned(), Some(s.to_uppercase()));
        }
    }
    (base.replace('_', " ").trim().to_owned(), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CMP: &str = "^1 = Hash: F0DA487A
^2 = GameID: SLUS_216.93
^3 = NAME: 7 Wonders Ancient World
!Masters:
+Enable Code (MUST BE ON)
$901C3498 0C070CCE
!!
!Jokers:
+Player 1 Controller
$0023EC82 0000[Joker:PS2]
!!
!Misc Codes:
+Gain 1000 Points Per Break
%Credit: Skiller
$2010DE30 34842710
+Always Give Stones
%Credit: Skiller
$2011A1B4 AC440000
$2011A138 AC460000
!!
";

    const CD: &str = "[--SectionStart:Others--]

[Infinite Ammo]
// Description: Never reload
// Author: Tyler
2034A5B0 24020063

[Moon Jump]
D03A5CC2 0000BFFF
2034A5B4 3C024000
";

    #[test]
    fn reads_cmp_files() {
        let doc = parse_archive(CMP);
        assert_eq!(doc.format, Format::Cmp);
        let f = header_fields(&doc);
        assert_eq!(f["gameid"], "SLUS_216.93");
        assert_eq!(f["name"], "7 Wonders Ancient World");
        let folders: Vec<(&str, usize)> = doc
            .folders
            .iter()
            .map(|f| (f.name.as_str(), f.cheats.len()))
            .collect();
        assert_eq!(folders, [("Masters", 1), ("Jokers", 1), ("Misc Codes", 2)]);
        assert_eq!(
            doc.folders[2].cheats[1],
            ArchiveCheat {
                name: "Always Give Stones".into(),
                credits: vec!["Skiller".into()],
                notes: vec![],
                codes: vec!["2011A1B4 AC440000".into(), "2011A138 AC460000".into()],
            }
        );
        assert_eq!(doc.folders[1].cheats[0].codes, ["0023EC82 0000[Joker:PS2]"]);
    }

    #[test]
    fn writes_cmp_files_back_as_they_were() {
        assert_eq!(serialize_archive(&parse_archive(CMP)), CMP);
    }

    #[test]
    fn reads_and_writes_code_designer_files() {
        let doc = parse_archive(CD);
        assert_eq!(doc.format, Format::Cd);
        assert_eq!(doc.folders[0].name, "Others");
        assert_eq!(
            doc.folders[0].cheats[0],
            ArchiveCheat {
                name: "Infinite Ammo".into(),
                credits: vec!["Tyler".into()],
                notes: vec!["Never reload".into()],
                codes: vec!["2034A5B0 24020063".into()],
            }
        );
        assert_eq!(serialize_archive(&doc), CD);
    }

    #[test]
    fn reads_plain_text_as_names_and_codes() {
        let doc = parse_archive(
            "Max Money\n2034A5B0 05F5E0FF\n\nAll Weapons\n2034A5C0 FFFFFFFF\n2034A5C4 FFFFFFFF\n",
        );
        assert_eq!(detect_format("Max Money\n2034A5B0 05F5E0FF"), Format::Plain);
        let got: Vec<(&str, usize)> = doc.folders[0]
            .cheats
            .iter()
            .map(|c| (c.name.as_str(), c.codes.len()))
            .collect();
        assert_eq!(got, [("Max Money", 1), ("All Weapons", 2)]);
    }

    #[test]
    fn names_files_by_title_and_serial() {
        assert_eq!(
            describe_file("007 Agent Under Fire (NTSC-U) - SLUS_202.65.CMP.txt"),
            (
                "007 Agent Under Fire (NTSC-U)".into(),
                Some("SLUS_202.65".into())
            )
        );
        assert_eq!(
            describe_file("007_ Nightfire.CMP.txt"),
            ("007  Nightfire".into(), None)
        );
        assert_eq!(
            serial_in("Game - slus_216.93.txt").as_deref(),
            Some("SLUS-21693")
        );
        assert_eq!(serial_in("SCUS-97275").as_deref(), Some("SCUS-97275"));
        assert_eq!(serial_in("no serial here"), None);
    }
}
