// The codicon for a file, by extension, as the Explorer, tabs, quick open and the file dialog show it.

const ICONS: Record<string, string> = {
  md: 'markdown', json: 'json', ts: 'file-code', tsx: 'file-code', js: 'file-code', jsx: 'file-code', rs: 'file-code',
  cs: 'file-code', c: 'file-code', cpp: 'file-code', h: 'file-code', hpp: 'file-code', py: 'file-code', css: 'file-code',
  html: 'file-code', xml: 'file-code', yml: 'file-code', yaml: 'file-code', toml: 'file-code', sh: 'terminal',
  ps1: 'terminal-powershell', bat: 'terminal-cmd', cmd: 'terminal-cmd', png: 'file-media', jpg: 'file-media',
  jpeg: 'file-media', gif: 'file-media', svg: 'file-media', bmp: 'file-media', webp: 'file-media', ico: 'file-media',
  bin: 'file-binary', elf: 'file-binary', iso: 'file-binary', exe: 'file-binary', dll: 'file-binary', zip: 'file-zip',
  pdf: 'file-pdf',
};

export function iconFor(path: string): string {
  const name = path.slice(Math.max(path.lastIndexOf('/'), path.lastIndexOf('\\')) + 1);
  const ext = name.includes('.') ? name.split('.').pop()!.toLowerCase() : '';
  return ICONS[ext] ?? 'file';
}
