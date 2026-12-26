import fs from "node:fs";
import path from "node:path";
import { ROOT, SEVERE_LOC, TARGET_LOC, WARN_LOC } from "./constants.mjs";
import { rel, round2 } from "./scanner.mjs";

export function readLedger() {
  const ledgerPath = path.join(ROOT, "docs", "hill-climb", "ledger.json");
  let ledger = { rubric_version: 1, max_score: 100.0, spins: [] };
  if (fs.existsSync(ledgerPath)) {
    ledger = JSON.parse(fs.readFileSync(ledgerPath, "utf8"));
  }
  if (!Array.isArray(ledger.spins)) {
    ledger.spins = [];
  }
  return ledger;
}

export function entryRubricVersion(entry) {
  return typeof entry?.rubricVersion === "number" ? entry.rubricVersion : 1;
}

export function renderScorecardText(report) {
  const lines = [];
  lines.push(
    `Aetheria Hill-Climb Scorecard (Rubric v${report.rubricVersion}): ${report.score.toFixed(2)} / ${report.maxScore.toFixed(2)}`,
  );
  lines.push("=".repeat(64));
  for (const p of report.pillars) {
    lines.push(
      `  P${p.id}. ${p.name.padEnd(50)} ${p.earned.toFixed(2).padStart(5)} / ${p.max.toFixed(2)}`,
    );
  }
  lines.push("-".repeat(64));
  lines.push(
    `Project QA: ${report.qa.totalProdFiles} prod files | >1000 LOC: ${report.qa.severeCount} | >800 LOC: ${report.qa.overWarnCount} | excess>800: ${report.qa.excessLoc} | boundary violations: ${report.qa.boundaryViolations.length} | unused ws deps: ${report.qa.unusedWsDeps.length}`,
  );
  if (report.qa.worstFile) {
    lines.push(`Worst file: ${report.qa.worstFile.path} (${report.qa.worstFile.loc} LOC)`);
  }
  lines.push("");
  lines.push("Top 15 Largest Production Files:");
  for (const f of report.qa.topFiles) {
    const tag =
      f.loc > SEVERE_LOC ? "SEVERE" : f.loc > WARN_LOC ? "VIOL  " : f.loc > TARGET_LOC ? "WARN  " : "OK    ";
    lines.push(`  [${tag}] ${String(f.loc).padStart(5)}  ${f.path}`);
  }
  const incomplete = report.pillars.flatMap((p) =>
    p.checks.filter((c) => !c.pass).map((c) => ({ p: p.id, ...c })),
  );
  lines.push("");
  lines.push(`Incomplete Rubric Checks (${incomplete.length}):`);
  for (const c of incomplete) {
    lines.push(`  [P${c.p}] ${c.id.padEnd(30)} ${c.earned.toFixed(2)}/${c.points.toFixed(2)}  ${c.label}`);
  }
  lines.push("");
  lines.push("Top 5 Ranked Next-Spin Opportunities:");
  for (const item of report.nextQueue.slice(0, 5)) {
    lines.push(`  (+${item.gap.toFixed(2)} pts) [P${item.pillar}] ${item.id}: ${item.hint}`);
  }
  return lines.join("\n");
}

export function renderSpinMarkdown(spinNum, summary, report, prevEntry) {
  const title =
    spinNum === 0
      ? "Spin 0 — Baseline"
      : !prevEntry
        ? `Spin ${spinNum} — Rubric v${report.rubricVersion} Baseline`
        : `Spin ${spinNum}`;
  const deltaStr = prevEntry
    ? `${report.score - prevEntry.score >= 0 ? "+" : ""}${(report.score - prevEntry.score).toFixed(2)}`
    : "baseline";
  const lines = [];
  lines.push(`# ${title}`);
  lines.push("");
  lines.push(`- **Rubric Version:** \`v${report.rubricVersion}\``);
  lines.push(`- **Recorded:** \`${report.timestamp}\``);
  lines.push(`- **Score:** **${report.score.toFixed(2)} / ${report.maxScore.toFixed(2)}** (${deltaStr})`);
  lines.push(`- **Summary:** ${summary}`);
  lines.push("");
  lines.push("## Pillar Breakdown");
  lines.push("");
  lines.push("| Pillar | Score | Max | Delta |");
  lines.push("| :--- | ---: | ---: | ---: |");
  for (const p of report.pillars) {
    const prevP = prevEntry?.pillars?.find((x) => x.id === p.id);
    const d = prevP
      ? `${p.earned - prevP.earned >= 0 ? "+" : ""}${(p.earned - prevP.earned).toFixed(2)}`
      : "—";
    lines.push(`| P${p.id}. ${p.name} | ${p.earned.toFixed(2)} | ${p.max.toFixed(2)} | ${d} |`);
  }
  lines.push("");
  lines.push("## Project QA Snapshot");
  lines.push("");
  lines.push(`- Production files scanned: **${report.qa.totalProdFiles}**`);
  lines.push(`- Files above target (\`> ${TARGET_LOC}\` LOC): **${report.qa.overTargetCount}**`);
  lines.push(`- Severe monoliths (\`> ${SEVERE_LOC}\` LOC): **${report.qa.severeCount}**`);
  lines.push(`- Violations (\`> ${WARN_LOC}\` LOC): **${report.qa.overWarnCount}**`);
  lines.push(`- Excess LOC above ${WARN_LOC}: **${report.qa.excessLoc}**`);
  lines.push(`- Single-file monolith crates: **${report.qa.singleFileMonolithCrates.length}**`);
  lines.push(`- Dependency boundary violations: **${report.qa.boundaryViolations.length}**`);
  lines.push(`- Unused workspace dependencies: **${report.qa.unusedWsDeps.length}**`);
  if (report.qa.worstFile) {
    lines.push(`- Worst file: \`${report.qa.worstFile.path}\` (${report.qa.worstFile.loc} LOC)`);
  }
  lines.push("");
  lines.push("## Top Ranked Next-Spin Queue");
  lines.push("");
  for (const item of report.nextQueue.slice(0, 6)) {
    lines.push(`- **+${item.gap.toFixed(2)} pts** \`[P${item.pillar}] ${item.id}\` — ${item.hint}`);
  }
  lines.push("");
  return lines.join("\n");
}

export function recordEntry(spinNum, summary, report, rubricVersion = 1, ledgerRubricVersion = null) {
  const hcDir = path.join(ROOT, "docs", "hill-climb");
  const spinsDir = path.join(hcDir, "spins");
  fs.mkdirSync(spinsDir, { recursive: true });

  const ledgerPath = path.join(hcDir, "ledger.json");
  const ledger = readLedger();
  if (ledgerRubricVersion !== null) {
    ledger.rubric_version = ledgerRubricVersion;
  }
  const filtered = ledger.spins.filter((s) => s.spin !== spinNum);
  const sameRubricPrev = filtered
    .filter((s) => entryRubricVersion(s) === rubricVersion && s.spin < spinNum)
    .sort((a, b) => a.spin - b.spin);
  const refPrev =
    spinNum === 0
      ? null
      : sameRubricPrev.length > 0
        ? sameRubricPrev[sameRubricPrev.length - 1]
        : null;

  const entry = {
    spin: spinNum,
    rubricVersion,
    timestamp: report.timestamp,
    summary,
    score: report.score,
    maxScore: report.maxScore,
    delta: refPrev ? round2(report.score - refPrev.score) : 0.0,
    pillars: report.pillars.map((p) => ({ id: p.id, name: p.name, earned: p.earned, max: p.max })),
    qa: {
      totalProdFiles: report.qa.totalProdFiles,
      overTargetCount: report.qa.overTargetCount,
      severeCount: report.qa.severeCount,
      overWarnCount: report.qa.overWarnCount,
      excessLoc: report.qa.excessLoc,
      singleFileMonolithCount: report.qa.singleFileMonolithCrates.length,
      boundaryViolationCount: report.qa.boundaryViolations.length,
      unusedWsDepCount: report.qa.unusedWsDeps.length,
      worstFile: report.qa.worstFile,
    },
  };

  filtered.push(entry);
  filtered.sort((a, b) => a.spin - b.spin);
  ledger.spins = filtered;
  fs.writeFileSync(ledgerPath, `${JSON.stringify(ledger, null, 2)}\n`, "utf8");

  const pad = String(spinNum).padStart(2, "0");
  const mdName = spinNum === 0 ? "spin-00-baseline.md" : `spin-${pad}.md`;
  fs.writeFileSync(path.join(spinsDir, mdName), renderSpinMarkdown(spinNum, summary, report, refPrev), "utf8");
  return { ledgerPath: rel(ledgerPath), spinPath: rel(path.join(spinsDir, mdName)) };
}
