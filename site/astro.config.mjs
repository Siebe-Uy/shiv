// @ts-check
import svelte from '@astrojs/svelte';
import { defineConfig } from 'astro/config';

const rawBase = process.env.SITE_BASE ?? '/shiv';
const base = rawBase.startsWith('/') ? rawBase : `/${rawBase}`;

export default defineConfig({
  site: 'https://baxter-society.github.io',
  base,
  output: 'static',
  integrations: [svelte()],
  markdown: {
    shikiConfig: {
      theme: 'github-dark-dimmed',
    },
  },
  devToolbar: { enabled: false },
});
