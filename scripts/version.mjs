// Works out the version of the next release from the commits since the last one.
//
//   node scripts/version.mjs next [notes-file]   print it, or nothing without a reason to release
//   node scripts/version.mjs set 1.2.3           put it into the files that hold it
//
// "feat: ..." is a new feature (0.2.0 -> 0.3.0), "feat!: ..." or a line starting
// with BREAKING CHANGE: a big change (1.0.0 -> 2.0.0), and anything else a fix
// (0.2.0 -> 0.2.1). Commits that only touch "docs:", "ci:" or "test:" wait for
// the next one that changes the app.
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";

const git = (...args) => execFileSync("git", args, { encoding: "utf8" }).trim();
const parse = (tag) => /^v(\d+)\.(\d+)\.(\d+)$/.exec(tag)?.slice(1).map(Number);

/** Commits are { subject, body }. Gives null when nothing changed in the app. */
export function plan([major, minor, patch], commits) {
  const kinds = commits.map(({ subject, body }) => {
    const [, type, , breaking] = /^(\w+)(\([^)]*\))?(!)?:/.exec(subject) ?? [];
    if (breaking || /^BREAKING CHANGE/m.test(body)) return "major";
    if (type === "feat") return "minor";
    return ["docs", "ci", "test"].includes(type) ? null : "patch";
  });
  const say = (wanted) =>
    commits
      .filter((_, i) => wanted.includes(kinds[i]))
      .map(({ subject }) => subject.replace(/^\w+(\([^)]*\))?!?:\s*/, ""))
      .map((text) => `- ${text[0].toUpperCase()}${text.slice(1)}`);
  const parts = [["New", say(["major", "minor"])], ["Fixed and improved", say(["patch"])]];
  const notes = parts.filter(([, lines]) => lines.length).map(([title, lines]) => `## ${title}\n\n${lines.join("\n")}\n`);
  // Before 1.0 a big change only raises the middle number, as is usual.
  if (kinds.includes("major") && major > 0) return { version: `${major + 1}.0.0`, notes: notes.join("\n") };
  if (kinds.includes("major") || kinds.includes("minor")) return { version: `${major}.${minor + 1}.0`, notes: notes.join("\n") };
  if (kinds.includes("patch")) return { version: `${major}.${minor}.${patch + 1}`, notes: notes.join("\n") };
  return null;
}

function next(notesFile) {
  const newest = (tags) => tags.split("\n").filter(parse).sort((a, b) => {
    const [x, y] = [parse(a), parse(b)];
    return y[0] - x[0] || y[1] - x[1] || y[2] - x[2];
  })[0];
  // Count from the last release this code contains, but never reuse a number.
  const contained = newest(git("tag", "--merged", "HEAD"));
  const range = contained ? `${contained}..HEAD` : "HEAD";
  const commits = git("log", "--no-merges", "--format=%s%x1f%b%x1e", range)
    .split("\x1e").map((entry) => entry.trim()).filter(Boolean)
    .map((entry) => { const [subject, body = ""] = entry.split("\x1f"); return { subject, body }; });
  const planned = plan(parse(newest(git("tag")) ?? "v0.0.0"), commits);
  if (!planned) return;
  if (notesFile) writeFileSync(notesFile, planned.notes);
  console.log(planned.version);
}

function set(version) {
  if (!/^\d+\.\d+\.\d+$/.test(version ?? "")) throw new Error(`"${version}" is not a version like 1.2.3`);
  const edit = (file, pattern) => {
    const path = new URL(`../${file}`, import.meta.url);
    const text = readFileSync(path, "utf8");
    if (!pattern.test(text)) throw new Error(`no version found in ${file}`);
    writeFileSync(path, text.replace(pattern, `$1${version}$2`));
  };
  edit("package.json", /("version": ")[^"]+(")/);
  edit("src-tauri/tauri.conf.json", /("version": ")[^"]+(")/);
  edit("src-tauri/Cargo.toml", /(^version = ")[^"]+(")/m);
  edit("src-tauri/Cargo.lock", /(name = "revate"\r?\nversion = ")[^"]+(")/);
}

const [command, value] = process.argv.slice(2);
if (command === "next") next(value);
if (command === "set") set(value);
