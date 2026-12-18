import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// In development the API runs on the Rust server; Vite forwards /api to it.
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: { '/api': process.env.HR_SERVER_URL || 'http://localhost:8080' },
  },
  build: { outDir: 'dist', sourcemap: false, chunkSizeWarningLimit: 900 },
  test: { environment: 'jsdom' },
} as any);
