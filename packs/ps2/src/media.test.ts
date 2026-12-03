import { describe, expect, it } from 'vitest';
import { ImageCard } from './cardSource';
import { cardListing, cardRead } from './media';
import { MemoryCard, readPsu } from './memcard';
import { saveFromFiles } from './saveFormats';

const bytes = (n: number, seed: number) => Uint8Array.from({ length: n }, (_, i) => (i * 7 + seed) & 0xff);

async function cardWithASave() {
  const writes: Uint8Array[] = [];
  const card = new ImageCard(new MemoryCard(MemoryCard.format()), 'C:/cards/test.ps2', { write: async (_p: string, b: Uint8Array) => { writes.push(b); } });
  await card.importSave(saveFromFiles('BASCUS-97275SOCOMII', [{ name: 'SOCOMII', data: bytes(3000, 1) }, { name: 'notes.txt', data: new TextEncoder().encode('hi') }]));
  return { card, writes };
}

describe('the PS2 media browsers for the AI', () => {
  it('list a card\'s saves, then one save\'s files', async () => {
    const { card, writes } = await cardWithASave();
    expect(writes.length).toBe(1);
    const top = cardListing(card, 'test.ps2', []);
    expect(top.entries.map(e => [e.name, e.kind])).toEqual([['BASCUS-97275SOCOMII', 'save']]);
    expect(top.notes?.[0]).toBe('card image');
    expect(top.notes?.[1]).toMatch(/KB free of \d+ KB/);
    const inside = cardListing(card, 'test.ps2', ['bascus-97275socomii']);
    expect(inside.title).toBe('test.ps2/BASCUS-97275SOCOMII');
    expect(inside.entries.map(e => [e.name, e.size])).toEqual([['SOCOMII', 3000], ['notes.txt', 2]]);
    expect(() => cardListing(card, 'test.ps2', ['NOPE'])).toThrow(/no save NOPE/);
  });

  it('read one file, or a whole save as a .psu', async () => {
    const { card } = await cardWithASave();
    const file = cardRead(card, ['BASCUS-97275SOCOMII', 'notes.txt']);
    expect([file.name, new TextDecoder().decode(file.bytes)]).toEqual(['notes.txt', 'hi']);
    const whole = cardRead(card, ['BASCUS-97275SOCOMII']);
    expect(whole.name).toBe('BASCUS-97275SOCOMII.psu');
    expect(readPsu(whole.bytes).files.map(f => f.name)).toEqual(['SOCOMII', 'notes.txt']);
    expect(() => cardRead(card, [])).toThrow(/Which save/);
  });
});
