import { useState } from 'react';
import {
  CANONICAL_BENCHMARK_HASHES,
  type BenchmarkResult,
  type ReachabilityReport,
  type SemanticDigest,
  type ViolationRecord,
} from '../engine/types';

type DockTab = 'digest' | 'verify' | 'benchmark';

export interface InspectorDockProps {
  digest: SemanticDigest | null;
  violations: ViolationRecord[];
  reachability: ReachabilityReport | null;
  onRunReachability: () => void;
  benchmark: BenchmarkResult | null;
  benchmarkRunning: boolean;
  onRunBenchmark: () => void;
  benchmarkSupported: boolean;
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
}: InspectorDockProps) {
  const [tab, setTab] = useState<DockTab>('digest');

  const benchmarkMatches =
    benchmark?.checkpoints.filter((cp) => {
      const expected = CANONICAL_BENCHMARK_HASHES.find((c) => c.tick === cp.tick);
      return expected && expected.hash === cp.hash;
    }).length ?? 0;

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
                  {violations.slice(-40).reverse().map((v, i) => (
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
      </div>
    </section>
  );
}
