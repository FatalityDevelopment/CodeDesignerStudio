/** Something registered that can be taken back, as in VS Code's API. */
export interface Disposable {
  dispose(): void;
}

export function toDisposable(fn: () => void): Disposable {
  let done = false;
  return { dispose: () => { if (!done) { done = true; fn(); } } };
}

export function combine(...items: Disposable[]): Disposable {
  return toDisposable(() => items.forEach(d => d.dispose()));
}
