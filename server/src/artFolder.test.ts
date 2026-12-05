import { test } from 'node:test';
import assert from 'node:assert/strict';
import { indexArt, matchArt, nameKey } from './artFolder.ts';

// Named as in a real folder of DS covers: No-Intro names with the punctuation written as dashes.
const art = indexArt([
  'Mario-Kart-DS--USA---En-Fr-De-Es-It-.jpg',
  'Mario-Kart-DS--Europe---En-Fr-De-Es-It-.jpg',
  'Mario-Kart-DS--Japan-.jpg',
  'New-Super-Mario-Bros.--USA-.jpg',
  'Pokemon---Diamond-Version--USA---Rev-5-.jpg',
  'Pokemon-Dash--USA-.jpg',
  'Legend-of-Zelda--The---Phantom-Hourglass--USA---En-Fr-Es-.jpg',
  '12-Family-Games--Europe---b-.jpg',
  '12-Family-Games--Europe-.JPG',
  'Mama-s-Combo-Pack---Volume-1-.jpg',
  'AXYZ.png',
  'notes.txt',
  'Thumbs.db',
]);

test('names are keyed by title and region, dashed or not', () => {
  assert.deepEqual(nameKey('Mario-Kart-DS--USA---En-Fr-De-Es-It-.jpg'), { key: 'mariokartds', region: 'usa' });
  assert.deepEqual(nameKey('Mario Kart DS (USA) (En,Fr,De,Es,It).nds'), { key: 'mariokartds', region: 'usa' });
  assert.deepEqual(nameKey('Legend of Zelda, The - Phantom Hourglass (Europe).nds'), { key: 'legendofzeldathephantomhourglass', region: 'europe' });
  assert.deepEqual(nameKey('Mama-s-Combo-Pack---Volume-1-.jpg'), { key: 'mamascombopackvolume1', region: '' });
  assert.deepEqual(nameKey('Pokémon - Diamond Version (USA) (Rev 5).nds'), { key: 'pokemondiamondversion', region: 'usa' });
});

test('only images are indexed', () => {
  assert.equal(art.length, 11);
});

test('a game is found by its file name, in the region its file names', () => {
  assert.equal(matchArt(art, { file: 'D:\\roms\\New Super Mario Bros. (USA).nds', serial: 'A2DE', title: 'NEW MARIO' }), 'New-Super-Mario-Bros.--USA-.jpg');
  assert.equal(matchArt(art, { file: '/roms/Pokemon - Diamond Version (USA) (Rev 5).nds' }), 'Pokemon---Diamond-Version--USA---Rev-5-.jpg');
  assert.equal(matchArt(art, { file: 'Mario Kart DS (Japan).nds', serial: 'AMCE' }), 'Mario-Kart-DS--Japan-.jpg');
  assert.equal(matchArt(art, { file: 'Mario Kart DS (Korea).nds', serial: 'AMCP' }), 'Mario-Kart-DS--Europe---En-Fr-De-Es-It-.jpg',
    'without the file\'s region, the one its game code says');
});

test('a game is found by a cartridge header\'s title, in the region of its game code', () => {
  assert.equal(matchArt(art, { serial: 'AMCE', title: 'MARIOKART DS' }), 'Mario-Kart-DS--USA---En-Fr-De-Es-It-.jpg');
  assert.equal(matchArt(art, { serial: 'AMCP', title: 'MARIOKART DS' }), 'Mario-Kart-DS--Europe---En-Fr-De-Es-It-.jpg');
  assert.equal(matchArt(art, { serial: 'AMCJ', title: 'MARIOKART DS' }), 'Mario-Kart-DS--Japan-.jpg');
  assert.equal(matchArt(art, { title: 'Legend of Zelda, The - Phantom Hourglass' }), 'Legend-of-Zelda--The---Phantom-Hourglass--USA---En-Fr-Es-.jpg');
});

test('a title cut short matches only the one game it starts', () => {
  assert.equal(matchArt(art, { title: 'NEW SUPER MAR' }), 'New-Super-Mario-Bros.--USA-.jpg');
  assert.equal(matchArt(art, { title: 'POKEMON D' }), undefined, 'Diamond or Dash');
  assert.equal(matchArt(art, { title: 'NEW' }), undefined, 'too short to say');
});

test('a game is found by serial, and the plainest of a region\'s names is taken', () => {
  assert.equal(matchArt(art, { serial: 'AXYZ' }), 'AXYZ.png');
  assert.equal(matchArt(art, { title: '12 Family Games' }), '12-Family-Games--Europe-.JPG');
});

test('a game the folder has nothing for has no cover', () => {
  assert.equal(matchArt(art, { serial: 'XXXX', title: 'NO SUCH GAME', file: 'No Such Game (USA).nds' }), undefined);
  assert.equal(matchArt(art, {}), undefined);
});
