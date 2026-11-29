import { defineConfig } from 'vitest/config';
import react from '@vitejs/plugin-react';

// The workbench is a single-page app. In development Vite serves it on 5180 and forwards /api (terminal sockets
// included) to the local server on 5181 (`npm start` in server/); in production that server serves the build.
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5180,
    strictPort: true,
    proxy: { '/api': { target: 'http://127.0.0.1:5181', ws: true } },
  },
  // Monaco and its language workers are large on purpose: they load only when a file is opened.
  build: { chunkSizeWarningLimit: 8000 },
  // Console packs' own sources (packs/*/src) are tested here too.
  test: { environment: 'node', include: ['src/**/*.test.{ts,tsx}', '../packs/*/src/**/*.test.ts'] },
});
