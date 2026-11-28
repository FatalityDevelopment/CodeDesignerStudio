// Per-user UI state in localStorage. Storage can be missing or throw (private windows, blocked site data), so every
// access is guarded and callers always get their default back.

const PREFIX = 'cds.';

export function loadJson<T>(key: string, fallback: T): T {
  try {
    const raw = globalThis.localStorage?.getItem(PREFIX + key);
    return raw == null ? fallback : { ...fallback, ...JSON.parse(raw) };
  } catch {
    return fallback;
  }
}

export function saveJson(key: string, value: unknown): void {
  try {
    globalThis.localStorage?.setItem(PREFIX + key, JSON.stringify(value));
  } catch {
    // Not persisted; the session still works.
  }
}

export function removeJson(key: string): void {
  try {
    globalThis.localStorage?.removeItem(PREFIX + key);
  } catch {
    // Nothing to remove.
  }
}
