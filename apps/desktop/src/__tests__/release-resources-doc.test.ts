// @ts-expect-error Vitest runs in Node; the desktop build intentionally omits Node typings.
import { readFileSync } from "node:fs";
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
