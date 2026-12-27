import { useState } from 'react';
import type {
  GuardrailReport,
  StudioRole,
  SweepReport,
  WorktreeAuditReport,
} from '../engine/daemonClient';
import {
  CANONICAL_BENCHMARK_HASHES,
  type BenchmarkResult,
  type ReachabilityReport,
  type SemanticDigest,
  type SliceCompareCounterfactualResponse,
  type TickTraceReport,
  type ViolationRecord,
} from '../engine/types';
import {
  CounterfactualTracePanel,
  type BranchCompareRequest,
} from './CounterfactualTracePanel';

type DockTab = 'digest' | 'verify' | 'benchmark' | 'scale' | 'trace';

export interface InspectorDockProps {
  digest: SemanticDigest | null;
  violations: ViolationRecord[];
  reachability: ReachabilityReport | null;
  onRunReachability: () => void;
  benchmark: BenchmarkResult | null;
  benchmarkRunning: boolean;
  onRunBenchmark: () => void;
  benchmarkSupported: boolean;
  daemonMode: boolean;
  sweepReport: SweepReport | null;
  sweepRunning: boolean;
  onRunSweep: (seedsPerVariant: number) => void;
  guardrailReport: GuardrailReport | null;
  guardrailRunning: boolean;
  onRunGuardrails: () => void;
  worktreeReport: WorktreeAuditReport | null;
  worktreeRunning: boolean;
  onAuditWorktree: (role: StudioRole, files: string[]) => void;
  currentTick: number;
  currentHash: string;
  traceReport: TickTraceReport | null;
  traceRunning: boolean;
  onRunTrace: (fromTick?: number, toTick?: number, maxEntities?: number) => void;
  branchCompare: SliceCompareCounterfactualResponse | null;
  branchRunning: boolean;
  onRunBranchCompare: (params: BranchCompareRequest) => void;
}

export function InspectorDock({
  digest,
  violations,
  reachability,
  onRunReachability,
  benchmark,
  benchmarkRunning,
  onRunBenchmark,
  benchmarkSupported,
  daemonMode,
  sweepReport,
  sweepRunning,
  onRunSweep,
  guardrailReport,
  guardrailRunning,
  onRunGuardrails,
  worktreeReport,
  worktreeRunning,
  onAuditWorktree,
  currentTick,
  currentHash,
  traceReport,
  traceRunning,
  onRunTrace,
  branchCompare,
  branchRunning,
  onRunBranchCompare,
}: InspectorDockProps) {
  const [tab, setTab] = useState<DockTab>('digest');
  const [seedsPerVariant, setSeedsPerVariant] = useState(2);
  const [auditRole, setAuditRole] = useState<StudioRole>('level_design');
  const [auditFilesText, setAuditFilesText] = useState(
    'levels/floor_01_hub.toml\ntables/loot.toml',
  );

  const benchmarkMatches =
    benchmark?.checkpoints.filter((cp) => {
      const expected = CANONICAL_BENCHMARK_HASHES.find((c) => c.tick === cp.tick);
      return expected && expected.hash === cp.hash;
    }).length ?? 0;

  const parseFileList = () =>
    auditFilesText
      .split(/[\n,]/)
      .map((s) => s.trim())
      .filter(Boolean);

  return (
    <section className="inspector-dock">
      <div className="dock-tabs">
        <button
          type="button"
          className={`dock-tab ${tab === 'digest' ? 'active' : ''}`}
          onClick={() => setTab('digest')}
        >
          Tier-0 Digest
        </button>
        <button
          type="button"
          className={`dock-tab ${tab === 'verify' ? 'active' : ''}`}
          onClick={() => setTab('verify')}
        >
          Invariants & Solvers
          {violations.length > 0 && (
            <span className="badge danger" style={{ marginLeft: 6, padding: '0 5px' }}>
              {violations.length}
            </span>
          )}
        </button>
        <button
          type="button"
          className={`dock-tab ${tab === 'benchmark' ? 'active' : ''}`}
          onClick={() => setTab('benchmark')}
        >
          10k Determinism
        </button>
        <button
          type="button"
          className={`dock-tab ${tab === 'scale' ? 'active' : ''}`}
          onClick={() => setTab('scale')}
        >
          Scale QA
        </button>
        <button
          type="button"
          className={`dock-tab ${tab === 'trace' ? 'active' : ''}`}
          onClick={() => setTab('trace')}
        >
          Causal &amp; Counterfactual
          {branchCompare?.branch_report?.diverged && (
            <span className="badge warn" style={{ marginLeft: 6, padding: '0 5px' }}>
              DIV
            </span>
          )}
        </button>

        {tab === 'digest' && digest && (
          <div style={{ marginLeft: 'auto', display: 'flex', gap: 6 }}>
            <span className="badge">~{digest.estimated_tokens} tokens</span>
            <span className="badge">omitted E:{digest.omitted_entities}</span>
          </div>
        )}
        {tab === 'verify' && (
          <button
            type="button"
            className="btn primary"
            style={{ marginLeft: 'auto' }}
            onClick={onRunReachability}
          >
            Run Reachability Solver
          </button>
        )}
        {tab === 'benchmark' && (
          <button
            type="button"
            className="btn primary"
            style={{ marginLeft: 'auto' }}
            onClick={onRunBenchmark}
            disabled={!benchmarkSupported || benchmarkRunning}
          >
            {benchmarkRunning ? 'Running 10,000 ticks…' : 'Run 10k Benchmark'}
          </button>
        )}
      </div>

      <div className="dock-body">
        {tab === 'digest' && (
          <pre className="json-pre">
            {digest ? JSON.stringify(digest, null, 2) : 'Waiting for simulation tick…'}
          </pre>
        )}

        {tab === 'verify' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            {reachability && (
              <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
                <span className={`badge ${reachability.reachable ? 'ok' : 'danger'}`}>
                  {reachability.reachable ? 'REACHABLE' : 'UNREACHABLE'}
                </span>
                <span className="badge">expanded={reachability.expanded_states}</span>
                <span className="badge">softlocks={reachability.softlocks.length}</span>
                <span className="badge">clearance={reachability.clearance_issues.length}</span>
                <span className="badge">unreached={reachability.unreached_targets.length}</span>
              </div>
            )}
            {violations.length === 0 ? (
              <div style={{ color: 'var(--ok)' }}>0 active invariant violations.</div>
            ) : (
              <table className="bench-table">
                <thead>
                  <tr>
                    <th>Tick</th>
                    <th>Severity</th>
                    <th>Rule</th>
                    <th>Detail</th>
                  </tr>
                </thead>
                <tbody>
                  {violations
                    .slice(-40)
                    .reverse()
                    .map((v, i) => (
                      <tr key={`${v.rule_id}-${v.tick}-${i}`}>
                        <td>{v.tick}</td>
                        <td style={{ color: 'var(--danger)' }}>{v.severity}</td>
                        <td>{v.rule_id}</td>
                        <td>{v.detail}</td>
                      </tr>
                    ))}
                </tbody>
              </table>
            )}
          </div>
        )}

        {tab === 'benchmark' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
            {!benchmark ? (
              <div style={{ color: 'var(--text-muted)' }}>
                Runs canonical 10,000-tick <code>floor_01_benchmark</code> inside WebAssembly and
                compares all 11 <code>BLAKE3</code> checkpoints against macOS ARM64 native hashes.
              </div>
            ) : (
              <>
                <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                  <span
                    className={`badge ${
                      benchmarkMatches === CANONICAL_BENCHMARK_HASHES.length ? 'ok' : 'danger'
                    }`}
                  >
                    {benchmarkMatches}/{CANONICAL_BENCHMARK_HASHES.length} ARM64 PARITY
                  </span>
                  <span className="badge">violations={benchmark.violations_count}</span>
                  <span className="badge">final={benchmark.final_hash.slice(0, 12)}…</span>
                </div>
                <table className="bench-table">
                  <thead>
                    <tr>
                      <th>Tick</th>
                      <th>Browser WASM</th>
                      <th>macOS ARM64</th>
                      <th>Status</th>
                    </tr>
                  </thead>
                  <tbody>
                    {benchmark.checkpoints.map((cp) => {
                      const expected = CANONICAL_BENCHMARK_HASHES.find((c) => c.tick === cp.tick);
                      const ok = expected?.hash === cp.hash;
                      return (
                        <tr key={cp.tick}>
                          <td>{cp.tick}</td>
                          <td>{cp.hash.slice(0, 18)}…</td>
                          <td>{expected ? `${expected.hash.slice(0, 18)}…` : '—'}</td>
                          <td style={{ color: ok ? 'var(--ok)' : 'var(--danger)' }}>
                            {ok ? 'MATCH' : 'DIFF'}
                          </td>
                        </tr>
                      );
                    })}
                  </tbody>
                </table>
              </>
            )}
          </div>
        )}

        {tab === 'scale' && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
            {!daemonMode ? (
              <div className="badge warn" style={{ alignSelf: 'flex-start' }}>
                Switch to Daemon HTTP mode (<code>aetheria daemon --http 127.0.0.1:7420</code>) to
                run Balance Sweeps, Asset Guardrails, and Studio Worktree Audits.
              </div>
            ) : (
              <div
                style={{
                  display: 'grid',
                  gridTemplateColumns: 'repeat(auto-fit, minmax(260px, 1fr))',
                  gap: 10,
                }}
              >
                {/* Balance Sweep Runner */}
                <div className="knob-card">
                  <div className="knob-row">
                    <span className="knob-scope">verify.sweep · Balance Sweep</span>
                    <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
                      <label style={{ fontSize: 10, color: 'var(--text-dim)' }}>
                        seeds/var
                        <input
                          type="number"
                          className="input"
                          style={{ width: 46, marginLeft: 4 }}
                          min={1}
                          max={32}
                          value={seedsPerVariant}
                          onChange={(e) =>
                            setSeedsPerVariant(Math.max(1, Math.min(32, Number(e.target.value) || 1)))
                          }
                        />
                      </label>
                      <button
                        type="button"
                        className="btn primary"
                        disabled={sweepRunning}
                        onClick={() => onRunSweep(seedsPerVariant)}
                      >
                        {sweepRunning ? 'Sweeping…' : 'Run Sweep'}
                      </button>
                    </div>
                  </div>
                  {sweepReport && (
                    <>
                      <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                        <span className="badge">variants={sweepReport.total_variants}</span>
                        <span className="badge">sessions={sweepReport.total_sessions}</span>
                      </div>
                      <table className="bench-table">
                        <thead>
                          <tr>
                            <th>Rank</th>
                            <th>Variant</th>
                            <th>Win%</th>
                            <th>Ticks</th>
                            <th>Dmg</th>
                            <th>Viol%</th>
                            <th>Score</th>
                          </tr>
                        </thead>
                        <tbody>
                          {sweepReport.variants.map((entry, idx) => (
                            <tr key={entry.variant.variant_id ?? idx}>
                              <td>P{entry.pareto_rank}</td>
                              <td>
                                {entry.variant.label ??
                                  entry.variant.variant_id ??
                                  `v${idx + 1}`}
                              </td>
                              <td>{(entry.metrics.win_rate * 100).toFixed(0)}%</td>
                              <td>{entry.metrics.mean_clear_ticks.toFixed(0)}</td>
                              <td>{entry.metrics.mean_damage_taken_bp.toFixed(0)}</td>
                              <td>{(entry.metrics.violation_rate * 100).toFixed(0)}%</td>
                              <td>{entry.metrics.objective_score.toFixed(2)}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    </>
                  )}
                </div>

                {/* Studio Worktree Audit */}
                <div className="knob-card">
                  <div className="knob-row">
                    <span className="knob-scope">studio.audit_worktree</span>
                    <div style={{ display: 'flex', gap: 6 }}>
                      <select
                        className="select"
                        aria-label="Studio role"
                        value={auditRole}
                        onChange={(e) => setAuditRole(e.target.value as StudioRole)}
                      >
                        <option value="systems">systems</option>
                        <option value="level_design">level_design</option>
                        <option value="balance">balance</option>
                        <option value="qa">qa</option>
                      </select>
                      <button
                        type="button"
                        className="btn primary"
                        disabled={worktreeRunning}
                        onClick={() => onAuditWorktree(auditRole, parseFileList())}
                      >
                        {worktreeRunning ? 'Auditing…' : 'Audit'}
                      </button>
                    </div>
                  </div>
                  <textarea
                    className="input"
                    rows={2}
                    value={auditFilesText}
                    onChange={(e) => setAuditFilesText(e.target.value)}
                    placeholder="Comma or newline separated repo-relative paths"
                  />
                  {worktreeReport && (
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                      <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                        <span className={`badge ${worktreeReport.passed ? 'ok' : 'danger'}`}>
                          {worktreeReport.passed ? 'PASS' : 'BLOCKED'}
                        </span>
                        <span className="badge">
                          forbidden={worktreeReport.forbidden_violations.length}
                        </span>
                        <span
                          className={`badge ${
                            worktreeReport.escalations.length > 0 ? 'warn' : 'ok'
                          }`}
                        >
                          escalations={worktreeReport.escalations.length}
                        </span>
                      </div>
                      {worktreeReport.forbidden_violations.length > 0 && (
                        <div style={{ color: 'var(--danger)' }}>
                          Forbidden: {worktreeReport.forbidden_violations.join(', ')}
                        </div>
                      )}
                      {worktreeReport.escalations.length > 0 && (
                        <div style={{ color: 'var(--warn)' }}>
                          Schema escalation: {worktreeReport.escalations.join(', ')}
                        </div>
                      )}
                      {worktreeReport.required_gates.length > 0 && (
                        <div style={{ color: 'var(--text-muted)' }}>
                          Gates: {worktreeReport.required_gates.join(', ')}
                        </div>
                      )}
                    </div>
                  )}
                </div>

                {/* Asset Guardrails */}
                <div className="knob-card">
                  <div className="knob-row">
                    <span className="knob-scope">spec.guardrails · Assets</span>
                    <button
                      type="button"
                      className="btn primary"
                      disabled={guardrailRunning}
                      onClick={onRunGuardrails}
                    >
                      {guardrailRunning ? 'Checking…' : 'Asset Guardrails'}
                    </button>
                  </div>
                  {guardrailReport && (
                    <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
                      <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                        <span className={`badge ${guardrailReport.passed ? 'ok' : 'danger'}`}>
                          {guardrailReport.passed ? 'PASS' : 'FAIL'}
                        </span>
                        <span className="badge">bytes={guardrailReport.total_asset_bytes}</span>
                        <span className="badge">
                          colliders={Object.keys(guardrailReport.auto_colliders).length}
                        </span>
                        <span className="badge">
                          diags={guardrailReport.diagnostics.length}
                        </span>
                      </div>
                      {guardrailReport.diagnostics.map((d, i) => (
                        <div key={`${d.rule_id}-${i}`} style={{ color: 'var(--text-muted)' }}>
                          [{d.severity}] {d.rule_id}: {d.message}
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            )}
          </div>
        )}

        {tab === 'trace' && (
          <CounterfactualTracePanel
            daemonMode={daemonMode}
            currentTick={currentTick}
            currentHash={currentHash}
            violations={violations}
            traceReport={traceReport}
            traceRunning={traceRunning}
            onRunTrace={onRunTrace}
            branchCompare={branchCompare}
            branchRunning={branchRunning}
            onRunBranchCompare={onRunBranchCompare}
          />
        )}
      </div>
    </section>
  );
}
