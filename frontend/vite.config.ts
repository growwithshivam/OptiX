/// <reference types="vitest/config" />
import { lookup } from "node:dns";
import { Agent } from "node:https";
import type { LookupFunction } from "node:net";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import { defineConfig } from "vite";

const api = process.env.CORE_API_URL ?? "http://localhost:8080";
// Sign-in goes to Neon Auth through this origin, so its cookie is ours (ADR 0018). nginx does the same in Docker.
const auth = process.env.NEON_AUTH_BASE_URL ? new URL(process.env.NEON_AUTH_BASE_URL) : undefined;

// Home routers drop the odd name lookup, and one dropped lookup would fail a sign-in. Ask up to four
// times, then fall back to the last answer that worked; TLS still checks the certificate.
let known: Parameters<Parameters<LookupFunction>[2]> | undefined;
const steadyLookup: LookupFunction = (host, options, done, tries = 4) =>
  lookup(host, options, (...answer) => {
    if (!answer[0]) known = answer;
    else if (tries > 1) return void setTimeout(() => (steadyLookup as (...a: unknown[]) => void)(host, options, done, tries - 1), 150);
    done(...(answer[0] && known ? known : answer));
  });
const agent = new Agent({ keepAlive: true, lookup: steadyLookup });

// Signed links to videos, pictures and uploads point at these stores.
const stores = [process.env.S3_PUBLIC_ENDPOINT, process.env.STUDIO_S3_ENDPOINT].filter(Boolean).map((u) => new URL(u!).origin).join(" ");
// Only our own scripts run, so a script smuggled into a page cannot. Captions in the Creator Studios preview are drawn by WebAssembly. nginx sends the same (infrastructure/nginx/web.conf).
const headers = {
  "Content-Security-Policy":
    `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: ${stores}; ` +
    `media-src 'self' blob: ${stores}; connect-src 'self' ${stores}; font-src 'self' data:; object-src 'none'; ` +
    "base-uri 'self'; form-action 'self'; frame-ancestors 'none'",
  "X-Content-Type-Options": "nosniff",
  "X-Frame-Options": "DENY",
  "Referrer-Policy": "no-referrer",
};
const proxy = {
  ...(auth && {
    "/api/auth": { target: auth.origin, agent, changeOrigin: true, rewrite: (p: string) => p.replace("/api/auth", auth.pathname.replace(/\/$/, "")) },
  }),
  "/api": api,
  "/health": api,
  "/ready": api,
};

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: { port: 5173, proxy },
  preview: { proxy, headers }, // a release serves its built pages this way (scripts/dev-native.ps1)
  build: {
    rolldownOptions: {
      output: {
        // Libraries change far less often than pages, so they get their own long-cached chunks.
        codeSplitting: {
          groups: [
            { name: "react", test: /node_modules[\\/](react|react-dom|react-router|react-router-dom|scheduler)[\\/]/ },
            { name: "ui", test: /node_modules[\\/](@radix-ui|radix-ui|motion|framer-motion|motion-dom|motion-utils|sonner|lucide-react|@floating-ui)[\\/]/ },
            { name: "data", test: /node_modules[\\/](@tanstack|zustand)[\\/]/ },
          ],
        },
      },
    },
  },
  test: {
    testTimeout: 20000,
    environment: "jsdom",
    setupFiles: ["./src/test/setup.ts"],
    css: false,
  },
});
