import fs from "node:fs";
import path from "node:path";

const root = process.cwd();
const guardSources = new Set([
  "scripts/check-direct-outbound.mjs",
  "scripts/check-no-forbidden-code.mjs",
  "scripts/check-no-outbound-deps.mjs",
].map((name) => path.normalize(name)));
const sourceExtensions = new Set([".rs", ".ts", ".tsx", ".js", ".mjs", ".c", ".cc", ".cpp", ".h", ".hpp"]);
const scriptExtensions = new Set([".ps1", ".cmd", ".bat", ".sh"]);

// These are direct transport entry points. The ordinary dependency-tree check
// cannot see OS APIs, FFI, or commands launched by an installer/script.
const rules = [
  { name: "WinHTTP", pattern: /\b(?:WinHttp(?:Open|Connect|SendRequest|ReceiveResponse|ReadData|WriteData|OpenRequest)|winhttp\.dll)\b/iu },
  { name: "WinINet", pattern: /\b(?:(?:Internet(?:Open|Connect|ReadFile|WriteFile|OpenUrl)|Http(?:OpenRequest|SendRequest))(?:W|A)?|wininet\.dll)\b/iu },
  { name: "URLMon", pattern: /\b(?:(?:URLDownloadToFile|URLOpenStream)(?:W|A)?|urlmon\.dll)\b/iu },
  { name: "DNS", pattern: /\b(?:DnsQuery(?:_W|_A|W|A)?|DnsGetHostName_W|GetAddrInfo(?:W|A)?|getaddrinfo)\s*(?:\(|\b)/iu },
  { name: "socket client", pattern: /\b(?:TcpStream|UdpSocket|Socket\.Connect|Socket::connect|System\.Net\.Sockets|socket\s*\()/iu },
  // Code Hangar has no TCP/UDP server surface. Tests that need sockets must bind an explicit
  // loopback literal so they cannot trigger a Windows Firewall exception or accept LAN traffic.
  { name: "non-loopback listener", pattern: /\b(?:TcpListener|UdpSocket)::bind\s*\(\s*(?!["'`](?:127\.0\.0\.1|\[::1\]|localhost):)/iu },
  { name: "PowerShell network command", pattern: /\b(?:Invoke-(?:WebRequest|RestMethod|Expression)|Start-BitsTransfer|New-Object\s+(?:System\.)?Net\.WebClient|\[System\.Net\.WebClient\]|Download(?:String|File|Data)\s*\()/iu },
  { name: "downloader command", scope: "script", pattern: /(?:^|[\s"'`&;(|])(?:curl|wget|bitsadmin|certutil)(?:\.exe)?\s+(?:https?:|[-/]|\w)/imu },
  { name: "downloader process launch", scope: "source", pattern: /\b(?:Command::new|spawnSync|spawn|execFileSync|execFile)\s*\(\s*["'`](?:curl|wget|bitsadmin|certutil)(?:\.exe)?["'`]/iu },
  { name: "remote Git command", scope: "script", pattern: /(?:^|[\s"'`&;(|])git(?:\.exe)?\s+(?:fetch|pull|push|clone)\b/imu },
  { name: "PowerShell process launch", pattern: /\b(?:Command::new|spawnSync|spawn|execFileSync|execFile)\s*\(\s*["'`](?:powershell|pwsh)(?:\.exe)?["'`]/iu },
];

// The controlled checks feature runs explicitly selected local PowerShell
// diagnostics with user consent. Keep that one reviewed launch outside the
// general process-launch ban; network cmdlets and OS transport APIs are still
// prohibited there.
const localPowerShellLauncher = path.normalize("crates/hangar-api/src/controlled_checks.rs");

function filesBelow(directory, out = []) {
  if (!fs.existsSync(directory)) return out;
  for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
    if (["node_modules", "target", "dist", ".git"].includes(entry.name)) continue;
    const full = path.join(directory, entry.name);
    if (entry.isDirectory()) filesBelow(full, out);
    else if (entry.isFile()) out.push(full);
  }
  return out;
}

function executableLines(text, extension) {
  if (extension === ".ps1" || extension === ".sh") {
    return text.split(/\r?\n/u).filter((line) => !/^\s*#/u.test(line)).join("\n");
  }
  if (extension === ".cmd" || extension === ".bat") {
    return text.split(/\r?\n/u).filter((line) => !/^\s*(?:rem\b|::)/iu.test(line)).join("\n");
  }
  return text;
}

function violations(rel, text) {
  const extension = path.extname(rel).toLowerCase();
  if (!sourceExtensions.has(extension) && !scriptExtensions.has(extension) && rel !== path.normalize(".githooks/pre-push")) return [];
  const code = executableLines(text, extension);
  const found = [];
  for (const rule of rules) {
    if (rule.scope === "script" && !scriptExtensions.has(extension) && rel !== path.normalize(".githooks/pre-push")) continue;
    if (rule.scope === "source" && !sourceExtensions.has(extension)) continue;
    if (rule.name === "PowerShell process launch" && rel === localPowerShellLauncher) continue;
    // This packaging validator rejects the same token in its NSIS template.
    // Strip only the reviewed deny expression; another use still fails.
    const candidate = rel === path.normalize("scripts/packaging-preflight.mjs") && rule.name === "PowerShell network command"
      ? code.replace("/Invoke-WebRequest/i", "").replace("/Start-BitsTransfer/i", "")
      : code;
    if (rule.pattern.test(candidate)) found.push(rule.name);
  }
  return found;
}

// Mutation fixtures use the same detector as the repository walk. Every rule
// must reject its own independent planted source, including script extensions.
const mutations = [
  ["crates/synthetic/src/lib.rs", 'unsafe { WinHttpOpen(agent, 0, 0, 0, 0); }', "WinHTTP"],
  ["crates/synthetic/src/lib.rs", 'unsafe { InternetOpenW(agent, 0, 0, 0, 0); }', "WinINet"],
  ["crates/synthetic/src/lib.rs", 'unsafe { URLDownloadToFileW(0, url, file, 0, 0); }', "URLMon"],
  ["crates/synthetic/src/lib.rs", 'unsafe { DnsQuery_W(name, 1, 0, 0, 0, 0); }', "DNS"],
  ["crates/synthetic/src/lib.rs", 'std::net::TcpStream::connect(addr)', "socket client"],
  ["crates/synthetic/src/lib.rs", 'std::net::TcpListener::bind((adapter_ip, 0))', "non-loopback listener"],
  ["crates/synthetic/src/lib.rs", 'std::net::TcpListener::bind("0.0.0.0:0")', "non-loopback listener"],
  ["scripts/synthetic.ps1", 'Invoke-WebRequest -Uri https://example.invalid', "PowerShell network command"],
  ["scripts/synthetic.cmd", 'curl.exe https://example.invalid', "downloader command"],
  ["crates/synthetic/src/lib.rs", 'Command::new("curl.exe").arg("https://example.invalid")', "downloader process launch"],
  ["scripts/synthetic.bat", 'bitsadmin /transfer x https://example.invalid out', "downloader command"],
  ["scripts/synthetic.sh", 'git fetch origin main', "remote Git command"],
  ["crates/synthetic/src/lib.rs", 'Command::new("powershell.exe").arg("-Command")', "PowerShell process launch"],
];
for (const [rel, source, expected] of mutations) {
  if (!violations(path.normalize(rel), source).includes(expected)) {
    throw new Error(`Direct outbound guard failed its ${expected} mutation fixture.`);
  }
}
if (violations(path.normalize("scripts/quiet.ps1"), "# Invoke-WebRequest -Uri https://example.invalid\nWrite-Output 'offline'").length) {
  throw new Error("Direct outbound guard treated a PowerShell comment as an outbound command.");
}

const inspected = ["apps", "crates", "scripts", ".githooks"].flatMap((directory) => filesBelow(path.join(root, directory)));
for (const file of inspected) {
  const rel = path.normalize(path.relative(root, file));
  if (guardSources.has(rel)) continue;
  const found = violations(rel, fs.readFileSync(file, "utf8"));
  if (found.length) throw new Error(`${rel} contains direct outbound surface: ${found.join(", ")}`);
}
console.log("No direct OS transport or downloader/remote Git launch found in shipped source and scripts; mutation fixtures passed.");
