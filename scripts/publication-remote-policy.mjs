// One remote policy for the publication audit and the pre-push hook. This is
// intentionally a spelling check; local paths receive the same object audits
// as public URLs, so a mapped drive or reparse cannot bypass them.
export const expectedPublicRepository = "https://github.com/jcomlabs/code-hangar";

export function canonicalPublicRepositoryUrl(value) {
  const raw = String(value).trim();
  if (!raw || /[\\\u0000-\u0020\u007f?#]/u.test(raw) || raw.includes("::")) return null;
  const scp = /^git@github\.com:([^/:]+)\/([^/:]+?)\/?$/iu.exec(raw);
  if (scp) return sameRepository(scp[1], scp[2]) ? expectedPublicRepository : null;
  let parsed;
  try { parsed = new URL(raw); } catch { return null; }
  if (parsed.search || parsed.hash || parsed.hostname.toLowerCase() !== "github.com" &&
      parsed.hostname.toLowerCase() !== "ssh.github.com") return null;
  const protocol = parsed.protocol.toLowerCase();
  const host = parsed.hostname.toLowerCase();
  if (protocol === "https:") {
    if (host !== "github.com" || parsed.username || parsed.password ||
        (parsed.port && parsed.port !== "443")) return null;
  } else if (protocol === "ssh:") {
    if (parsed.username.toLowerCase() !== "git" || parsed.password ||
        (host === "github.com" && parsed.port && parsed.port !== "22") ||
        (host === "ssh.github.com" && parsed.port !== "443")) return null;
  } else {
    return null;
  }
  if (!/^\/[^/]+\/[^/]+\/?$/u.test(parsed.pathname)) return null;
  const parts = parsed.pathname.split("/").filter(Boolean);
  if (parts.length !== 2 || parts.some((part) => part.includes("%"))) return null;
  return sameRepository(parts[0], parts[1]) ? expectedPublicRepository : null;
}

export function classifyPublicationRemote(value) {
  const raw = String(value).trim();
  if (!raw || /[\u0000-\u0020\u007f]/u.test(raw)) return "network";
  if (canonicalPublicRepositoryUrl(raw)) return "public";
  if (/^[a-z]:[\\/]/iu.test(raw) || /^(?:\.{0,2}|~)[\\/]/u.test(raw) ||
      (raw.startsWith("/") && !raw.startsWith("//")) ||
      (raw.startsWith("\\") && !raw.startsWith("\\\\"))) return "local";
  if (/^file:\/\//iu.test(raw)) {
    try {
      const parsed = new URL(raw);
      return !parsed.username && !parsed.password && !parsed.search && !parsed.hash &&
        (!parsed.hostname || parsed.hostname.toLowerCase() === "localhost") ? "local" : "network";
    } catch { return "network"; }
  }
  if (raw.startsWith("//") || raw.startsWith("\\\\") || /[:@]/u.test(raw)) return "network";
  return "local";
}

function sameRepository(owner, repository) {
  return owner.toLowerCase() === "jcomlabs" &&
    repository.replace(/\.git$/iu, "").toLowerCase() === "code-hangar";
}
