// Cheat text files as the cheat archive keeps them, read into folders of cheats and written back in the same form:
//
// - CMP (".CMP.txt", the CheatCodeArchive's databases): `^1 = Hash: …` header lines, `!Folder:` … `!!` folders,
//   `+Name` cheats, `%Credit: …` credits, `$AAAAAAAA VVVVVVVV` codes;
// - Code Designer's cheat files: `[--SectionStart:Folder--]` sections, `[Name]` cheats, `// Description:` and
//   `// Author:` lines, code lines;
// - anything else: plain text, a name line then its code lines (as pasted cheats).

export type ArchiveFormat = 'cmp' | 'cd' | 'plain';

export interface ArchiveCheat {
  name: string;
  /** Who made it (CMP %Credit, Code Designer // Author). */
  credits: string[];
  /** Other comments (Code Designer // Description). */
  notes: string[];
  /** Code lines, as written ("2010DE30 34842710", "0023EC82 0000[Joker:PS2]"). */
  codes: string[];
}

export interface ArchiveFolder { name: string; cheats: ArchiveCheat[] }

export interface ArchiveDoc {
  format: ArchiveFormat;
  /** Header lines kept as they are (CMP ^ lines). */
  header: string[];
  /** Folders in order; cheats outside any folder are in one named "". */
  folders: ArchiveFolder[];
  /** How the file labels credits (CMP: "Credit" or "Credits"). */
  creditLabel?: string;
}

const CODE = /^[0-9A-Fa-f]{8}[ \t]+\S+/;

export function detectFormat(text: string): ArchiveFormat {
  if (/^\s*\[--SectionStart:/m.test(text) || /^\s*\/\/\s*(Description|Author):/mi.test(text)) { return 'cd'; }
  if (/^\s*[+$!^%]/m.test(text) && /^\s*\$[0-9A-Fa-f]{8}/m.test(text)) { return 'cmp'; }
  if (/^\s*\[[^\]]+\]\s*$/m.test(text)) { return 'cd'; }
  return 'plain';
}

/** A cheat file's text as folders of cheats. */
export function parseArchive(text: string): ArchiveDoc {
  const format = detectFormat(text);
  const doc: ArchiveDoc = { format, header: [], folders: [] };
  let folder: ArchiveFolder | null = null;
  let cheat: ArchiveCheat | null = null;
  const folderNamed = (name: string) => {
    folder = { name, cheats: [] };
    doc.folders.push(folder);
    cheat = null;
  };
  const loose = () => {
    if (!folder) { folderNamed(''); }
    return folder!;
  };
  const startCheat = (name: string) => {
    const into = loose();
    cheat = { name, credits: [], notes: [], codes: [] };
    into.cheats.push(cheat);
  };
  const addCode = (code: string) => {
    if (!cheat) { startCheat('Codes'); }
    cheat!.codes.push(code);
  };

  for (const raw of text.replace(/\r\n?/g, '\n').split('\n')) {
    const line = raw.trim();
    if (!line) { continue; }
    if (format === 'cmp') {
      if (line.startsWith('^')) { doc.header.push(line); continue; }
      if (line === '!!') { folder = null; cheat = null; continue; }
      if (line.startsWith('!')) { folderNamed(line.slice(1).replace(/:\s*$/, '').trim()); continue; }
      if (line.startsWith('+')) { startCheat(line.slice(1).trim()); continue; }
      if (line.startsWith('%')) {
        const label = /^%\s*(Credits?)\s*:/i.exec(line);
        if (label) { doc.creditLabel ??= label[1]; }
        const credit = line.slice(1).replace(/^Credits?:\s*/i, '').trim();
        if (cheat) { (cheat as ArchiveCheat).credits.push(credit); }
        continue;
      }
      if (line.startsWith('$')) { addCode(line.slice(1).trim()); continue; }
      if (cheat) { (cheat as ArchiveCheat).notes.push(line.replace(/^#\s*/, '')); }
      continue;
    }
    if (format === 'cd') {
      const section = /^\[--SectionStart:(.*)--\]$/.exec(line);
      if (section) { folderNamed(section[1].trim()); continue; }
      const name = /^\[(.+)\]$/.exec(line);
      if (name) { startCheat(name[1].trim()); continue; }
      const comment = /^\/\/\s*(Description|Author):\s*(.*)$/i.exec(line);
      if (comment) {
        if (!cheat) { continue; }
        (comment[1].toLowerCase() === 'author' ? (cheat as ArchiveCheat).credits : (cheat as ArchiveCheat).notes).push(comment[2].trim());
        continue;
      }
      if (line.startsWith('//')) { if (cheat) { (cheat as ArchiveCheat).notes.push(line.replace(/^\/\/\s*/, '')); } continue; }
      addCode(line);
      continue;
    }
    // Plain: a line that is not a code names the next cheat.
    if (CODE.test(line)) { addCode(line); } else { startCheat(line.replace(/^[#[]\s*|\s*]$/g, '')); }
  }
  doc.folders = doc.folders.filter(f => f.cheats.length || f.name);
  return doc;
}

/** The file's text again, in its own format. */
export function serializeArchive(doc: ArchiveDoc): string {
  const out: string[] = [];
  if (doc.format === 'cmp') {
    out.push(...doc.header);
    for (const f of doc.folders) {
      if (f.name) { out.push(`!${f.name}:`); }
      for (const c of f.cheats) {
        out.push(`+${c.name}`);
        out.push(...c.notes.map(n => `# ${n}`));
        out.push(...c.credits.map(cr => `%${doc.creditLabel ?? 'Credit'}: ${cr}`));
        out.push(...c.codes.map(code => `$${code}`));
      }
      if (f.name) { out.push('!!'); }
    }
    return `${out.join('\n')}\n`;
  }
  if (doc.format === 'cd') {
    for (const f of doc.folders) {
      if (out.length) { out.push(''); }
      if (f.name) { out.push(`[--SectionStart:${f.name}--]`, ''); }
      for (const c of f.cheats) {
        out.push(`[${c.name}]`);
        out.push(...c.notes.map(n => `// Description: ${n}`));
        out.push(...c.credits.map(cr => `// Author: ${cr}`));
        out.push(...c.codes, '');
      }
    }
    return `${out.join('\n').trimEnd()}\n`;
  }
  for (const f of doc.folders) {
    for (const c of f.cheats) { out.push(c.name, ...c.codes, ''); }
  }
  return `${out.join('\n').trimEnd()}\n`;
}

/** What a header line says (`^2 = GameID: SLUS_216.93` → GameID: SLUS_216.93). */
export function headerFields(doc: ArchiveDoc): Record<string, string> {
  const fields: Record<string, string> = {};
  for (const line of doc.header) {
    const m = /^\^\d*\s*=?\s*([^:]+):\s*(.*)$/.exec(line);
    if (m) { fields[m[1].trim().toLowerCase()] = m[2].trim(); }
  }
  return fields;
}

/** A file's title and serial from its name ("007 Agent Under Fire (NTSC-U) - SLUS_202.65.CMP.txt"). */
export function describeFile(fileName: string): { title: string; serial?: string } {
  const base = fileName.replace(/(\.cmp)?\.(txt|cht|cmp|cb|pnach)$/i, '');
  const m = /^(.*?)\s+-\s+([A-Z]{4}[_-]\d{3}\.?\d{2})$/i.exec(base);
  if (m) { return { title: m[1].trim(), serial: m[2].toUpperCase() }; }
  return { title: base.replace(/_/g, ' ').trim() };
}
