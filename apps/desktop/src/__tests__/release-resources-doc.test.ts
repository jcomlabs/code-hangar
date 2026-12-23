// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { createHash } from "node:crypto";
import { describe, expect, it } from "vitest";

// Packaging contract checks run directly against the shipping script.
const repository = (file: string) => readFileSync(new URL(`../../../../${file}`, import.meta.url), "utf8") as string;
const script = repository("scripts/packaging-common.ps1");

describe("release packaging contracts", () => {
  it("names the receipt schema the script writes, and no other", () => {
    const schema = /\$script:CodeHangarSigningReceiptSchema = "([^"]+)"/.exec(script)?.[1];
    expect(schema).toMatch(/^codehangar\/signing-preparation\/\d+$/);
  });

  it("describes the recorded source commit and the isolated snapshot both steps require", () => {
    const dispatcher = script.slice(
      script.indexOf("function Invoke-CodeHangarReleasePackaging"),
      script.indexOf("function Invoke-PackagingCommonSelfTest"),
    );
    const prepare = script.slice(
      script.indexOf("function Invoke-CodeHangarPrepareSigning"),
      script.indexOf("function Invoke-CodeHangarBundleSigned"),
    );
    const bundle = script.slice(
      script.indexOf("function Invoke-CodeHangarBundleSigned"),
      script.indexOf("function Invoke-CodeHangarReleasePackaging"),
    );

    expect(script).toContain("source_commit = $SourceCommit");
    expect(dispatcher).toContain("Get-CodeHangarCleanSourceCommit `");
    expect(dispatcher).toContain('-Label "$Edition release snapshot capture" `');
    expect(dispatcher).toContain("-GitExecutable $snapshotGit");
    expect(dispatcher).toContain("New-CodeHangarReleaseSourceSnapshot");
    expect(dispatcher).toContain("Initialize-CodeHangarReleaseSourceDependencies");
    expect(dispatcher).toContain("Initialize-CodeHangarReleaseBuildInputCustody");
    expect(dispatcher).toContain("Close-CodeHangarReleaseBuildInputCustody");
    expect(dispatcher).toContain("$cargoConfigCustody = $buildInputCustody.CargoConfigCustody");
    expect(dispatcher).toContain("Assert-CodeHangarReleaseBuildInputCustodyState");
    expect(dispatcher).toContain("Open-CodeHangarReleaseToolchainCustody");
    expect(dispatcher).toContain("Close-CodeHangarReleaseToolchainCustody");
    expect(dispatcher).toContain("-ToolchainCustody $toolchainCustody");
    expect(prepare).toContain("Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $SourceSnapshot");
    expect(bundle).toContain("Assert-CodeHangarReleaseSourceSnapshotState -Snapshot $SourceSnapshot");
    expect(prepare).toContain("Assert-CodeHangarCargoConfigChainCustodyState");
    expect(bundle).toContain("Assert-CodeHangarCargoConfigChainCustodyState");
    expect(prepare).toContain("Assert-CodeHangarReleaseToolchainCustodyState");
    expect(bundle).toContain("Assert-CodeHangarReleaseToolchainCustodyState");
    expect(prepare).not.toContain("Get-CodeHangarCleanSourceCommit");
    expect(bundle).not.toContain("Get-CodeHangarCleanSourceCommit");
    expect(script).toContain("@('status', '--porcelain=v1', '--untracked-files=all')");
  });

  it("ships the licence texts of the exact components in the lockfiles", () => {
    const file = "THIRD-PARTY-LICENSES.txt";
    for (const edition of ["local", "connector"]) {
      const overlay = JSON.parse(repository(`apps/desktop/src-tauri/tauri.release-${edition}.conf.json`));
      expect(overlay.bundle.resources[file]).toBe(file);
    }
    const crates = [...repository("Cargo.lock").replace(/\r\n/gu, "\n").matchAll(/^name = "([^"]+)"\nversion = "([^"]+)"\nsource = /gmu)]
      .map(([, name, version]) => `${name} ${version}`);
    const lock = JSON.parse(repository("package-lock.json")) as { packages: Record<string, { version?: string; dev?: boolean; link?: boolean }> };
    const modules = Object.entries(lock.packages)
      .filter(([path, entry]) => path.includes("node_modules/") && !entry.dev && !entry.link)
      .map(([path, entry]) => `${path.split("node_modules/").at(-1)} ${entry.version}`);
    const digest = createHash("sha256").update([...crates, ...modules].sort().join("\n")).digest("hex");
    const notices = repository(`apps/desktop/src-tauri/${file}`);
    // Stale: run node scripts/third-party-licenses.mjs
    expect(notices).toContain(`Lockfile digest: ${digest}`);
    for (const name of ["react", "react-dom", "lucide-react", "tauri", "libsqlite3-sys", "openssl-src"]) {
      expect(notices).toMatch(new RegExp(`^  ${name} \\d`, "mu"));
    }
  });

  it("documents and enforces generated hook and override custody", () => {
    expect(script).toContain("Open-CodeHangarGeneratedPackagingInputCustody");
    expect(script).toContain("Assert-CodeHangarGeneratedPackagingInputCustodyState");
    expect(script).toContain("generated_packaging_inputs = $GeneratedPackagingInputEvidence");
    expect(script).toContain("Expand-CodeHangarReleaseSourceArchiveFromLockedStream");
    expect(script).not.toContain("[System.IO.Compression.ZipFile]::ExtractToDirectory($archivePath");
  });

  it("documents the semantically validated JEV build and QA-root contracts", () => {
    expect(script).toContain("codehangar/jev-live-smoke-receipt/4");
    expect(script).toContain("codehangar/jev-live-smoke-verification/2");
    expect(script).toContain("codehangar/qa-validation-receipt/3");
    expect(script).toContain("codehangar/jev-isolated-build/1");
    expect(script).toContain("ExpectedJevLiveReceiptSha256");
    expect(script).toContain("The JEV live receipt isolated build contract SHA-256 is invalid.");
  });
});
