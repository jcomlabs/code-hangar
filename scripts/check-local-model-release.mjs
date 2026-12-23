import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

export function qualificationFailures(catalog) {
  const failures = [];
  for (const profile of ["Basic", "Balanced", "Extended"]) {
    const matches = catalog.filter((pack) => pack.profile === profile);
    if (matches.length !== 1) { failures.push(`${profile}: missing or duplicate catalog entry`); continue; }
    const pack = matches[0];
    if (!pack.calibration?.qualified || !pack.calibration?.evaluationId) failures.push(`${profile}: model evaluation has not passed`);
    if (!(pack.measuredRamBytes > 0) || !(pack.measuredP95Ms > 0)) failures.push(`${profile}: native resource measurements are missing`);
    if (profile === "Basic" && pack.measuredP95Ms > 2000) failures.push("Basic: measured P95 exceeds the 2 second target");
  }
  if (catalog.length !== 3) failures.push("Exactly three official profiles are required");
  return failures;
}

if (process.argv.includes("--self-test")) {
  const ready = ["Basic", "Balanced", "Extended"].map((profile) => ({ profile, calibration: { qualified: true, evaluationId: "synthetic-only" }, measuredRamBytes: 1, measuredP95Ms: 100 }));
  if (qualificationFailures(ready).length) throw new Error("Qualified fixture rejected");
  ready[0].calibration.qualified = false;
  if (!qualificationFailures(ready).some((failure) => failure.includes("Basic: model evaluation"))) throw new Error("Unqualified Basic accepted");
  console.log("Model qualification release-gate tests passed.");
} else {
  const catalog = JSON.parse(readFileSync(fileURLToPath(new URL("../crates/hangar-intelligence/resources/catalog.json", import.meta.url)), "utf8"));
  const failures = qualificationFailures(catalog);
  if (failures.length) { console.error(`Local-intelligence release blocked:\n${failures.map((failure) => `- ${failure}`).join("\n")}`); process.exitCode = 2; }
  else console.log("Model qualification passed. Artifact signing and native installer acceptance remain separate gates.");
}
