// Writes the licence texts of everything Code Hangar ships inside its programs.
// The installers place the file beside the app, because most of these licences ask
// for their text to travel with the program and not only with the source.
//
//   node scripts/third-party-licenses.mjs            write the file again
//   node scripts/third-party-licenses.mjs --check    fail if it is not current
//
// It reads the exact locked sources already on this PC and downloads nothing. The
// digest on the first lines is also compared with the lockfiles by an interface test,
// so a changed dependency cannot ship with an old list.
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const root = dirname(dirname(fileURLToPath(import.meta.url)));
const output = join(root, "apps", "desktop", "src-tauri", "THIRD-PARTY-LICENSES.txt");
const target = "x86_64-pc-windows-msvc";
const licenceFile = /^(?:licen[cs]e|copying|copyright|notice|unlicense)/iu;
const text = (path) => readFileSync(path, "utf8").replaceAll("\r\n", "\n").split("\n").map((line) => line.trimEnd()).join("\n").trim();
const cargo = (args) => execFileSync("cargo", [...args, "--locked", "--offline"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28, stdio: ["ignore", "pipe", "inherit"] });

function lockDigest() {
  const crates = [...text(join(root, "Cargo.lock")).matchAll(/^name = "([^"]+)"\nversion = "([^"]+)"\nsource = /gmu)].map(([, name, version]) => `${name} ${version}`);
  const modules = Object.entries(JSON.parse(readFileSync(join(root, "package-lock.json"), "utf8")).packages)
    .filter(([path, entry]) => path.includes("node_modules/") && !entry.dev && !entry.link)
    .map(([path, entry]) => `${path.split("node_modules/").at(-1)} ${entry.version}`);
  return createHash("sha256").update([...crates, ...modules].sort().join("\n")).digest("hex");
}

function shippedCrates() {
  const names = new Set();
  // Every program of both editions with the features of the fuller one, without the
  // research worker (apps/local-model-worker) and the test fixtures, which no installer carries.
  const programs = ["--workspace", "--exclude", "code-hangar-local-model", "--exclude", "hangar-test-fixtures", "--features", "agent_automation"];
  for (const line of cargo(["tree", "-e", "normal", "--target", target, "--prefix", "none", "-f", "{p}", ...programs]).split("\n")) {
    const [name, version = ""] = line.split(" ");
    if (/^v[0-9]/u.test(version)) names.add(`${name} ${version.slice(1)}`);
  }
  return JSON.parse(cargo(["metadata", "--format-version", "1"])).packages.filter(
    // openssl-src is only a build step to Cargo, but it is the OpenSSL that is linked in.
    (entry) => entry.source && (names.has(`${entry.name} ${entry.version}`) || entry.name === "openssl-src"),
  );
}

function component(name, version, licence, link, folder, authors, extra = []) {
  const files = existsSync(folder) ? readdirSync(folder, { withFileTypes: true }) : [];
  const texts = [...files.filter((file) => file.isFile() && licenceFile.test(file.name)).map((file) => join(folder, file.name)), ...extra].map(text).filter(Boolean);
  return { title: `${name} ${version}`, licence: licence || "see its text", link: link || "", authors, texts: [...new Set(texts)] };
}

function components() {
  const crates = shippedCrates().map((entry) => {
    const folder = dirname(entry.manifest_path);
    const extra = { "libsqlite3-sys": ["sqlcipher/LICENSE"], "openssl-src": ["openssl/LICENSE.txt"] }[entry.name] ?? [];
    return component(entry.name, entry.version, entry.license, entry.repository, folder, entry.authors, extra.map((path) => join(folder, path)));
  });
  const lock = JSON.parse(readFileSync(join(root, "package-lock.json"), "utf8"));
  const modules = Object.entries(lock.packages)
    .filter(([path, entry]) => path.includes("node_modules/") && !entry.dev && !entry.link)
    .map(([path, entry]) => {
      const manifest = JSON.parse(readFileSync(join(root, path, "package.json"), "utf8"));
      const repository = typeof manifest.repository === "string" ? manifest.repository : manifest.repository?.url;
      return component(manifest.name, entry.version, manifest.license, repository?.replace(/^git\+/u, ""), join(root, path), []);
    });
  const rust = { title: "The Rust standard library", licence: "MIT OR Apache-2.0", link: "https://github.com/rust-lang/rust", authors: [], texts: [] };
  return [rust, ...[...crates, ...modules].sort((a, b) => (a.title < b.title ? -1 : a.title > b.title ? 1 : 0))];
}

function render() {
  const all = components();
  const standard = Object.fromEntries(["MIT", "Apache-2.0", "MPL-2.0"].map((id) => [id, all.find((entry) => entry.licence === id && entry.texts.length === 1)?.texts[0]]));
  for (const entry of all.filter((candidate) => candidate.texts.length === 0)) {
    // The package names its licence but carries no copy of it.
    const id = ["Apache-2.0", "MPL-2.0", "MIT"].find((candidate) => entry.licence.includes(candidate));
    if (id === "MIT") {
      const permission = standard.MIT?.slice(standard.MIT.indexOf("Permission is hereby granted"));
      if (!permission?.startsWith("Permission")) throw new Error("No MIT text was found to use.");
      entry.texts = [`MIT License\n\nCopyright (c) ${entry.authors.join(", ").replace(/ <[^>]*>/gu, "") || `the ${entry.title.split(" ")[0]} authors`}\n\n${permission}`];
    } else if (id && standard[id]) entry.texts = [standard[id]];
    else throw new Error(`${entry.title} (${entry.licence}) has no licence text and none could be chosen for it.`);
  }
  const groups = new Map();
  for (const entry of all) for (const body of entry.texts) groups.set(body, [...(groups.get(body) ?? []), entry.title]);
  const rule = "=".repeat(78);
  const list = all.map((entry) => `  ${entry.title} | ${entry.licence}${entry.link ? ` | ${entry.link}` : ""}`);
  return [
    "Third-party software in Code Hangar and Code Hangar AI Connector",
    `Lockfile digest: ${lockDigest()}`,
    "",
    "Both apps are built with the components listed here. Each one stays under its own",
    "licence, and the texts follow the list. The source of a component is at the link",
    "beside it; the exact versions are also at https://crates.io and https://www.npmjs.com.",
    "The Microsoft Edge WebView2 Runtime in the installer is under Microsoft's own terms.",
    "",
    ...list,
    ...[...groups].flatMap(([body, titles]) => ["", rule, ...titles.map((title) => `  ${title}`), rule, "", body]),
    "",
  ].join("\n");
}

const rendered = render();
if (process.argv.includes("--check")) {
  if (!existsSync(output) || readFileSync(output, "utf8").replace(/\r\n/gu, "\n") !== rendered) {
    console.error("The third-party licence list is not current. Run: node scripts/third-party-licenses.mjs");
    process.exit(1);
  }
  console.log("The third-party licence list is current.");
} else {
  writeFileSync(output, rendered);
  console.log(`Wrote ${rendered.length} characters.`);
}
