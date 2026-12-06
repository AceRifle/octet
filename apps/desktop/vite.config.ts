import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 5199, strictPort: true },
  build: {
    target: "es2022",
    outDir: "dist",
    emptyOutDir: true,
    // One file on purpose (the window loads it from disk, so its size costs nothing to fetch); stage 13 took it past 1500 kB.
    chunkSizeWarningLimit: 2000,
  },
  test: { environment: "node", include: ["src/**/*.test.ts"] },
});
