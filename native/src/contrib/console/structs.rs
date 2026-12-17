//! Struct Finder, the logic: a game object's layout worked out from the accesses a trace recorded while the game
//! played. Each offset the code touched becomes a field: its size (the widest access), how often it was read and
//! written, the instructions that did, the values seen, and a guess at its type (a float when the FPU loads it, a
//! pointer when every value is an address in EE RAM, a flag when it only holds 0 and 1).

/// One recorded access, relative to the object's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub offset: u32,
    pub length: u32,
    pub write: bool,
    pub pc: u32,
    pub value: u64,
    /// The instruction was an FPU load or store (lwc1, swc1).
    pub float: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Flag,
    U8,
    U16,
    U32,
    U64,
    U128,
    Float,
    Pointer,
}

impl Type {
    pub fn c_name(self) -> &'static str {
        match self {
            Type::Flag | Type::U8 => "u8",
            Type::U16 => "u16",
            Type::U32 => "u32",
            Type::U64 => "u64",
            Type::U128 => "u128",
            Type::Float => "float",
            Type::Pointer => "void*",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Type::Flag => "flag",
            Type::Float => "float",
            Type::Pointer => "pointer",
            other => other.c_name(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub offset: u32,
    pub size: u32,
    pub reads: u64,
    pub writes: u64,
    /// The instructions that touched it, most frequent first (at most 8).
    pub pcs: Vec<u32>,
    /// Distinct values seen (at most 8 kept), and how many there were.
    pub values: Vec<u64>,
    pub distinct: usize,
    pub kind: Type,
}

/// The first word of an FPU load or store: lwc1 (0x31) or swc1 (0x39).
pub fn is_float_op(word: u32) -> bool {
    matches!(word >> 26, 0x31 | 0x39)
}

fn looks_like_pointer(v: u64) -> bool {
    let v = v as u32;
    v.is_multiple_of(4) && (0x0010_0000..0x0200_0000).contains(&(v & 0x8fff_ffff))
}

/// The fields the accesses show, by offset. Accesses inside a wider field (a byte of a word) join it.
pub fn fields(accesses: &[Access]) -> Vec<Field> {
    let mut sorted: Vec<&Access> = accesses.iter().collect();
    sorted.sort_by_key(|a| (a.offset, std::cmp::Reverse(a.length)));
    // Each field, with how often each instruction touched it, and whether the FPU did.
    type Building = (Field, Vec<(u32, u64)>, bool);
    let mut out: Vec<Building> = Vec::new();
    for a in sorted {
        let joins = out
            .last()
            .is_some_and(|(f, _, _)| a.offset < f.offset + f.size);
        if !joins {
            out.push((
                Field {
                    offset: a.offset,
                    size: a.length.max(1),
                    reads: 0,
                    writes: 0,
                    pcs: Vec::new(),
                    values: Vec::new(),
                    distinct: 0,
                    kind: Type::U8,
                },
                Vec::new(),
                false,
            ));
        }
        let (f, pcs, float) = out.last_mut().expect("a field");
        f.size = f.size.max(a.offset + a.length - f.offset);
        if a.write {
            f.writes += 1;
        } else {
            f.reads += 1;
        }
        *float |= a.float;
        match pcs.iter_mut().find(|(pc, _)| *pc == a.pc) {
            Some((_, n)) => *n += 1,
            None => pcs.push((a.pc, 1)),
        }
        if a.offset == f.offset && !f.values.contains(&a.value) {
            f.distinct += 1;
            if f.values.len() < 8 {
                f.values.push(a.value);
            }
        }
    }
    out.into_iter()
        .map(|(mut f, mut pcs, float)| {
            pcs.sort_by_key(|(pc, n)| (std::cmp::Reverse(*n), *pc));
            f.pcs = pcs.into_iter().take(8).map(|(pc, _)| pc).collect();
            f.kind = match f.size {
                4 if float => Type::Float,
                4 if !f.values.is_empty() && f.values.iter().all(|v| looks_like_pointer(*v)) => {
                    Type::Pointer
                }
                1 if !f.values.is_empty() && f.values.iter().all(|v| *v <= 1) => Type::Flag,
                1 => Type::U8,
                2 => Type::U16,
                3 | 4 => Type::U32,
                5..=8 => Type::U64,
                _ => Type::U128,
            };
            f
        })
        .collect()
}

/// A value as the field's type shows it.
pub fn value_text(kind: Type, v: u64) -> String {
    match kind {
        Type::Float => {
            let f = f32::from_bits(v as u32);
            if f.is_finite() && f.abs() < 1e7 {
                format!("{f}")
            } else {
                format!("{:08X}", v as u32)
            }
        }
        Type::Pointer => format!("{:08X}", v as u32),
        Type::Flag | Type::U8 | Type::U16 => format!("{v}"),
        Type::U32 => {
            if v < 100_000 {
                format!("{v}")
            } else {
                format!("{:08X}", v as u32)
            }
        }
        _ => format!("{v:X}"),
    }
}

/// The layout as a C struct, the gaps as padding, ending at `size`.
pub fn c_struct(name: &str, base: u32, size: u32, fields: &[Field]) -> String {
    let mut lines = vec![
        format!("// At {base:08X}: fields the game touched while it was traced."),
        format!("struct {name} {{"),
    ];
    let mut at = 0;
    for f in fields {
        if f.offset >= size {
            break;
        }
        if f.offset > at {
            lines.push(format!("    u8 pad_{at:X}[0x{:X}];", f.offset - at));
        }
        let decl = match (f.kind, f.size) {
            (Type::Float | Type::Pointer | Type::Flag | Type::U8 | Type::U16 | Type::U32, _)
            | (Type::U64, 8)
            | (Type::U128, 16) => format!("{} field_{:X};", f.kind.c_name(), f.offset),
            (_, n) => format!("u8 field_{:X}[0x{n:X}];", f.offset),
        };
        let used = format!(
            "// {}{}",
            if f.reads > 0 {
                format!("{} reads", f.reads)
            } else {
                String::new()
            },
            if f.writes > 0 {
                format!("{}{} writes", if f.reads > 0 { ", " } else { "" }, f.writes)
            } else {
                String::new()
            }
        );
        lines.push(format!("    {decl:<28} {used}  +0x{:X}", f.offset));
        at = f.offset + f.size;
    }
    if size > at {
        lines.push(format!("    u8 pad_{at:X}[0x{:X}];", size - at));
    }
    lines.push("};".into());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn access(offset: u32, length: u32, write: bool, pc: u32, value: u64) -> Access {
        Access {
            offset,
            length,
            write,
            pc,
            value,
            float: false,
        }
    }

    #[test]
    fn works_out_fields_from_accesses() {
        let mut accesses = vec![
            access(0, 4, false, 0x100, 0x0012_3450),
            access(0, 4, false, 0x104, 0x0013_0000),
            access(8, 4, true, 0x200, 0x3f80_0000),
            access(8, 4, false, 0x204, 0x4000_0000),
            access(0x10, 1, true, 0x300, 1),
            access(0x10, 1, true, 0x300, 0),
            access(0x14, 4, true, 0x400, 999),
            access(0x16, 2, false, 0x404, 0),
            access(0x20, 2, false, 0x500, 7),
        ];
        accesses[2].float = true;
        let f = fields(&accesses);
        let summary: Vec<(u32, u32, Type)> = f.iter().map(|f| (f.offset, f.size, f.kind)).collect();
        assert_eq!(
            summary,
            vec![
                (0, 4, Type::Pointer),
                (8, 4, Type::Float),
                (0x10, 1, Type::Flag),
                (0x14, 4, Type::U32),
                (0x20, 2, Type::U16),
            ]
        );
        assert_eq!(f[2].writes, 2);
        assert_eq!(f[2].pcs, vec![0x300]);
        assert_eq!(f[3].reads, 1);
        assert_eq!(f[3].distinct, 1);
        assert_eq!(value_text(Type::Float, 0x3f80_0000), "1");
        assert!(is_float_op(0xc4a0_0010));
        assert!(!is_float_op(0x8ca2_0010));
        let c = c_struct("Player", 0x0040_0000, 0x24, &f);
        assert!(c.starts_with("// At 00400000"));
        assert!(c.contains("    void* field_0;"));
        assert!(c.contains("    u8 pad_4[0x4];"));
        assert!(c.contains("    float field_8;"));
        assert!(c.contains("    u8 pad_22[0x2];"));
        assert!(c.ends_with("};"));
    }
}
