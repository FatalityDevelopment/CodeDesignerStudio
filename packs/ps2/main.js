// Built from src/ by `npm run build:packs` in web/. Do not edit.

// ../packs/ps2/src/memcard.ts
var MAGIC = "Sony PS2 Memory Card Format ";
var PAGE = 512;
var SPARE = 16;
var ENTRY = 512;
var ALLOCATED = 2147483648;
var NEXT_MASK = 2147483647;
var FREE = 2147483647;
var END = 4294967295;
var Mode = {
  Read: 1,
  Write: 2,
  Execute: 4,
  File: 16,
  Dir: 32,
  Bit0400: 1024,
  Hidden: 8192,
  Exists: 32768
};
var DIR_MODE = Mode.Dir | Mode.Exists | Mode.Read | Mode.Write | Mode.Execute | Mode.Bit0400;
var FILE_MODE = Mode.File | Mode.Exists | Mode.Read | Mode.Write | Mode.Execute | Mode.Bit0400;
var PARENT_MODE = Mode.Dir | Mode.Exists | Mode.Write | Mode.Execute | Mode.Bit0400 | Mode.Hidden;
var MemoryCardError = class extends Error {
};
var ECC_TABLE = (() => {
  const parity = (v) => {
    let p = 0;
    for (; v; v &= v - 1) {
      p ^= 1;
    }
    return p;
  };
  const masks = [85, 51, 15, 0, 170, 204, 240];
  const table = new Uint8Array(256);
  for (let b = 0; b < 256; b++) {
    let v = parity(b) << 7;
    masks.forEach((m, i) => {
      v |= parity(b & m) << i;
    });
    table[b] = v;
  }
  return table;
})();
function ecc128(data, offset = 0) {
  let e0 = 0;
  let e1 = 0;
  let e2 = 0;
  for (let i = 0; i < 128; i++) {
    const c = ECC_TABLE[data[offset + i]];
    e0 ^= c;
    if (c & 128) {
      e1 ^= ~i;
      e2 ^= i;
    }
  }
  return [~e0 & 119, ~e1 & 127, ~e2 & 127];
}
function pageSpare(page) {
  const spare = new Uint8Array(SPARE);
  for (let i = 0; i < 4; i++) {
    spare.set(ecc128(page, i * 128), i * 3);
  }
  return spare;
}
var u16 = (b, o) => b[o] | b[o + 1] << 8;
var u32 = (b, o) => (b[o] | b[o + 1] << 8 | b[o + 2] << 16 | b[o + 3] << 24) >>> 0;
var put16 = (b, o, v) => {
  b[o] = v & 255;
  b[o + 1] = v >>> 8 & 255;
};
var put32 = (b, o, v) => {
  for (let i = 0; i < 4; i++) {
    b[o + i] = v >>> 8 * i & 255;
  }
};
function readTod(b, o) {
  const [sec, min, hour, day, month] = [b[o + 1], b[o + 2], b[o + 3], b[o + 4], b[o + 5]];
  const year = u16(b, o + 6);
  if (month < 1 || month > 12 || day < 1 || day > 31 || year < 1) {
    return /* @__PURE__ */ new Date(0);
  }
  return new Date(Date.UTC(year, month - 1, day, hour, min, sec) - 9 * 36e5);
}
function writeTod(b, o, date) {
  const jst = new Date(date.getTime() + 9 * 36e5);
  b.set([0, jst.getUTCSeconds(), jst.getUTCMinutes(), jst.getUTCHours(), jst.getUTCDate(), jst.getUTCMonth() + 1], o);
  put16(b, o + 6, jst.getUTCFullYear());
}
function parseEntry(raw, offset = 0) {
  const b = raw.subarray(offset, offset + ENTRY);
  let end = 64;
  while (end < ENTRY && b[end] !== 0) {
    end++;
  }
  return {
    mode: u16(b, 0),
    length: u32(b, 4),
    created: readTod(b, 8),
    cluster: u32(b, 16),
    parentEntry: u32(b, 20),
    modified: readTod(b, 24),
    attr: u32(b, 32),
    name: String.fromCharCode(...b.subarray(64, end))
  };
}
function packEntry(e) {
  const b = new Uint8Array(ENTRY);
  put16(b, 0, e.mode);
  put32(b, 4, e.length);
  writeTod(b, 8, e.created);
  put32(b, 16, e.cluster);
  put32(b, 20, e.parentEntry);
  writeTod(b, 24, e.modified);
  put32(b, 32, e.attr);
  const name = e.name.slice(0, 31);
  for (let i = 0; i < name.length; i++) {
    b[64 + i] = name.charCodeAt(i) & 127;
  }
  return b;
}
var exists = (e) => (e.mode & Mode.Exists) !== 0;
var isDir = (e) => exists(e) && (e.mode & Mode.Dir) !== 0;
var isFile = (e) => exists(e) && (e.mode & Mode.File) !== 0;
var same = (a, b) => a.toLowerCase() === b.toLowerCase();
var MemoryCard = class {
  image;
  pageSize;
  pagesPerCluster;
  clusterSize;
  clustersPerCard;
  hasEcc;
  rawPage;
  allocOffset;
  allocEnd;
  rootCluster;
  ifcList;
  fat;
  /** Reads a card image (kept, and changed in place by edits). */
  constructor(image) {
    if (image.length < PAGE) {
      throw new MemoryCardError("This file is too small to be a memory card.");
    }
    const sb = image.subarray(0, PAGE);
    if (String.fromCharCode(...sb.subarray(0, 28)) !== MAGIC) {
      throw new MemoryCardError(sb.every((b) => b === 255) || sb.every((b) => b === 0) ? "This memory card is not formatted yet." : 'This is not a PS2 memory card (no "Sony PS2 Memory Card Format" signature).');
    }
    this.image = image;
    this.pageSize = u16(sb, 40) || PAGE;
    this.pagesPerCluster = u16(sb, 42) || 2;
    this.clusterSize = this.pageSize * this.pagesPerCluster;
    this.clustersPerCard = u32(sb, 48);
    this.allocOffset = u32(sb, 52);
    const allocEnd = u32(sb, 56);
    this.allocEnd = allocEnd === 0 || allocEnd > 1e6 ? this.clustersPerCard : allocEnd;
    this.rootCluster = u32(sb, 60);
    this.ifcList = Array.from({ length: 32 }, (_, i) => u32(sb, 80 + i * 4));
    this.hasEcc = image.length >= this.clustersPerCard * this.pagesPerCluster * (this.pageSize + SPARE);
    this.rawPage = this.hasEcc ? this.pageSize + SPARE : this.pageSize;
    if (image.length < this.clustersPerCard * this.pagesPerCluster * this.rawPage) {
      throw new MemoryCardError("The memory card file is shorter than its superblock says.");
    }
    this.fat = this.loadFat();
  }
  /** A freshly formatted card (8 MB, with ECC unless asked otherwise), as the PS2 formats one. */
  static format(options = {}) {
    const ecc = options.ecc ?? true;
    const clusterSize = PAGE * 2;
    const clustersPerCard = (options.sizeMb ?? 8) * 1024 * 1024 / clusterSize;
    const pagesPerCard = clustersPerCard * 2;
    const perCluster = clusterSize / 4;
    const firstIfc = 8;
    const fatClusters = Math.min(perCluster, Math.ceil(clustersPerCard / perCluster));
    const allocOffset = firstIfc + 1 + fatClusters;
    const eraseBlocks = pagesPerCard / 16;
    const goodBlock1 = eraseBlocks - 1;
    const goodBlock2 = eraseBlocks - 2;
    const allocEnd = goodBlock2 * 8 - allocOffset;
    const raw = ecc ? PAGE + SPARE : PAGE;
    const image = new Uint8Array(pagesPerCard * raw).fill(255);
    const sb = new Uint8Array(PAGE);
    for (let i = 0; i < 28; i++) {
      sb[i] = MAGIC.charCodeAt(i);
    }
    for (let i = 0; i < 7; i++) {
      sb[28 + i] = "1.2.0.0".charCodeAt(i);
    }
    put16(sb, 40, PAGE);
    put16(sb, 42, 2);
    put16(sb, 44, 16);
    put16(sb, 46, 65280);
    put32(sb, 48, clustersPerCard);
    put32(sb, 52, allocOffset);
    put32(sb, 56, allocEnd);
    put32(sb, 60, 0);
    put32(sb, 64, goodBlock1);
    put32(sb, 68, goodBlock2);
    for (let i = 0; i < 32; i++) {
      put32(sb, 80 + i * 4, i === 0 ? firstIfc : END);
      put32(sb, 208 + i * 4, END);
    }
    sb[336] = 2;
    sb[337] = 43;
    const writePage = (page, data) => {
      image.set(data, page * raw);
      if (ecc) {
        image.set(pageSpare(data), page * raw + PAGE);
      }
    };
    const writeCluster = (cluster, data) => {
      writePage(cluster * 2, data.subarray(0, PAGE));
      writePage(cluster * 2 + 1, data.subarray(PAGE, clusterSize));
    };
    writePage(0, sb);
    const ifc = new Uint8Array(clusterSize).fill(255);
    for (let i = 0; i < fatClusters; i++) {
      put32(ifc, i * 4, firstIfc + 1 + i);
    }
    writeCluster(firstIfc, ifc);
    for (let c = 0; c < fatClusters; c++) {
      const data = new Uint8Array(clusterSize);
      for (let j = 0; j < perCluster; j++) {
        const entry = c * perCluster + j;
        put32(data, j * 4, entry === 0 ? END : FREE);
      }
      writeCluster(firstIfc + 1 + c, data);
    }
    const now = /* @__PURE__ */ new Date();
    const root = new Uint8Array(clusterSize);
    root.set(packEntry({ mode: DIR_MODE, length: 2, created: now, cluster: 0, parentEntry: 0, modified: now, attr: 0, name: "." }), 0);
    root.set(packEntry({ mode: PARENT_MODE, length: 0, created: now, cluster: 0, parentEntry: 0, modified: now, attr: 0, name: ".." }), ENTRY);
    writeCluster(allocOffset, root);
    return image;
  }
  // ---------------------------------------------------------------- reading
  /** The card's size and free space, in bytes. */
  space() {
    let free = 0;
    for (const v of this.fat) {
      if ((v & ALLOCATED) === 0) {
        free++;
      }
    }
    return { total: this.allocEnd * this.clusterSize, free: free * this.clusterSize };
  }
  saves() {
    return this.readDir(this.rootCluster).filter((e) => isDir(e) && e.name !== "." && e.name !== "..").map((e) => {
      const files = this.readDir(e.cluster).filter(isFile);
      const clusters = this.chain(e.cluster).length + files.reduce((n, f) => n + (f.length ? this.chain(f.cluster).length : 0), 0);
      return {
        name: e.name,
        created: e.created,
        modified: e.modified,
        sizeOnCard: clusters * this.clusterSize,
        files: files.map((f) => ({ name: f.name, size: f.length, created: f.created, modified: f.modified }))
      };
    });
  }
  readFile(save, file) {
    const dir = this.findSave(save);
    const entry = this.readDir(dir.cluster).find((f) => isFile(f) && same(f.name, file));
    if (!entry) {
      throw new MemoryCardError(`${save} has no ${file}.`);
    }
    return this.readData(entry);
  }
  // ---------------------------------------------------------------- .psu
  /** A save as a .psu file (the folder's entry, "." and "..", then each file's entry and data padded to 1 KiB). */
  exportPsu(save) {
    const dir = this.findSave(save);
    const files = this.readDir(dir.cluster).filter(isFile);
    const parts = [
      packEntry({ ...dir, mode: DIR_MODE, length: files.length + 2, cluster: 0, parentEntry: 0, attr: 0 }),
      packEntry({ ...dir, mode: DIR_MODE, length: 0, cluster: 0, parentEntry: 0, attr: 0, name: "." }),
      packEntry({ ...dir, mode: PARENT_MODE, length: 0, cluster: 0, parentEntry: 0, attr: 0, name: ".." })
    ];
    for (const f of files) {
      const data = this.readData(f);
      parts.push(packEntry({ ...f, mode: FILE_MODE, cluster: 0, parentEntry: 0, attr: 0 }));
      const padded = new Uint8Array(Math.ceil(data.length / 1024) * 1024);
      padded.set(data);
      parts.push(padded);
    }
    const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
    let at = 0;
    for (const p of parts) {
      out.set(p, at);
      at += p.length;
    }
    return out;
  }
  /** Copies a .psu's save onto the card; overwrite replaces a save of the same name. Returns its name. */
  importPsu(psu, options = {}) {
    const save = readPsu(psu);
    if (this.readDir(this.rootCluster).some((e) => isDir(e) && same(e.name, save.name))) {
      if (!options.overwrite) {
        throw new MemoryCardError(`${save.name} is already on this card.`);
      }
      this.deleteSave(save.name);
    }
    const need = Math.ceil((save.files.length + 2) * ENTRY / this.clusterSize) + save.files.reduce((n, f) => n + Math.ceil(f.data.length / this.clusterSize), 0);
    if (need * this.clusterSize > this.space().free) {
      throw new MemoryCardError(`${save.name} needs ${need} KiB; the card has ${this.space().free / 1024} KiB free.`);
    }
    const root = this.readDir(this.rootCluster);
    const dirCluster = this.allocate(1)[0];
    const now = /* @__PURE__ */ new Date();
    const entries = [
      { mode: DIR_MODE, length: save.files.length + 2, created: save.created, cluster: dirCluster, parentEntry: 0, modified: save.modified, attr: 0, name: "." },
      { mode: PARENT_MODE, length: 0, created: now, cluster: this.rootCluster, parentEntry: 0, modified: now, attr: 0, name: ".." }
    ];
    for (const f of save.files) {
      const chain = f.data.length ? this.allocate(Math.ceil(f.data.length / this.clusterSize)) : [];
      this.writeData(chain, f.data);
      entries.push({ mode: FILE_MODE, length: f.data.length, created: f.created, cluster: chain[0] ?? 0, parentEntry: 0, modified: f.modified, attr: 0, name: f.name });
    }
    this.writeDir(dirCluster, entries);
    const entry = { mode: DIR_MODE, length: entries.length, created: save.created, cluster: dirCluster, parentEntry: 0, modified: save.modified, attr: 0, name: save.name };
    const slot = root.findIndex((e) => !exists(e) && e.name !== "." && e.name !== "..");
    if (slot >= 0) {
      root[slot] = entry;
    } else {
      root.push(entry);
    }
    const dot = root.findIndex((e) => e.name === ".");
    if (dot >= 0) {
      root[dot] = { ...root[dot], length: root.length };
    }
    this.writeDir(this.rootCluster, root);
    this.writeFat();
    return save.name;
  }
  deleteSave(name) {
    const root = this.readDir(this.rootCluster);
    const i = root.findIndex((e) => isDir(e) && same(e.name, name));
    if (i < 0) {
      throw new MemoryCardError(`${name} is not on this card.`);
    }
    for (const f of this.readDir(root[i].cluster)) {
      if (isFile(f) && f.length) {
        this.free(f.cluster);
      }
    }
    this.free(root[i].cluster);
    root[i] = { ...root[i], mode: 0 };
    this.writeDir(this.rootCluster, root);
    this.writeFat();
  }
  // ---------------------------------------------------------------- clusters
  readPage(page) {
    const at = page * this.rawPage;
    return this.image.subarray(at, at + this.pageSize);
  }
  writePage(page, data) {
    const at = page * this.rawPage;
    this.image.set(data.subarray(0, this.pageSize), at);
    if (this.hasEcc) {
      this.image.set(pageSpare(this.image.subarray(at, at + PAGE)), at + this.pageSize);
    }
  }
  readCluster(absolute) {
    const out = new Uint8Array(this.clusterSize);
    for (let i = 0; i < this.pagesPerCluster; i++) {
      out.set(this.readPage(absolute * this.pagesPerCluster + i), i * this.pageSize);
    }
    return out;
  }
  writeCluster(absolute, data) {
    for (let i = 0; i < this.pagesPerCluster; i++) {
      this.writePage(absolute * this.pagesPerCluster + i, data.subarray(i * this.pageSize, (i + 1) * this.pageSize));
    }
  }
  /** The FAT clusters, in order, through the indirect list. */
  fatClusters() {
    const per = this.clusterSize / 4;
    const out = [];
    for (const ifc of this.ifcList) {
      if (ifc === 0 || ifc === END) {
        continue;
      }
      const list = this.readCluster(ifc);
      for (let j = 0; j < per; j++) {
        const c = u32(list, j * 4);
        if (c !== 0 && c !== END) {
          out.push(c);
        }
      }
    }
    return out;
  }
  loadFat() {
    const fat = new Uint32Array(this.allocEnd).fill(FREE);
    const per = this.clusterSize / 4;
    let n = 0;
    for (const c of this.fatClusters()) {
      const data = this.readCluster(c);
      for (let k = 0; k < per && n < this.allocEnd; k++) {
        fat[n++] = u32(data, k * 4);
      }
      if (n >= this.allocEnd) {
        break;
      }
    }
    return fat;
  }
  writeFat() {
    const per = this.clusterSize / 4;
    this.fatClusters().forEach((c, i) => {
      const data = this.readCluster(c);
      for (let k = 0; k < per; k++) {
        const entry = i * per + k;
        if (entry < this.allocEnd) {
          put32(data, k * 4, this.fat[entry]);
        }
      }
      this.writeCluster(c, data);
    });
  }
  /** A chain's clusters, from its first (relative); stops at a loop or a bad link. */
  chain(start) {
    const out = [];
    const seen = /* @__PURE__ */ new Set();
    let c = start;
    while (c < this.allocEnd && !seen.has(c)) {
      out.push(c);
      seen.add(c);
      const v = this.fat[c];
      if (v === END || (v & ALLOCATED) === 0) {
        break;
      }
      c = v & NEXT_MASK;
    }
    return out;
  }
  allocate(count) {
    const out = [];
    for (let i = 0; i < this.allocEnd && out.length < count; i++) {
      if ((this.fat[i] & ALLOCATED) === 0) {
        out.push(i);
        this.fat[i] = END;
      }
    }
    if (out.length < count) {
      throw new MemoryCardError("The memory card is full.");
    }
    out.forEach((c, i) => {
      this.fat[c] = i + 1 < out.length ? (ALLOCATED | out[i + 1]) >>> 0 : END;
    });
    return out;
  }
  free(start) {
    for (const c of this.chain(start)) {
      this.fat[c] = FREE;
    }
  }
  // ---------------------------------------------------------------- directories and files
  readDir(start) {
    const out = [];
    for (const c of this.chain(start)) {
      const data = this.readCluster(this.allocOffset + c);
      for (let o = 0; o < this.clusterSize; o += ENTRY) {
        out.push(parseEntry(data, o));
      }
    }
    return out;
  }
  writeDir(start, entries) {
    const per = this.clusterSize / ENTRY;
    const needed = Math.max(1, Math.ceil(entries.length / per));
    const chain = this.chain(start);
    while (chain.length < needed) {
      const [next] = this.allocate(1);
      this.fat[chain[chain.length - 1]] = (ALLOCATED | next) >>> 0;
      chain.push(next);
    }
    chain.forEach((c, ci) => {
      const data = new Uint8Array(this.clusterSize);
      for (let i = 0; i < per; i++) {
        const e = entries[ci * per + i];
        if (e) {
          data.set(packEntry(e), i * ENTRY);
        }
      }
      this.writeCluster(this.allocOffset + c, data);
    });
  }
  readData(entry) {
    if (!entry.length) {
      return new Uint8Array(0);
    }
    const chain = this.chain(entry.cluster);
    const out = new Uint8Array(chain.length * this.clusterSize);
    chain.forEach((c, i) => out.set(this.readCluster(this.allocOffset + c), i * this.clusterSize));
    return out.slice(0, entry.length);
  }
  writeData(chain, data) {
    chain.forEach((c, i) => {
      const cluster = new Uint8Array(this.clusterSize);
      cluster.set(data.subarray(i * this.clusterSize, (i + 1) * this.clusterSize));
      this.writeCluster(this.allocOffset + c, cluster);
    });
  }
  findSave(name) {
    const e = this.readDir(this.rootCluster).find((x) => isDir(x) && same(x.name, name));
    if (!e) {
      throw new MemoryCardError(`${name} is not on this card.`);
    }
    return e;
  }
};
function readPsu(psu) {
  if (psu.length < ENTRY * 3) {
    throw new MemoryCardError("This .psu file is too short.");
  }
  const head = parseEntry(psu, 0);
  if (!isDir(head) || !head.name || head.length < 2) {
    throw new MemoryCardError("This is not a .psu save (its first entry is not a folder).");
  }
  let at = ENTRY * 3;
  const files = [];
  for (let i = 0; i < head.length - 2; i++) {
    if (at + ENTRY > psu.length) {
      throw new MemoryCardError("The .psu file ends early.");
    }
    const f = parseEntry(psu, at);
    at += ENTRY;
    if (!isFile(f)) {
      throw new MemoryCardError(`Entry ${i + 1} of the .psu is not a file.`);
    }
    if (at + f.length > psu.length) {
      throw new MemoryCardError(`${f.name} in the .psu is cut short.`);
    }
    files.push({ name: f.name, data: psu.slice(at, at + f.length), created: f.created, modified: f.modified });
    at += Math.ceil(f.length / 1024) * 1024;
  }
  return { name: head.name, created: head.created, modified: head.modified, files };
}
function iconSysTitle(iconSys) {
  if (iconSys.length < 192 + 68 || String.fromCharCode(...iconSys.subarray(0, 4)) !== "PS2D") {
    return void 0;
  }
  const raw = iconSys.subarray(192, 192 + 68);
  let end = 0;
  while (end + 1 < raw.length && (raw[end] || raw[end + 1])) {
    end += 2;
  }
  const split = Math.min(u16(iconSys, 6), end);
  let decoder;
  try {
    decoder = new TextDecoder("shift_jis");
  } catch {
    decoder = new TextDecoder("latin1");
  }
  const text = (b) => decoder.decode(b).replace(/\0+$/, "").normalize("NFKC").trim();
  const lines = [text(raw.subarray(0, split)), text(raw.subarray(split, end))].filter(Boolean);
  return lines.length ? lines.join(" ") : void 0;
}

// ../packs/ps2/src/memoryCardEditor.ts
var MEMORY_CARD_EDITOR = "ps2.memoryCard";
var ECC_SIZE = 8650752;
function size(n) {
  if (n >= 1024 * 1024) {
    return `${(n / 1024 / 1024).toFixed(2).replace(/\.?0+$/, "")} MB`;
  }
  return `${Math.ceil(n / 1024)} KB`;
}
function folderOf(path) {
  return path.replace(/[\\/][^\\/]*$/, "");
}
function sep(path) {
  return path.includes("\\") ? "\\" : "/";
}
function memoryCardEditor(api) {
  const { React, h } = api;
  function insertedIn(path) {
    if (api.target.status().state !== "connected") {
      return void 0;
    }
    return api.target.description()?.storage.find((s) => s.current?.path?.toLowerCase() === path.toLowerCase());
  }
  function SaveRow({ save, title, busy, act }) {
    const [open, setOpen] = React.useState(false);
    return h(
      React.Fragment,
      null,
      h(
        "tr",
        { className: "ps2mc-row", onClick: () => setOpen(!open) },
        h("td", null, h("span", { className: `codicon codicon-${open ? "chevron-down" : "chevron-right"}` })),
        h("td", null, h("div", { className: "ps2mc-title" }, title ?? save.name), title ? h("div", { className: "muted ps2mc-folder" }, save.name) : null),
        h("td", { className: "ps2mc-num" }, size(save.sizeOnCard)),
        h("td", null, save.modified.getTime() ? save.modified.toLocaleString() : ""),
        h(
          "td",
          { className: "ps2mc-actions", onClick: (e) => e.stopPropagation() },
          h("button", { className: "button secondary", disabled: busy, onClick: () => act("export", save) }, "Export…"),
          h("button", { className: "button secondary", disabled: busy, onClick: () => act("delete", save) }, "Delete")
        )
      ),
      open ? save.files.map((f) => h(
        "tr",
        { key: f.name, className: "ps2mc-file" },
        h("td", null),
        h("td", null, h("code", null, f.name)),
        h("td", { className: "ps2mc-num" }, f.size.toLocaleString()),
        h("td", { colSpan: 2 })
      )) : null
    );
  }
  function CardView({ path }) {
    const [card, setCard] = React.useState(null);
    const [fileSize, setFileSize] = React.useState(0);
    const [problem, setProblem] = React.useState(null);
    const [busy, setBusy] = React.useState(false);
    const load = async () => {
      try {
        const bytes = await api.files.read(path);
        setFileSize(bytes.length);
        setCard(new MemoryCard(bytes));
        setProblem(null);
      } catch (err) {
        setCard(null);
        setProblem({ message: err.message, unformatted: /not formatted/.test(err.message) });
      }
    };
    React.useEffect(() => {
      void load();
    }, [path]);
    const slot = insertedIn(path);
    const titles = React.useMemo(() => new Map((card?.saves() ?? []).map((s) => {
      try {
        return [s.name, iconSysTitle(card.readFile(s.name, "icon.sys"))];
      } catch {
        return [s.name, void 0];
      }
    })), [card]);
    const change = async (work) => {
      if (insertedIn(path)) {
        api.notifications.warn("Eject the card in Console Setup first: the running emulator would write its own copy over the change.");
        return;
      }
      setBusy(true);
      try {
        if (await work() !== false) {
          await load();
        }
      } catch (err) {
        api.notifications.error(err instanceof MemoryCardError ? err.message : `The memory card: ${err.message}`);
      } finally {
        setBusy(false);
      }
    };
    const act = (what, save) => {
      if (what === "export") {
        void (async () => {
          const target = await api.input.file({
            title: `Export ${save.name}`,
            save: true,
            key: "ps2.psu",
            filters: [{ label: "PS2 saves", extensions: ["psu"] }],
            defaultPath: `${folderOf(path)}${sep(path)}${save.name}.psu`
          });
          if (!target) {
            return;
          }
          await api.files.write(target, card.exportPsu(save.name));
          api.notifications.info(`Exported ${titles.get(save.name) ?? save.name} to ${target}.`);
        })().catch((err) => api.notifications.error(err.message));
        return;
      }
      void change(async () => {
        if (!await api.input.confirm(`Delete ${titles.get(save.name) ?? save.name} from this card?`, save.name, "Delete")) {
          return false;
        }
        card.deleteSave(save.name);
        await api.files.write(path, card.image);
      });
    };
    const importPsu = () => void change(async () => {
      const source = await api.input.file({ title: "Import a PS2 save", key: "ps2.psu", filters: [{ label: "PS2 saves", extensions: ["psu"] }] });
      if (!source) {
        return false;
      }
      const bytes = await api.files.read(source);
      let name;
      try {
        name = card.importPsu(bytes);
      } catch (err) {
        if (!(err instanceof MemoryCardError) || !/already on this card/.test(err.message)) {
          throw err;
        }
        if (!await api.input.confirm(`${err.message} Replace it?`, void 0, "Replace")) {
          return false;
        }
        name = card.importPsu(bytes, { overwrite: true });
      }
      await api.files.write(path, card.image);
      api.notifications.info(`Imported ${name}.`);
    });
    const format = () => void change(async () => {
      if (!await api.input.confirm("Format this memory card?", "Everything on it is erased.", "Format")) {
        return false;
      }
      await api.files.write(path, MemoryCard.format({ ecc: fileSize === 0 || fileSize >= ECC_SIZE }));
    });
    const space = card?.space();
    const saves = card?.saves() ?? [];
    return h("div", { className: "accounts" }, h(
      "div",
      { className: "accounts-inner wide" },
      h(
        "div",
        { className: "mcp-title" },
        h("h1", null, path.split(/[\\/]/).pop()),
        h("span", { className: "muted" }, space ? `PS2 memory card · ${size(space.total - space.free)} used · ${size(space.free)} free${card.hasEcc ? "" : " · no ECC"}` : "PS2 memory card"),
        h("span", { className: "spacer" }),
        card ? h("button", { className: "button", disabled: busy || !!slot, onClick: importPsu }, "Import .psu…") : null,
        h("button", { className: "button secondary", disabled: busy, onClick: () => void load() }, "Reload")
      ),
      slot ? h(
        "div",
        { className: "chat-notice" },
        h("span", { className: "codicon codicon-info" }),
        h("span", null, `In ${slot.name} of the running emulator. This is the file as last saved; to change it, eject the card first.`),
        h("button", { className: "link-button", onClick: () => void api.target.call("Storage", "Flush", { slot: slot.id }).then(load) }, "Save Now and Reload"),
        h("button", { className: "link-button", onClick: () => void api.target.call("Storage", "Eject", { slot: slot.id }).then(load) }, "Eject")
      ) : null,
      problem ? h(
        "div",
        { className: "account-card" },
        h("p", null, problem.message),
        problem.unformatted ? h(
          "p",
          null,
          h("button", { className: "button", disabled: busy || !!slot, onClick: format }, "Format"),
          h("span", { className: "muted" }, " or let the game or the PS2 browser format it.")
        ) : null
      ) : null,
      card ? saves.length ? h(
        "table",
        { className: "ps2mc-table" },
        h("thead", null, h("tr", null, h("th", null), h("th", null, "Save"), h("th", { className: "ps2mc-num" }, "Size"), h("th", null, "Modified"), h("th", null))),
        h("tbody", null, saves.map((s) => h(SaveRow, { key: s.name, save: s, title: titles.get(s.name), busy: busy || !!slot, act })))
      ) : h("p", { className: "muted" }, "No saves on this card.") : null
    ));
  }
  return (input) => h(CardView, { path: input.resource });
}

// ../packs/ps2/src/main.ts
function activate(api) {
  const style = document.createElement("link");
  style.rel = "stylesheet";
  style.href = api.pack.url("ps2.css");
  document.head.append(style);
  api.subscribe(() => style.remove());
  api.editors.registerType({ typeId: MEMORY_CARD_EDITOR, render: memoryCardEditor(api) });
  api.commands.register({
    id: "ps2.openMemoryCard",
    title: "Open Memory Card…",
    category: "PS2",
    run: async () => {
      const path = await api.input.file({ title: "Open a PS2 memory card", key: "ps2.memoryCard", filters: [{ label: "PS2 memory cards", extensions: ["ps2"] }] });
      if (path) {
        api.editors.open({ typeId: MEMORY_CARD_EDITOR, resource: path, title: path.split(/[\\/]/).pop() ?? path, icon: "save", description: path });
      }
    }
  });
}
export {
  activate
};
