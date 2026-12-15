//! Device register maps from packs (`web/src/contrib/console/hardwareMap.ts`): a pack's `contributes.hardwareMaps`
//! names JSON files (`ps2 hardware-map` writes the PS2's) that list each space's hardware blocks as Describe
//! regions. They fill in what an emulator's Describe leaves out: a block is added only where the emulator listed no
//! register of its own, so an emulator that describes its registers keeps them.
//!
//! The registers (the emulator's and the maps') are also a label set in the hardware layer, so Disassembly names
//! I/O addresses (`IME`, `D2_CHCR`) where nothing higher names them.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use gpui_kit::App;
use serde_json::Value;

use super::{
    cdp::pb,
    labels::{self, Kind, Label, Layer},
};

/// The label set the registers go in.
const LABEL_SET: &str = "hardware";

/// One pack's map: each space's blocks.
#[derive(Clone, Debug, Default)]
pub struct HardwareMap {
    pub system: String,
    /// Where it came from ("Nintendo DS pack"), said in each block's description.
    pub from: String,
    pub spaces: HashMap<String, Vec<pb::Region>>,
}

fn text(v: &Value, k: &str) -> String {
    v[k].as_str().unwrap_or_default().to_owned()
}

fn bitfield(v: &Value) -> pb::Bitfield {
    pb::Bitfield {
        name: text(v, "name"),
        lsb: v["lsb"].as_u64().unwrap_or(0) as u32,
        width: v["width"].as_u64().unwrap_or(1) as u32,
        description: text(v, "description"),
        values: v["values"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, name)| Some((k.parse().ok()?, name.as_str()?.to_owned())))
            .collect(),
    }
}

fn io_register(v: &Value) -> pb::IoRegister {
    pb::IoRegister {
        name: text(v, "name"),
        address: v["address"].as_u64().unwrap_or(0),
        bits: v["bits"].as_u64().unwrap_or(32) as u32,
        access: pb::IoAccess::from_str_name(v["access"].as_str().unwrap_or_default())
            .unwrap_or(pb::IoAccess::Unspecified) as i32,
        reset_value: v["reset_value"].as_u64(),
        description: text(v, "description"),
        fields: v["fields"]
            .as_array()
            .into_iter()
            .flatten()
            .map(bitfield)
            .collect(),
    }
}

fn region(v: &Value) -> pb::Region {
    pb::Region {
        id: text(v, "id"),
        name: text(v, "name"),
        start: v["start"].as_u64().unwrap_or(0),
        length: v["length"].as_u64().unwrap_or(0),
        kind: pb::RegionKind::from_str_name(v["kind"].as_str().unwrap_or_default())
            .unwrap_or(pb::RegionKind::Io) as i32,
        description: text(v, "description"),
        mirror_of: None,
        view: text(v, "view"),
        children: v["children"]
            .as_array()
            .into_iter()
            .flatten()
            .map(region)
            .collect(),
        io_registers: v["io_registers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(io_register)
            .collect(),
    }
}

/// A map file's text, as a map `from` a pack.
pub fn parse(source: &str, from: &str) -> Result<HardwareMap, String> {
    let v: Value = serde_json::from_str(source).map_err(|e| e.to_string())?;
    if v["format"].as_u64() != Some(1) || !v["spaces"].is_object() {
        return Err(format!(
            "format {} is not one this workbench reads",
            v["format"]
        ));
    }
    Ok(HardwareMap {
        system: text(&v, "system"),
        from: from.to_owned(),
        spaces: v["spaces"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(space, blocks)| {
                let list = blocks.as_array().into_iter().flatten().map(region);
                (space.clone(), list.collect())
            })
            .collect(),
    })
}

/// Map files read so far, by path (None: it did not load, and was said once).
static LOADED: Mutex<Option<HashMap<PathBuf, Option<Arc<HardwareMap>>>>> = Mutex::new(None);

/// The maps of the enabled packs for a console ("nds"), read the first time they are asked for.
pub fn maps_for(cx: &mut App, system: &str) -> Vec<Arc<HardwareMap>> {
    let mut out = Vec::new();
    for pack in crate::contrib::packs::active(cx)
        .into_iter()
        .filter(|p| p.console_id == system)
    {
        let files = pack.manifest["contributes"]["hardwareMaps"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        for file in files.iter().filter_map(|h| h["file"].as_str()) {
            let path = pack.dir.join(file);
            let from = format!("{} pack", pack.name);
            let cached = LOADED
                .lock()
                .unwrap()
                .get_or_insert_with(HashMap::new)
                .get(&path)
                .cloned();
            let map = match cached {
                Some(map) => map,
                None => {
                    let read = crate::contrib::packs::read_file(&pack, file)
                        .ok_or_else(|| "it cannot be read".to_owned())
                        .and_then(|bytes| parse(&String::from_utf8_lossy(&bytes), &from));
                    let map = match read {
                        Ok(map) => Some(Arc::new(map)),
                        Err(e) => {
                            crate::platform::output::log(
                                cx,
                                format!("{from}: the register map {file} did not load ({e})"),
                            );
                            None
                        }
                    };
                    LOADED
                        .lock()
                        .unwrap()
                        .get_or_insert_with(HashMap::new)
                        .insert(path, map.clone());
                    map
                }
            };
            out.extend(map);
        }
    }
    out
}

fn overlaps(a: &pb::Region, b: &pb::Region) -> bool {
    a.start < b.start + b.length && b.start < a.start + a.length
}

fn covers(outer: &pb::Region, inner: &pb::Region) -> bool {
    outer.start <= inner.start && inner.start + inner.length <= outer.start + outer.length
}

/// Whether a region (or one inside it) already lists a register in the block's range.
fn describes(region: &pb::Region, block: &pb::Region) -> bool {
    region
        .io_registers
        .iter()
        .any(|r| r.address >= block.start && r.address < block.start + block.length)
        || region
            .children
            .iter()
            .any(|c| overlaps(c, block) && describes(c, block))
}

/// Regions with a block added where the emulator described nothing for it: inside the innermost region holding it.
fn add_block(mut regions: Vec<pb::Region>, block: pb::Region) -> Vec<pb::Region> {
    if regions
        .iter()
        .any(|r| overlaps(r, &block) && describes(r, &block))
    {
        return regions;
    }
    if let Some(same) = regions
        .iter_mut()
        .find(|r| r.start == block.start && r.length == block.length && r.children.is_empty())
    {
        if same.description.is_empty() {
            same.description = block.description;
        }
        same.io_registers = block.io_registers;
        return regions;
    }
    if let Some(parent) = regions.iter_mut().find(|r| covers(r, &block)) {
        parent.children = add_block(std::mem::take(&mut parent.children), block);
        return regions;
    }
    regions.push(block);
    regions.sort_by_key(|r| r.start);
    regions
}

/// A description with the maps' registers added where the emulator listed none.
pub fn with_hardware_maps(
    mut d: pb::TargetDescription,
    maps: &[Arc<HardwareMap>],
) -> pb::TargetDescription {
    let system = d.system.as_ref().map(|s| s.id.clone()).unwrap_or_default();
    let mine: Vec<&HardwareMap> = maps
        .iter()
        .filter(|m| m.system == system)
        .map(|m| &**m)
        .collect();
    for space in &mut d.spaces {
        for map in &mine {
            for block in map.spaces.get(&space.id).into_iter().flatten() {
                let mut block = block.clone();
                if !map.from.is_empty() {
                    block.description = format!("{} (from the {})", block.description, map.from);
                }
                space.regions = add_block(std::mem::take(&mut space.regions), block);
            }
        }
    }
    d
}

/// A register's width in bytes (at least one).
fn register_bytes(register: &pb::IoRegister) -> u64 {
    u64::from(register.bits.div_ceil(8)).max(1)
}

/// Every register the description lists, as labels in its space.
pub fn register_labels(d: &pb::TargetDescription) -> Vec<Label> {
    fn walk(space: &str, regions: &[pb::Region], out: &mut Vec<Label>) {
        for region in regions {
            out.extend(region.io_registers.iter().map(|r| Label {
                space: space.to_owned(),
                address: r.address,
                name: r.name.clone(),
                kind: Kind::Data,
                size: Some(register_bytes(r)),
                detail: if r.description.is_empty() {
                    region.name.clone()
                } else {
                    format!("{}: {}", region.name, r.description)
                },
            }));
            walk(space, &region.children, out);
        }
    }
    let mut out = Vec::new();
    for space in &d.spaces {
        walk(&space.id, &space.regions, &mut out);
    }
    out
}

/// What the target describes with the packs' registers added, and those registers named in the hardware layer.
pub fn apply(d: pb::TargetDescription, cx: &mut App) -> pb::TargetDescription {
    let system = d.system.as_ref().map(|s| s.id.clone()).unwrap_or_default();
    let maps = maps_for(cx, &system);
    let d = with_hardware_maps(d, &maps);
    let names = register_labels(&d);
    labels::update(cx, |l| {
        l.set(LABEL_SET, Layer::Hardware, "Hardware registers", names)
    });
    d
}

#[cfg(test)]
mod tests {
    use super::*;

    fn register(name: &str, address: u64, bits: u32) -> pb::IoRegister {
        pb::IoRegister {
            name: name.into(),
            address,
            bits,
            ..Default::default()
        }
    }

    fn region(id: &str, start: u64, length: u64, io: Vec<pb::IoRegister>) -> pb::Region {
        pb::Region {
            id: id.into(),
            name: id.into(),
            start,
            length,
            kind: pb::RegionKind::Io as i32,
            io_registers: io,
            ..Default::default()
        }
    }

    fn target(system: &str, spaces: &[(&str, Vec<pb::Region>)]) -> pb::TargetDescription {
        pb::TargetDescription {
            system: Some(pb::System {
                id: system.into(),
                ..Default::default()
            }),
            spaces: spaces
                .iter()
                .map(|(id, regions)| pb::MemorySpace {
                    id: (*id).into(),
                    kind: pb::SpaceKind::CpuBus as i32,
                    size: 1 << 32,
                    regions: regions.clone(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    fn map(blocks: Vec<pb::Region>) -> Arc<HardwareMap> {
        Arc::new(HardwareMap {
            system: "ps2".into(),
            from: "PS2 pack".into(),
            spaces: HashMap::from([("ee".to_owned(), blocks)]),
        })
    }

    fn at(regions: &[pb::Region], address: u64) -> Option<String> {
        super::super::memory::register_at(regions, address).map(|(r, _)| r.name.clone())
    }

    #[test]
    fn adds_blocks_inside_the_region_holding_them() {
        let gif = region(
            "dma-gif",
            0x1000_a000,
            0x1000,
            vec![register("D2_CHCR", 0x1000_a000, 32)],
        );
        let d = target(
            "ps2",
            &[("ee", vec![region("ee-io", 0x1000_0000, 0x1_0000, vec![])])],
        );
        let d = with_hardware_maps(d, &[map(vec![gif.clone()])]);
        let io = &d.spaces[0].regions[0];
        assert_eq!(io.children.len(), 1);
        assert_eq!(io.children[0].description, " (from the PS2 pack)");
        assert_eq!(
            at(&d.spaces[0].regions, 0x1000_a002).as_deref(),
            Some("D2_CHCR")
        );

        // An emulator's own registers stay.
        let own = target(
            "ps2",
            &[(
                "ee",
                vec![region(
                    "gif",
                    0x1000_a000,
                    0x1000,
                    vec![register("MINE", 0x1000_a000, 32)],
                )],
            )],
        );
        let d = with_hardware_maps(own, &[map(vec![gif.clone()])]);
        assert_eq!(
            at(&d.spaces[0].regions, 0x1000_a000).as_deref(),
            Some("MINE")
        );

        // A region of the block's own size takes its registers; a block outside every region is added beside them.
        let d = target(
            "ps2",
            &[("ee", vec![region("gif", 0x1000_a000, 0x1000, vec![])])],
        );
        let gs = region(
            "gs",
            0x1200_0000,
            0x2000,
            vec![register("GS_CSR", 0x1200_1000, 64)],
        );
        let d = with_hardware_maps(d, &[map(vec![gif.clone(), gs])]);
        assert_eq!(d.spaces[0].regions.len(), 2);
        assert_eq!(d.spaces[0].regions[0].io_registers[0].name, "D2_CHCR");
        assert_eq!(
            at(&d.spaces[0].regions, 0x1200_1007).as_deref(),
            Some("GS_CSR")
        );

        // Other consoles are left alone.
        let d = with_hardware_maps(target("n64", &[("ee", vec![])]), &[map(vec![gif])]);
        assert!(d.spaces[0].regions.is_empty());
    }

    fn pack_map(console: &str) -> HardwareMap {
        let pack = crate::contrib::packs::for_console(console).expect("the pack");
        let file = pack.manifest["contributes"]["hardwareMaps"][0]["file"]
            .as_str()
            .expect("a hardware map")
            .to_owned();
        let bytes = crate::contrib::packs::read_file(&pack, &file).expect("the map file");
        parse(&String::from_utf8_lossy(&bytes), &pack.name).expect("the map parses")
    }

    #[test]
    fn reads_the_ps2_and_ds_pack_maps() {
        let ps2 = Arc::new(pack_map("ps2"));
        let d = target(
            "ps2",
            &[("ee", vec![region("ee-io", 0x1000_0000, 0x1_0000, vec![])])],
        );
        let d = with_hardware_maps(d, std::slice::from_ref(&ps2));
        assert_eq!(
            at(&d.spaces[0].regions, 0x1000_a000).as_deref(),
            Some("D2_CHCR")
        );
        let iop = ps2.spaces["iop"].iter().flat_map(|b| &b.io_registers);
        assert_eq!(
            iop.clone().find(|r| r.name == "I_STAT").map(|r| r.address),
            Some(0x1f80_1070)
        );

        let nds = Arc::new(pack_map("nds"));
        assert_eq!(nds.system, "nds");
        let io = || vec![region("io", 0x0400_0000, 0x0100_0000, vec![])];
        let d = with_hardware_maps(target("nds", &[("arm9", io()), ("arm7", io())]), &[nds]);
        let (arm9, arm7) = (&d.spaces[0].regions, &d.spaces[1].regions);
        for (address, name) in [
            (0x0400_0000, "DISPCNT"),
            (0x0400_0130, "KEYINPUT"),
            (0x0400_0208, "IME"),
            (0x0400_0240, "VRAMCNT_A"),
            (0x0400_0247, "WRAMCNT"),
            (0x0400_02A0, "DIV_RESULT"),
            (0x0400_0600, "GXSTAT"),
            (0x0400_1000, "DB_DISPCNT"),
            (0x0410_0000, "IPCFIFORECV"),
        ] {
            assert_eq!(
                at(arm9, address).as_deref(),
                Some(name),
                "ARM9 {address:#x}"
            );
        }
        for (address, name) in [
            (0x0400_0136, "EXTKEYIN"),
            (0x0400_0138, "RTC"),
            (0x0400_01C0, "SPICNT"),
            (0x0400_0240, "VRAMSTAT"),
            (0x0400_0304, "POWCNT2"),
            (0x0400_04F0, "SOUND15CNT"),
            (0x0400_0500, "SOUNDCNT"),
        ] {
            assert_eq!(
                at(arm7, address).as_deref(),
                Some(name),
                "ARM7 {address:#x}"
            );
        }
        let ime = super::super::memory::register_at(arm9, 0x0400_0208)
            .unwrap()
            .0;
        assert_eq!(ime.fields[0].name, "ENABLE");
        assert_eq!(ime.access, pb::IoAccess::ReadWrite as i32);
    }

    #[test]
    fn names_registers_as_labels_in_their_space() {
        let d = target(
            "nds",
            &[(
                "arm9",
                vec![pb::Region {
                    children: vec![region(
                        "ipc",
                        0x0400_0180,
                        0x10,
                        vec![register("IPCSYNC", 0x0400_0180, 32)],
                    )],
                    ..region(
                        "io",
                        0x0400_0000,
                        0x0100_0000,
                        vec![register("IME", 0x0400_0208, 32)],
                    )
                }],
            )],
        );
        let names = register_labels(&d);
        assert_eq!(names.len(), 2);
        let mut l = labels::Labels::default();
        l.set(LABEL_SET, Layer::Hardware, "Hardware registers", names);
        let (ime, offset) = l.near("arm9", 0x0400_020a, 0x100).unwrap();
        assert_eq!(labels::label_text(ime, offset), "IME+0x2");
        assert!(
            l.near("arm9", 0x0400_020c, 0x100).is_none(),
            "past the register"
        );
        assert_eq!(l.at("arm9", 0x0400_0180).unwrap().label.name, "IPCSYNC");
    }
}
