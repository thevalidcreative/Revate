// Download the FFmpeg tools that ship inside the Windows and macOS apps.
// Linux packages use the distribution's own FFmpeg.
// Usage: node scripts/fetch-ffmpeg.mjs [rust-target-triple]
import { createHash } from "node:crypto";
import { execFileSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gunzipSync } from "node:zlib";

const JELLYFIN = "https://github.com/jellyfin/jellyfin-ffmpeg/releases/download/v7.1.3-1/jellyfin-ffmpeg_7.1.3-1_portable";
const STATIC = "https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1";

// All of these are GPL builds without "nonfree" parts, so they may be passed on.
const SOURCES = {
  "aarch64-apple-darwin": [
    { url: `${JELLYFIN}_macarm64-gpl.tar.xz`, sha256: "676b1c91e0684c5e8e21ebd1c15403a6175183b99909a8994ad0b743b8a8cd98" },
  ],
  "x86_64-apple-darwin": [
    { url: `${JELLYFIN}_mac64-gpl.tar.xz`, sha256: "0da2f6beb902ddc0c04ec2433f8306a6f59db653d71b6858395d81a9339d62fa" },
  ],
  "x86_64-pc-windows-msvc": [
    { tool: "ffmpeg", url: `${STATIC}/ffmpeg-win32-x64.gz`, sha256: "8883a3dffbd0a16cf4ef95206ea05283f78908dbfb118f73c83f4951dcc06d77" },
    { tool: "ffprobe", url: `${STATIC}/ffprobe-win32-x64.gz`, sha256: "f309e6223ad89d2fe54bccd420a7709b66fd27540674e92309578ed491a43c8d" },
  ],
};
const HOSTS = {
  "darwin-arm64": "aarch64-apple-darwin",
  "darwin-x64": "x86_64-apple-darwin",
  "win32-x64": "x86_64-pc-windows-msvc",
};

const target = process.argv[2] || HOSTS[`${process.platform}-${process.arch}`];
const sources = SOURCES[target];
if (!sources) {
  console.log("No bundled FFmpeg for this system; using the installed one.");
  process.exit(0);
}

const folder = join(dirname(fileURLToPath(import.meta.url)), "../src-tauri/binaries");
const suffix = target.includes("windows") ? ".exe" : "";
const place = (tool) => join(folder, `${tool}-${target}${suffix}`);
if (["ffmpeg", "ffprobe"].every((tool) => existsSync(place(tool)))) process.exit(0);
mkdirSync(folder, { recursive: true });

/** Servers now and then cut a connection or are busy, so ask a few times. */
async function download(url, attempts = 5) {
  for (let attempt = 1; ; attempt++) {
    let problem;
    try {
      const reply = await fetch(url);
      if (reply.ok) return Buffer.from(await reply.arrayBuffer());
      problem = new Error(`${url} answered ${reply.status}`);
      // Asking again does not help when the file is not there.
      if (reply.status < 500 && reply.status !== 429) attempt = attempts;
    } catch (error) {
      problem = error;
    }
    if (attempt >= attempts) throw problem;
    console.log(`${problem.cause?.message ?? problem.message}; trying again`);
    await new Promise((done) => setTimeout(done, 2000 * attempt));
  }
}

for (const { tool, url, sha256 } of sources) {
  console.log(`Downloading ${url}`);
  const bytes = await download(url);
  const actual = createHash("sha256").update(bytes).digest("hex");
  if (actual !== sha256) throw new Error(`${url} has checksum ${actual}, expected ${sha256}`);
  if (tool) {
    writeFileSync(place(tool), gunzipSync(bytes), { mode: 0o755 });
    continue;
  }
  const work = mkdtempSync(join(folder, "unpack-"));
  writeFileSync(join(work, "tools.tar.xz"), bytes);
  execFileSync("tar", ["-xf", "tools.tar.xz"], { cwd: work });
  for (const name of ["ffmpeg", "ffprobe"]) {
    chmodSync(join(work, name), 0o755);
    renameSync(join(work, name), place(name));
  }
  rmSync(work, { recursive: true });
}
