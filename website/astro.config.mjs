// @ts-check
import { defineConfig } from "astro/config";
import starlight from "@astrojs/starlight";

const site = "https://revate.thevalidcreative.com";
const description =
  "Guides and help for Revate, the free screen recorder and editor that keeps everything on your computer.";

/** A sidebar group from page addresses. */
const group = (label, folder, pages, collapsed = false) => ({
  label,
  collapsed,
  items: pages.map((page) => `${folder}/${page}`),
});

export default defineConfig({
  site,
  trailingSlash: "always",
  // Keeps the app's PostCSS settings in the folder above out of this site.
  vite: { css: { postcss: { plugins: [] } } },
  integrations: [
    starlight({
      title: "Revate",
      description,
      logo: { src: "./src/assets/logo.svg", alt: "" },
      favicon: "/favicon.svg",
      social: [{ icon: "github", label: "Revate on GitHub", href: "https://github.com/thevalidcreative/Revate" }],
      customCss: ["@fontsource-variable/inter", "./src/styles/theme.css"],
      components: { ThemeProvider: "./src/components/ThemeProvider.astro" },
      tableOfContents: { minHeadingLevel: 2, maxHeadingLevel: 3 },
      expressiveCode: { themes: ["github-dark", "github-light"], styleOverrides: { borderRadius: "0.6rem" } },
      head: [
        { tag: "meta", attrs: { property: "og:image", content: `${site}/og.png` } },
        { tag: "meta", attrs: { property: "og:image:width", content: "1200" } },
        { tag: "meta", attrs: { property: "og:image:height", content: "630" } },
        { tag: "meta", attrs: { property: "og:image:alt", content: "Revate: record your screen, get a polished video" } },
        { tag: "meta", attrs: { name: "twitter:image", content: `${site}/og.png` } },
        { tag: "meta", attrs: { name: "theme-color", content: "#0a0a0a" } },
      ],
      sidebar: [
        group("Getting started", "start", ["introduction", "requirements", "windows", "macos", "linux", "first-recording", "first-settings"]),
        group("How Revate works", "about", ["overview", "features", "architecture", "privacy"]),
        group("Record", "record", ["screen", "sound-and-webcam", "while-recording", "drawing", "teleprompter", "screenshots", "shortcuts-and-tray", "import", "wayland"]),
        group("Edit", "edit", ["editor", "clips", "zooms", "cursor", "look", "scenes-and-webcam", "sound-and-music", "captions", "callouts"]),
        group("Automate", "automate", ["pacing", "hide-private-details", "voiceover", "translate", "copy-text", "command-line", "ai-assistants"]),
        group("Export and files", "export", ["export", "formats", "guides-and-demos", "scrolling-screenshots", "files"]),
        group("Reference", "reference", ["settings", "keyboard-shortcuts", "best-practices", "build-from-source"]),
        group("Help", "help", ["faq", "troubleshooting", "messages", "known-issues", "support"]),
      ],
    }),
  ],
});
