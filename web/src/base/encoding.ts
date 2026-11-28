// Text encodings for opening and saving files, as VS Code guesses them: a byte-order mark says UTF-8 with BOM or
// UTF-16; otherwise UTF-8. A NUL byte early on (outside UTF-16) means binary. Saving writes the same encoding back.

export type Encoding = 'utf8' | 'utf8bom' | 'utf16le' | 'utf16be';

export const ENCODING_LABELS: Record<Encoding, string> = {
  utf8: 'UTF-8', utf8bom: 'UTF-8 with BOM', utf16le: 'UTF-16 LE', utf16be: 'UTF-16 BE',
};

/** How far into a file to look for NUL bytes (VS Code's buffer size for the guess). */
const SNIFF_BYTES = 512 * 8;

export function detectEncoding(bytes: Uint8Array): Encoding {
  if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) { return 'utf8bom'; }
  if (bytes[0] === 0xff && bytes[1] === 0xfe) { return 'utf16le'; }
  if (bytes[0] === 0xfe && bytes[1] === 0xff) { return 'utf16be'; }
  return 'utf8';
}

/** A NUL byte in the first few KiB of a file without a UTF-16 mark: binary. */
export function isBinary(bytes: Uint8Array): boolean {
  const encoding = detectEncoding(bytes);
  if (encoding === 'utf16le' || encoding === 'utf16be') { return false; }
  const end = Math.min(bytes.length, SNIFF_BYTES);
  for (let i = 0; i < end; i++) { if (bytes[i] === 0) { return true; } }
  return false;
}

export function decodeText(bytes: Uint8Array, encoding: Encoding = detectEncoding(bytes)): string {
  switch (encoding) {
    case 'utf8bom': return new TextDecoder('utf-8').decode(bytes.subarray(3));
    case 'utf16le': return new TextDecoder('utf-16le').decode(bytes.subarray(2));
    case 'utf16be': return new TextDecoder('utf-16be').decode(bytes.subarray(2));
    default: return new TextDecoder('utf-8').decode(bytes);
  }
}

export function encodeText(text: string, encoding: Encoding): Uint8Array {
  if (encoding === 'utf8' || encoding === 'utf8bom') {
    const body = new TextEncoder().encode(text);
    if (encoding === 'utf8') { return body; }
    const out = new Uint8Array(body.length + 3);
    out.set([0xef, 0xbb, 0xbf]);
    out.set(body, 3);
    return out;
  }
  const out = new Uint8Array(2 + text.length * 2);
  const view = new DataView(out.buffer);
  const little = encoding === 'utf16le';
  view.setUint16(0, 0xfeff, little);
  for (let i = 0; i < text.length; i++) { view.setUint16(2 + i * 2, text.charCodeAt(i), little); }
  return out;
}
