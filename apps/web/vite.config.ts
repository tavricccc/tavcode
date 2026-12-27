import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";
import path from "node:path";

const daemonTarget = process.env.TAVCODE_DAEMON_URL || "http://127.0.0.1:4380";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      "@": path.resolve(__dirname, "src"),
      "@tavcode/shared": path.resolve(__dirname, "../../packages/shared/src/index.ts"),
    },
  },
  server: {
    port: 5173,
    host: true,
    proxy: {
      "/api": {
        target: daemonTarget,
        changeOrigin: true,
      },
      "/mcp": {
        target: daemonTarget,
        changeOrigin: true,
      },
      "/ws": {
        target: daemonTarget.replace(/^http/, "ws"),
        ws: true,
        changeOrigin: true,
      },
    },
  },
  build: {
    outDir: "dist",
    sourcemap: false,
    // Keep the runtime cached across app-only PWA updates.
    rollupOptions: {
      output: { manualChunks: { react: ["react", "react-dom", "react-dom/client"] } },
    },
    emptyOutDir: true,
  },
});
