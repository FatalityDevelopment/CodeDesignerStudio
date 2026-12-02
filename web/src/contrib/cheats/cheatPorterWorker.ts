// Runs the Cheat Porter off the main thread: two 32 MiB dumps scanned per address would freeze the window.

import { portCheats, type CheatBlock } from './cheatPorter';

self.onmessage = (e: MessageEvent<{ source: ArrayBuffer; target: ArrayBuffer; blocks: CheatBlock[] }>) => {
  const { source, target, blocks } = e.data;
  try {
    const result = portCheats(new Uint8Array(source), new Uint8Array(target), blocks, (done, total) => {
      self.postMessage({ type: 'progress', done, total });
    });
    self.postMessage({ type: 'done', result });
  } catch (err) {
    self.postMessage({ type: 'error', message: (err as Error).message });
  }
};
