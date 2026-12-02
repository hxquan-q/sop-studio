import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

export default defineConfig({
  base: "./",
  plugins: [react()],
  server: {
    host: "127.0.0.1",
    port: 5179,
    strictPort: true,
    proxy: { "/api": "http://127.0.0.1:3792" },
  },
  build: {
    outDir: "dist-next",
    rollupOptions: { input: "studio-next.html" },
  },
});
