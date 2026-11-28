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
  test: { environment: 'node' },
});
