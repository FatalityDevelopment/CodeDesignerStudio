// A list setting whose items are objects (the online servers' briefing rooms, say), as a table: a column per field,
// a row per item, each cell edited in place and written when it is left or Enter is pressed.

import { useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import type { FieldSchema } from '../../platform/configuration';

type Item = Record<string, unknown>;

/** A field's value as its cell shows it. */
export function formatField(value: unknown, field: FieldSchema): string {
  const number = (n: unknown) => typeof n === 'number' && field.hex
    ? `0x${(n >>> 0).toString(16).toUpperCase().padStart(field.digits ?? 1, '0')}`
    : String(n ?? '');
  switch (field.type) {
    case 'numbers': return Array.isArray(value) ? value.map(number).join(', ') : '';
    case 'number': return value === undefined || value === null ? '' : number(value);
    case 'boolean': return value ? 'true' : 'false';
    default: return String(value ?? '');
  }
}

function parseNumber(text: string): number | undefined {
  const t = text.trim();
  const n = /^0x[0-9a-f]+$/i.test(t) ? parseInt(t, 16) : /^-?\d+(\.\d+)?$/.test(t) ? Number(t) : NaN;
  return Number.isFinite(n) ? n : undefined;
}

/** A cell's text as the field's value, or why it is not one. */
export function parseField(text: string, field: FieldSchema): { value: unknown } | { problem: string } {
  switch (field.type) {
    case 'number': {
      const n = parseNumber(text);
      return n === undefined ? { problem: 'A number (0x… for hex)' } : { value: n };
    }
    case 'numbers': {
      const parts = text.split(/[\s,]+/).filter(Boolean);
      const numbers = parts.map(parseNumber);
      return numbers.some(n => n === undefined) ? { problem: 'Numbers separated by commas' } : { value: numbers };
    }
    case 'boolean': return { value: text === 'true' };
    default: return { value: text };
  }
}

/** A new item: each field's default. */
export function newItem(fields: Record<string, FieldSchema>): Item {
  return Object.fromEntries(Object.entries(fields).map(([name, f]) =>
    [name, f.default ?? (f.type === 'number' ? 0 : f.type === 'boolean' ? false : f.type === 'numbers' ? [] : '')]));
}

function Cell({ value, field, label, onChange }: { value: unknown; field: FieldSchema; label: string; onChange: (value: unknown) => void }) {
  const shown = formatField(value, field);
  const [text, setText] = useState(shown);
  useEffect(() => { setText(shown); }, [shown]);
  if (field.type === 'boolean') {
    return <input type="checkbox" aria-label={label} checked={value === true} onChange={e => onChange(e.target.checked)} />;
  }
  const parsed = parseField(text, field);
  const commit = () => {
    if ('problem' in parsed || text === shown) { return; }
    onChange(parsed.value);
  };
  return (
    <input className={`input setting-table-input${field.type === 'number' ? ' numeric' : field.type === 'numbers' ? ' list' : ''}${'problem' in parsed ? ' invalid' : ''}`}
      value={text} spellCheck={false} aria-label={label} title={'problem' in parsed ? parsed.problem : undefined}
      onChange={e => setText(e.target.value)} onBlur={commit}
      onKeyDown={e => { if (e.key === 'Enter') { commit(); } if (e.key === 'Escape') { setText(shown); } }} />
  );
}

export function ObjectListControl({ items, fields, onChange }: {
  items: Item[];
  fields: Record<string, FieldSchema>;
  onChange: (items: Item[]) => void;
}) {
  const columns = Object.entries(fields);
  const set = (row: number, name: string, value: unknown) =>
    onChange(items.map((item, i) => (i === row ? { ...item, [name]: value } : item)));
  return (
    <div className="setting-control setting-table-wrap">
      <table className="setting-table">
        <thead>
          <tr>
            {columns.map(([name, f]) => <th key={name} title={f.description}>{f.title ?? name}</th>)}
            <th />
          </tr>
        </thead>
        <tbody>
          {items.map((item, row) => (
            <tr key={row}>
              {columns.map(([name, f]) => (
                <td key={name}>
                  <Cell value={item[name]} field={f} label={`${f.title ?? name}, row ${row + 1}`} onChange={v => set(row, name, v)} />
                </td>
              ))}
              <td>
                <button className="action" title="Remove Item" onClick={() => onChange(items.filter((_, i) => i !== row))}><Codicon name="close" /></button>
              </td>
            </tr>
          ))}
        </tbody>
      </table>
      <button className="button" onClick={() => onChange([...items, newItem(fields)])}>Add Item</button>
    </div>
  );
}
