import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  envPrefix: ["VITE_", "TAURI_ENV_TARGET_TRIPLE", "TAURI_ENV_DEBUG"],
  build: { target: ["safari15", "chrome105"] },
  server: { watch: { ignored: ["**/src-tauri/**"] } },
});
