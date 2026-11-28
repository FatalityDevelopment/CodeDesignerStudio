// A read-only hex view for binary files (ELFs, dumps, disc sectors): offset, 16 bytes in hex, and their ASCII.
// Only the rows on screen are rendered, so large files scroll smoothly.

import { useLayoutEffect, useRef, useState } from 'react';

const ROW_BYTES = 16;
const ROW_HEIGHT = 20;

export function hexRow(bytes: Uint8Array, offset: number): { hex: string; ascii: string } {
  let hex = '';
  let ascii = '';
  for (let i = 0; i < ROW_BYTES; i++) {
    const b = bytes[offset + i];
    if (b === undefined) { hex += '   '; continue; }
    hex += b.toString(16).padStart(2, '0') + (i === 7 ? '  ' : ' ');
    ascii += b >= 0x20 && b < 0x7f ? String.fromCharCode(b) : '.';
  }
  return { hex: hex.trimEnd(), ascii };
}

export function HexView({ bytes }: { bytes: Uint8Array }) {
  const scroller = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);
  const [height, setHeight] = useState(600);
  const rows = Math.ceil(bytes.length / ROW_BYTES);
  const first = Math.max(0, Math.floor(top / ROW_HEIGHT) - 5);
  const last = Math.min(rows, Math.ceil((top + height) / ROW_HEIGHT) + 5);
  const offsetDigits = Math.max(8, bytes.length.toString(16).length);

  useLayoutEffect(() => {
    const el = scroller.current!;
    const observer = new ResizeObserver(() => setHeight(el.clientHeight));
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const visible = [];
  for (let r = first; r < last; r++) {
    const { hex, ascii } = hexRow(bytes, r * ROW_BYTES);
    visible.push(
      <div key={r} className="hex-row" style={{ top: r * ROW_HEIGHT }}>
        <span className="hex-offset">{(r * ROW_BYTES).toString(16).padStart(offsetDigits, '0').toUpperCase()}</span>
        <span className="hex-bytes">{hex.toUpperCase()}</span>
        <span className="hex-ascii">{ascii}</span>
      </div>,
    );
  }
  return (
    <div className="hex-view" ref={scroller} onScroll={e => setTop(e.currentTarget.scrollTop)} tabIndex={0}>
      <div className="hex-header">
        <span className="hex-offset">{'Offset'.padEnd(offsetDigits)}</span>
        <span className="hex-bytes">00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F</span>
        <span className="hex-ascii">Decoded Text</span>
      </div>
      <div className="hex-rows" style={{ height: rows * ROW_HEIGHT }}>{visible}</div>
    </div>
  );
}
