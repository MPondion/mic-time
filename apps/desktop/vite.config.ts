import react from "@vitejs/plugin-react";
import { defineConfig } from "vitest/config";

export default defineConfig({
  plugins: [react()],
  server: { port: 5183, strictPort: true },
  // WebView2 updates itself, so no old browsers.
  // Fonts stay files: the panel may not load data: addresses.
  build: { target: "es2022", assetsInlineLimit: 0 },
  test: { environment: "jsdom" },
});
