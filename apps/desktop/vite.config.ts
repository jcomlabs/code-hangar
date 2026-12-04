import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  // Vite's and Vitest's caches stay out of node_modules, whose exact tree the release
  // and QA runs hold under custody while they build and test.
  cacheDir: "../../target/vite-cache",
  build: {
    rolldownOptions: {
      output: {
        codeSplitting: {
          groups: [
            {
              name: "vendor",
              test: /node_modules[\\/]/,
              priority: 10
            },
            {
              // The shared UI helpers stay one small chunk of their own, as they
              // were, whichever lazily loaded screens also use them. Left to the
              // chunker they move into the main chunk whenever an unrelated
              // shared module changes chunk, which swings it by ~15 kB.
              name: "ui",
              test: /[\\/]src[\\/]ui\.tsx$/,
              priority: 5
            },
            {
              // The wording of backend messages and the IPC layer: large, stable and
              // shared by every screen. A chunk of their own (loaded at start, like
              // "ui") keeps the main chunk under the 500 kB per-file budget with room
              // for new screens (24 Nov: the Connector main chunk had 1 kB left).
              name: "core",
              test: /[\\/]src[\\/](backendMessage|api)\.ts$/,
              priority: 5
            }
          ]
        }
      }
    }
  },
  server: {
    host: "127.0.0.1",
    port: 5173,
    strictPort: false
  },
  test: {
    environment: "node",
    globals: true
  }
});
