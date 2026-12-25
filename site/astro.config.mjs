import { defineConfig } from "astro/config";
import tailwindcss from "@tailwindcss/vite";

export default defineConfig({
  site: "https://tailvita.liambsullivan.com",
  devToolbar: { enabled: false },
  vite: { plugins: [tailwindcss()] },
});
