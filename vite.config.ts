import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { fileURLToPath, URL } from "node:url";
import { resolve, sep } from 'node:path';
import { rmSync } from 'node:fs';

function desktopCgResources() {
  let output = '';
  return { name: 'desktop-cg-resources', configResolved(config: { root: string; build: { outDir: string } }) { output = resolve(config.root, config.build.outDir); },
    closeBundle() {
      if (process.env.XMISSION_DESKTOP_BUILD !== '1') return;
      for (const relative of ['onboarding/intro-cg.mp4', 'onboarding/journey-comic']) {
        const target = resolve(output, relative);
        if (!output || !target.startsWith(output + sep)) throw Error('Invalid generated media path');
        rmSync(target, { recursive: true, force: true });
      }
    } };
}

// 主界面、展开任务栏和独立任务球
export default defineConfig({
  plugins: [react(), tailwindcss(), desktopCgResources()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
  },
  build: {
    rollupOptions: {
      input: {
        main: fileURLToPath(new URL("./index.html", import.meta.url)),
        widget: fileURLToPath(new URL("./widget.html", import.meta.url)),
        bubble: fileURLToPath(new URL("./bubble.html", import.meta.url)),
        pet: fileURLToPath(new URL("./pet.html", import.meta.url)),
      },
    },
  },
});
