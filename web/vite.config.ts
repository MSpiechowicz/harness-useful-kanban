import { fileURLToPath } from 'node:url';

import { svelte } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

// `web/` is the Vite root regardless of the directory the CLI is started from.
const webRoot = fileURLToPath(new URL('.', import.meta.url));
const libDir = fileURLToPath(new URL('./src/lib', import.meta.url));

// The dev server proxies the API to a running daemon. Set HARNESS_KANBAN_TOKEN to sign the proxied requests in.
const token = process.env.HARNESS_KANBAN_TOKEN;

export default defineConfig({
  root: webRoot,
  plugins: [svelte(), tailwindcss()],
  resolve: { alias: { $lib: libDir } },
  server: {
    // No CORS: Vite would otherwise answer preflights from any localhost origin itself, letting another local page
    // reach the token-signed proxy below.
    cors: false,
    proxy: {
      '/api': {
        target: 'http://127.0.0.1:4327',
        ws: false,
        headers: token ? { Authorization: `Bearer ${token}` } : {},
      },
    },
  },
  build: {
    outDir: fileURLToPath(new URL('./dist', import.meta.url)),
    emptyOutDir: true,
    assetsInlineLimit: 0,
    target: 'es2022',
  },
});
