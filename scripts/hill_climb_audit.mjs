#!/usr/bin/env node
/**
 * Aetheria Autonomous Hill-Climbing Audit & Project QA Grader.
 * Zero external dependencies — deterministic static inspection across Rubrics v1–v6.
 *
 * Flags:
 *   --json                         Emit machine-readable JSON scorecard
 *   --rubric <1|2|3|4|5|6>         Select rubric version (defaults to ledger.rubric_version ?? 1)
 *   --promote-v2                   Promote ledger to Rubric v2 (requires Rubric v1 == 100.00)
 *   --promote-v3                   Promote ledger to Rubric v3 (requires v1 == 100.00 & v2 == 100.00)
 *   --promote-v4                   Promote ledger to Rubric v4 (requires v1, v2 & v3 == 100.00)
 *   --promote-v5                   Promote ledger to Rubric v5 (requires v1, v2, v3 & v4 == 100.00)
 *   --promote-v6                   Promote ledger to Rubric v6 (requires v1–v5 == 100.00)
 *   --record-baseline              Write Spin 0 to docs/hill-climb/ledger.json & spin-00-baseline.md
 *   --record-spin <N>              Append Spin <N> to docs/hill-climb/ledger.json & spin-0N.md
 *   --summary "<text>"             Summary text for --record-spin / --promote-*
 *   --strict-boundaries            Exit non-zero on dependency boundary or manifest violations
 */

import { entryRubricVersion, readLedger, recordEntry, renderScorecardText } from "./hill_climb/report.mjs";
import { evaluateRubricV1 } from "./hill_climb/rubric_v1.mjs";
import { evaluateRubricV2 } from "./hill_climb/rubric_v2.mjs";
import { evaluateRubricV3 } from "./hill_climb/rubric_v3.mjs";
import { evaluateRubricV4 } from "./hill_climb/rubric_v4.mjs";
import { evaluateRubricV5 } from "./hill_climb/rubric_v5.mjs";
import { evaluateRubricV6 } from "./hill_climb/rubric_v6.mjs";
import { round2, scanRepository } from "./hill_climb/scanner.mjs";

function auditRepository(rubricVersion = 1) {
  const ctx = scanRepository();
  const rawPillars =
    rubricVersion === 6
      ? evaluateRubricV6(ctx)
      : rubricVersion === 5
        ? evaluateRubricV5(ctx)
        : rubricVersion === 4
          ? evaluateRubricV4(ctx)
          : rubricVersion === 3
            ? evaluateRubricV3(ctx)
            : rubricVersion === 2
              ? evaluateRubricV2(ctx)
              : evaluateRubricV1(ctx);

  const pillars = rawPillars.map((p) => ({
    ...p,
    earned: round2(p.checks.reduce((acc, c) => acc + c.earned, 0)),
  }));

  const totalEarned = round2(pillars.reduce((acc, p) => acc + p.earned, 0));
  const totalMax = round2(pillars.reduce((acc, p) => acc + p.max, 0));

  const nextQueue = [];
  for (const p of pillars) {
    for (const c of p.checks) {
      const gap = round2(c.points - c.earned);
      if (gap > 0) {
        nextQueue.push({ pillar: p.id, id: c.id, gap, label: c.label, hint: c.hint });
      }
    }
  }
  nextQueue.sort((a, b) => b.gap - a.gap || a.pillar - b.pillar || a.id.localeCompare(b.id));

  return {
    rubricVersion,
    timestamp: new Date().toISOString(),
    score: totalEarned,
    maxScore: totalMax,
    pillars,
    qa: {
      totalProdFiles: ctx.prodFiles.length,
      overTargetCount: ctx.overTargetFiles.length,
      overWarnCount: ctx.overWarnFiles.length,
      severeCount: ctx.severeFiles.length,
      scriptsOverTargetCount: ctx.scriptsOverTarget.length,
      excessLoc: ctx.excessLoc,
      worstFile: ctx.prodFiles[0] ?? null,
      singleFileMonolithCrates: ctx.singleFileMonolithCrates,
      boundaryViolations: ctx.boundaryViolations,
      unusedWsDeps: ctx.unusedWsDeps,
      topFiles: ctx.prodFiles.slice(0, 15),
    },
    nextQueue: nextQueue.slice(0, 10),
  };
}

function outputAndCheck(report, asJson, strictBoundaries) {
  if (asJson) {
    console.log(JSON.stringify(report, null, 2));
  } else {
    console.log(renderScorecardText(report));
  }
  if (
    strictBoundaries &&
    (report.qa.boundaryViolations.length > 0 || report.qa.unusedWsDeps.length > 0)
  ) {
    console.error("STRICT BOUNDARY CHECK FAILED");
    process.exit(1);
  }
}

function main() {
  const args = process.argv.slice(2);
  const asJson = args.includes("--json");
  const strictBoundaries = args.includes("--strict-boundaries");
  const recordBaseline = args.includes("--record-baseline");
  const promoteV2 = args.includes("--promote-v2");
  const promoteV3 = args.includes("--promote-v3");
  const promoteV4 = args.includes("--promote-v4");
  const promoteV5 = args.includes("--promote-v5");
  const promoteV6 = args.includes("--promote-v6");

  const ledger = readLedger();
  const rubricIdx = args.indexOf("--rubric");
  let rubricVersion = typeof ledger.rubric_version === "number" ? ledger.rubric_version : 1;
  if (rubricIdx >= 0) {
    const rawRubric = args[rubricIdx + 1];
    const parsed = Number.parseInt(rawRubric, 10);
    if (![1, 2, 3, 4, 5, 6].includes(parsed) || String(parsed) !== String(rawRubric)) {
      console.error(`Invalid --rubric value: ${rawRubric ?? "(missing)"}. Expected 1, 2, 3, 4, 5, or 6.`);
      process.exit(1);
    }
    rubricVersion = parsed;
  }

  const spinIdx = args.indexOf("--record-spin");
  const recordSpin = spinIdx >= 0 ? Number.parseInt(args[spinIdx + 1], 10) : null;
  const summaryIdx = args.indexOf("--summary");
  const summary = summaryIdx >= 0 ? (args[summaryIdx + 1] ?? "") : "";

  if (promoteV2) {
    if (ledger.rubric_version >= 2 || ledger.spins.some((s) => entryRubricVersion(s) >= 2)) {
      console.error("PROMOTE V2 REFUSED: ledger is already at Rubric v2 or higher.");
      process.exit(1);
    }
    const v1Report = auditRepository(1);
    if (
      round2(v1Report.score) !== 100.0 ||
      v1Report.qa.boundaryViolations.length > 0 ||
      v1Report.qa.unusedWsDeps.length > 0
    ) {
      console.error(`PROMOTE V2 REFUSED: Rubric v1 must be 100.00 (currently ${v1Report.score.toFixed(2)}).`);
      process.exit(1);
    }
    const nextSpin = ledger.spins.reduce((max, s) => Math.max(max, s.spin), -1) + 1;
    const report = auditRepository(2);
    const out = recordEntry(nextSpin, summary || `Spin ${nextSpin}: promote Rubric v2 baseline`, report, 2, 2);
    console.log(`Promoted to Rubric v2 at Spin ${nextSpin}: ${out.ledgerPath}, ${out.spinPath}`);
    outputAndCheck(report, asJson, strictBoundaries);
    return;
  }

  if (promoteV3) {
    if (ledger.rubric_version >= 3 || ledger.spins.some((s) => entryRubricVersion(s) >= 3)) {
      console.error("PROMOTE V3 REFUSED: ledger is already at Rubric v3 or higher.");
      process.exit(1);
    }
    const v1Report = auditRepository(1);
    const v2Report = auditRepository(2);
    if (round2(v1Report.score) !== 100.0 || round2(v2Report.score) !== 100.0) {
      console.error(
        `PROMOTE V3 REFUSED: v1 (${v1Report.score.toFixed(2)}) and v2 (${v2Report.score.toFixed(2)}) must both equal 100.00.`,
      );
      process.exit(1);
    }
    const nextSpin = ledger.spins.reduce((max, s) => Math.max(max, s.spin), -1) + 1;
    const report = auditRepository(3);
    const out = recordEntry(nextSpin, summary || `Spin ${nextSpin}: promote Rubric v3 baseline`, report, 3, 3);
    console.log(`Promoted to Rubric v3 at Spin ${nextSpin}: ${out.ledgerPath}, ${out.spinPath}`);
    outputAndCheck(report, asJson, strictBoundaries);
    return;
  }

  if (promoteV4) {
    if (ledger.rubric_version >= 4 || ledger.spins.some((s) => entryRubricVersion(s) >= 4)) {
      console.error("PROMOTE V4 REFUSED: ledger is already at Rubric v4 or higher.");
      process.exit(1);
    }
    const v1Report = auditRepository(1);
    const v2Report = auditRepository(2);
    const v3Report = auditRepository(3);
    if (
      round2(v1Report.score) !== 100.0 ||
      round2(v2Report.score) !== 100.0 ||
      round2(v3Report.score) !== 100.0 ||
      v3Report.qa.boundaryViolations.length > 0 ||
      v3Report.qa.unusedWsDeps.length > 0
    ) {
      console.error(
        `PROMOTE V4 REFUSED: v1 (${v1Report.score.toFixed(2)}), v2 (${v2Report.score.toFixed(2)}), and v3 (${v3Report.score.toFixed(2)}) must all equal 100.00 with zero boundary/unused-dep violations.`,
      );
      process.exit(1);
    }
    const nextSpin = ledger.spins.reduce((max, s) => Math.max(max, s.spin), -1) + 1;
    const report = auditRepository(4);
    const out = recordEntry(nextSpin, summary || `Spin ${nextSpin}: promote Rubric v4 baseline`, report, 4, 4);
    console.log(`Promoted to Rubric v4 at Spin ${nextSpin}: ${out.ledgerPath}, ${out.spinPath}`);
    outputAndCheck(report, asJson, strictBoundaries);
    return;
  }

  if (promoteV5) {
    if (ledger.rubric_version >= 5 || ledger.spins.some((s) => entryRubricVersion(s) >= 5)) {
      console.error("PROMOTE V5 REFUSED: ledger is already at Rubric v5 or higher.");
      process.exit(1);
    }
    const v1Report = auditRepository(1);
    const v2Report = auditRepository(2);
    const v3Report = auditRepository(3);
    const v4Report = auditRepository(4);
    if (
      round2(v1Report.score) !== 100.0 ||
      round2(v2Report.score) !== 100.0 ||
      round2(v3Report.score) !== 100.0 ||
      round2(v4Report.score) !== 100.0 ||
      v4Report.qa.boundaryViolations.length > 0 ||
      v4Report.qa.unusedWsDeps.length > 0
    ) {
      console.error(
        `PROMOTE V5 REFUSED: v1 (${v1Report.score.toFixed(2)}), v2 (${v2Report.score.toFixed(2)}), v3 (${v3Report.score.toFixed(2)}), and v4 (${v4Report.score.toFixed(2)}) must all equal 100.00 with zero boundary/unused-dep violations.`,
      );
      process.exit(1);
    }
    const nextSpin = ledger.spins.reduce((max, s) => Math.max(max, s.spin), -1) + 1;
    const report = auditRepository(5);
    const out = recordEntry(nextSpin, summary || `Spin ${nextSpin}: promote Rubric v5 baseline`, report, 5, 5);
    console.log(`Promoted to Rubric v5 at Spin ${nextSpin}: ${out.ledgerPath}, ${out.spinPath}`);
    outputAndCheck(report, asJson, strictBoundaries);
    return;
  }

  if (promoteV6) {
    if (ledger.rubric_version >= 6 || ledger.spins.some((s) => entryRubricVersion(s) >= 6)) {
      console.error("PROMOTE V6 REFUSED: ledger is already at Rubric v6 or higher.");
      process.exit(1);
    }
    const v1Report = auditRepository(1);
    const v2Report = auditRepository(2);
    const v3Report = auditRepository(3);
    const v4Report = auditRepository(4);
    const v5Report = auditRepository(5);
    if (
      round2(v1Report.score) !== 100.0 ||
      round2(v2Report.score) !== 100.0 ||
      round2(v3Report.score) !== 100.0 ||
      round2(v4Report.score) !== 100.0 ||
      round2(v5Report.score) !== 100.0 ||
      v5Report.qa.boundaryViolations.length > 0 ||
      v5Report.qa.unusedWsDeps.length > 0
    ) {
      console.error(
        `PROMOTE V6 REFUSED: v1 (${v1Report.score.toFixed(2)}), v2 (${v2Report.score.toFixed(2)}), v3 (${v3Report.score.toFixed(2)}), v4 (${v4Report.score.toFixed(2)}), and v5 (${v5Report.score.toFixed(2)}) must all equal 100.00 with zero boundary/unused-dep violations.`,
      );
      process.exit(1);
    }
    const nextSpin = ledger.spins.reduce((max, s) => Math.max(max, s.spin), -1) + 1;
    const report = auditRepository(6);
    const out = recordEntry(nextSpin, summary || `Spin ${nextSpin}: promote Rubric v6 baseline`, report, 6, 6);
    console.log(`Promoted to Rubric v6 at Spin ${nextSpin}: ${out.ledgerPath}, ${out.spinPath}`);
    outputAndCheck(report, asJson, strictBoundaries);
    return;
  }

  const report = auditRepository(rubricVersion);
  if (recordBaseline) {
    const out = recordEntry(0, "Spin 0 baseline audit before autonomous hill-climbing", report, rubricVersion);
    console.log(`Recorded baseline: ${out.ledgerPath}, ${out.spinPath}`);
  } else if (recordSpin !== null && Number.isFinite(recordSpin)) {
    const out = recordEntry(recordSpin, summary || `Spin ${recordSpin}`, report, rubricVersion);
    console.log(`Recorded spin ${recordSpin}: ${out.ledgerPath}, ${out.spinPath}`);
  }

  outputAndCheck(report, asJson, strictBoundaries);
}

main();
