# PS2 knowledge

`hardware.json` is the PS2's device register map: every register in the EE's
and the IOP's hardware blocks, with its width, access and bitfields, as
Describe regions for the `ee` and `iop` spaces. Studio adds these registers
where an emulator's Describe lists none (PX86's PS2 core, for one); an
emulator that describes its own registers, like Ps2Emulator, keeps its own.

It is generated from Ps2Emulator's map (`crates/analysis/src/hardware.rs`);
do not edit it by hand. To rebuild it, from a Ps2Emulator checkout:

```sh
cargo run --release -p ps2 -- hardware-map ../CodeDesignerStudio/packs/ps2/knowledge/hardware.json
```
