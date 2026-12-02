import { describe, expect, it } from 'vitest';
import { isValidSetting, type FieldSchema } from '../../platform/configuration';
import { formatField, newItem, parseField } from './objectList';

const hex: FieldSchema = { type: 'number', hex: true };
const maps: FieldSchema = { type: 'numbers', hex: true };

describe('a list of objects in the Settings editor', () => {
  it('shows numbers as written, hex where the field says', () => {
    expect(formatField(0x44, hex)).toBe('0x44');
    expect(formatField(0x0500_0000, hex)).toBe('0x5000000');
    expect(formatField(0x0010_0001, { ...hex, digits: 8 })).toBe('0x00100001');
    expect(formatField(256, { type: 'number' })).toBe('256');
    expect(formatField([0x3D, 0x3E], maps)).toBe('0x3D, 0x3E');
    expect(formatField('US EAST', { type: 'string' })).toBe('US EAST');
    expect(formatField(undefined, { type: 'string' })).toBe('');
  });

  it('reads hex or decimal back, and refuses what is not a number', () => {
    expect(parseField('0x44', hex)).toEqual({ value: 0x44 });
    expect(parseField('68', hex)).toEqual({ value: 68 });
    expect(parseField('0x3D, 62 0x49', maps)).toEqual({ value: [0x3D, 62, 0x49] });
    expect(parseField('', maps)).toEqual({ value: [] });
    expect('problem' in parseField('forty', hex)).toBe(true);
    expect('problem' in parseField('1, x', maps)).toBe(true);
  });

  it('starts a new row from the fields\' defaults', () => {
    expect(newItem({ name: { type: 'string', default: 'NEW ROOM' }, worldId: hex, maps, on: { type: 'boolean' } }))
      .toEqual({ name: 'NEW ROOM', worldId: 0, maps: [], on: false });
  });

  it('takes a list of objects as a valid value', () => {
    const schema = { type: 'array' as const, default: [], description: '', items: { type: 'object' as const, properties: { name: { type: 'string' as const } } } };
    expect(isValidSetting(schema, [{ name: 'US EAST' }])).toBe(true);
    expect(isValidSetting(schema, ['US EAST'])).toBe(false);
  });
});
