import { resolve } from "node:path";
import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

// Fixed port: tauri.conf.json points devUrl at it.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true },
  build: {
    target: "chrome105",
    rollupOptions: {
      input: {
        main: resolve(import.meta.dirname, "index.html"),
        judge: resolve(import.meta.dirname, "judge.html"),
      },
    },
  },
  test: {
    environment: "jsdom",
    globals: true,
    setupFiles: ["./src/test-setup.ts"],
    // Worker threads end faster than forked processes, and a busy machine (a Rust build beside
    // the tests) gets longer than the default 10 s to close them: no "Timeout terminating
    // worker" or "close timed out" warnings after a passing run.
    pool: "threads",
    // Avoid dozens of simultaneous jsdom instances starving lazy route imports on laptops
    // and during the parallel Rust checks.
    maxWorkers: 4,
    teardownTimeout: 30_000,
  },
});
