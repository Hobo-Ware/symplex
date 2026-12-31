import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

const server = process.env.SYMPLEX_URL ?? 'http://localhost:32500';
const paths = ['library', 'hubs', 'photo', 'video', 'music', 'media', 'playlists', 'playQueues', 'status', 'activities', 'butler', 'symplex', 'identity', 'transcode', 'accounts', 'devices', 'services', 'search', 'actions', 'livetv', 'system'];

const proxied = Object.fromEntries([...paths.map((p) => `/${p}`), '^/:/', '^/$'].map((p) => [p, { target: server, ws: p.startsWith('^') }]));

export default defineConfig({
  base: '/web/',
  plugins: [svelte()],
  build: { target: 'es2023', assetsInlineLimit: 2048, chunkSizeWarningLimit: 700 },
  server: {
    port: 5273,
    strictPort: true,
    proxy: process.env.SYMPLEX_PLAIN_PHOTOS ? { ...proxied, '/photo': { target: server, rewrite: (path: string) => new URL(path, server).searchParams.get('url') ?? path } } : proxied,
  },
});
