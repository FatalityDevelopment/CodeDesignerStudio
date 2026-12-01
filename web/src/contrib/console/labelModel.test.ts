import { describe, expect, it } from 'vitest';
import { childAddress, displayName, formatLive, parseLabelSet, parsePath, resolvePaths, serializeLabelSet, type LabelEntry, type ReadMany } from './labelModel';

/** A set as Code Designer writes one (from SOCOM II's, trimmed). */
const CODE_DESIGNER_SET = `﻿{
  "setName": "SOCOM2_r0004",
  "gameId": "SCUS-97275",
  "isBuiltIn": false,
  "isSystem": false,
  "entries": [
    { "address": "0x001A2110", "name": "GsVsyncWait", "comment": "Polls GS_CSR", "type": "Function" },
    { "address": "0x0044D648", "name": "PlayerPtr", "dynamic": true, "type": "Pointer" },
    { "address": "0x0044D648:+0x0014", "parentAddress": "0x0044D648", "offset": 20, "name": "Name", "dynamic": true, "type": "Pointer" },
    { "address": "0x0044D648:+0x0014:+0x0000", "parentAddress": "0x0044D648:+0x0014", "offset": 0, "name": "Text", "type": "String" },
    { "address": "zz", "name": "broken" },
    { "address": "0x00100000", "name": "odd", "type": "NotAType" }
  ]
}`;

/** Little-endian words at addresses, as memory a ReadMany sees. */
function memory(words: Record<number, number>): ReadMany {
  return async (addresses, length) => addresses.map(a => {
    if (!(a in words)) { return null; }
    const out = new Uint8Array(length);
    new DataView(out.buffer).setUint32(0, words[a], true);
    return out;
  });
}

describe('label model', () => {
  it('reads Code Designer sets, skipping entries that are not labels, and writes them back its way', () => {
    const set = parseLabelSet(CODE_DESIGNER_SET, 'fallback');
    expect(set.setName).toBe('SOCOM2_r0004');
    expect(set.gameId).toBe('SCUS-97275');
    expect(set.entries.map(e => e.name)).toEqual(['GsVsyncWait', 'PlayerPtr', 'Name', 'Text', 'odd']);
    expect(set.entries[4].type).toBeUndefined();
    const text = serializeLabelSet(set);
    expect(text).toContain('    {\n      "address": "0x0044D648:+0x0014",\n      "parentAddress": "0x0044D648",\n      "offset": 20,\n      "name": "Name",\n      "dynamic": true,\n      "type": "Pointer"\n    }');
    expect(text).not.toContain('"type": "Address"');
    const byAddress = [...set.entries].sort((a, b) => a.address.localeCompare(b.address));
    expect(parseLabelSet(text, 'x')).toEqual({ ...set, entries: byAddress });
  });

  it('parse member paths and make child addresses', () => {
    expect(parsePath('0x0044D648:+0x0014:+0x0000')).toEqual({ root: 0x44d648, offsets: [0x14, 0] });
    expect(parsePath('0x0044D648')).toEqual({ root: 0x44d648, offsets: [] });
    expect(parsePath('nope')).toBeNull();
    expect(childAddress('0x0044D648', 20)).toBe('0x0044D648:+0x0014');
  });

  it('resolve paths a depth at a time, stopping at null pointers', async () => {
    let reads = 0;
    const mem = memory({ 0x44d648: 0x00a00000, 0x00a00014: 0x00b00000, 0x500000: 0 });
    const counted: ReadMany = (a, n) => { reads++; return mem(a, n); };
    const got = await resolvePaths(['0x0044D648', '0x0044D648:+0x0014', '0x0044D648:+0x0014:+0x0008', '0x00500000:+0x0004', '0x00600000:+0x0004'], counted);
    expect(got.get('0x0044D648')).toBe(0x44d648);
    expect(got.get('0x0044D648:+0x0014')).toBe(0xa00014);
    expect(got.get('0x0044D648:+0x0014:+0x0008')).toBe(0xb00008);
    expect(got.get('0x00500000:+0x0004')).toBeNull();
    expect(got.get('0x00600000:+0x0004')).toBeNull();
    expect(reads).toBe(2);
  });

  it('format live values as Code Designer does', () => {
    const bytes = (v: number, float = false) => { const b = new Uint8Array(8); const d = new DataView(b.buffer); if (float) { d.setFloat32(0, v, true); } else { d.setUint32(0, v, true); } return b; };
    expect(formatLive(bytes(0x1e7000), { type: 'Pointer' })).toBe('0x001E7000');
    expect(formatLive(bytes(1.5, true), { type: 'Float' })).toBe('1.500000');
    expect(formatLive(bytes(0xffffffff), { type: 'Value' })).toBe('4294967295');
    expect(formatLive(bytes(0xffffffff), { type: 'Value', valueType: 's32' })).toBe('-1');
    expect(formatLive(new TextEncoder().encode('Specter\0junk'), { type: 'String' })).toBe('Specter');
    expect(formatLive(bytes(7), {})).toBe('0x00000007');
  });

  it('name functions and members as the listing shows them', () => {
    const parent: LabelEntry = { address: '0x0044D648', name: 'Player', type: 'Pointer' };
    const member: LabelEntry = { address: '0x0044D648:+0x0014', parentAddress: '0x0044D648', offset: 20, name: 'health' };
    const parents = new Map([[parent.address, parent]]);
    expect(displayName({ address: '0x001A2110', name: 'GsVsyncWait', type: 'Function' }, parents)).toBe('FNC_GsVsyncWait');
    expect(displayName({ address: '0x001A2110', name: 'FNC_Main', type: 'Function' }, parents)).toBe('FNC_Main');
    expect(displayName(member, parents)).toBe('Player.health');
  });
});
