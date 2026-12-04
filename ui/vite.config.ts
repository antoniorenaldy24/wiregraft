import path from "node:path";
import { fileURLToPath } from "node:url";

import react from "@vitejs/plugin-react";
import type { Plugin } from "vite";
import { defineConfig } from "vitest/config";

const here = path.dirname(fileURLToPath(import.meta.url));

/**
 * Content-Security-Policy for the production bundle. The UI talks only to its own origin (wg-api sits behind
 * the same reverse proxy and sends no CORS headers), runs no inline script and never evaluates strings.
 * Injected at build time only: the dev server needs an inline React refresh preamble.
 */
export const CSP = [
  "default-src 'self'",
  "script-src 'self'",
  "style-src 'self'",
  "img-src 'self' data:",
  "font-src 'self'",
  "connect-src 'self'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
  "worker-src 'none'",
  "manifest-src 'self'",
].join("; ");

function cspMeta(): Plugin {
  return {
    name: "wiregraft-csp-meta",
    apply: "build",
    transformIndexHtml: {
      order: "pre",
      handler: () => [{ tag: "meta", attrs: { "http-equiv": "Content-Security-Policy", content: CSP }, injectTo: "head-prepend" }],
    },
  };
}

export default defineConfig({
  // Relative asset URLs, so the same bundle works from any static host path (REQ-U-09, task 10).
  base: "./",
  plugins: [react(), cspMeta()],
  server: {
    // The canonical schemas live in ../schemas and are imported directly.
    fs: { allow: [path.resolve(here, "..")] },
    // `WG_API_PROXY=http://127.0.0.1:8080 npm run dev` serves a local wg-api on the UI's origin, as the
    // reverse proxy does in deployment.
    ...(process.env.WG_API_PROXY ? { proxy: { "/api": process.env.WG_API_PROXY, "/healthz": process.env.WG_API_PROXY } } : {}),
  },
  build: {
    outDir: "dist",
    target: "es2022",
    sourcemap: false,
  },
  test: {
    environment: "jsdom",
    setupFiles: ["src/test/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}"],
    restoreMocks: true,
    testTimeout: 20_000,
  },
});
