import { useState } from 'react';
import type {
  CausalEntityDelta,
  CausalEventLink,
  EntityIdRef,
  ReplayBranchReport,
  SliceCompareCounterfactualResponse,
  TickTraceReport,
  ViolationRecord,
} from '../engine/types';

export interface BranchCompareRequest {
  forkTick?: number;
  horizonTicks?: number;
  baselineInputs?: unknown[];
  branchInputs?: unknown[];
}

export interface CounterfactualTracePanelProps {
  daemonMode: boolean;
  currentTick: number;
  currentHash: string;
  violations: ViolationRecord[];
  traceReport: TickTraceReport | null;
  traceRunning: boolean;
  onRunTrace: (fromTick?: number, toTick?: number, maxEntities?: number) => void;
  branchCompare: SliceCompareCounterfactualResponse | null;
  branchRunning: boolean;
  onRunBranchCompare: (params: BranchCompareRequest) => void;
}

export type BranchPresetId = 'neutral_vs_primary' | 'neutral_vs_dash' | 'mirror_neutral';

export function formatEntityRef(entity: EntityIdRef | null | undefined): string {
  return entity ? `e${entity.index}@${entity.gen}` : '—';
}

export function formatSignedDelta(value: number): string {
  if (!Number.isFinite(value)) return '0';
  return value > 0 ? `+${value}` : `${value}`;
}

export function filterCausalTrace(
  report: TickTraceReport,
  rawQuery: string,
): { entityDeltas: CausalEntityDelta[]; eventLinks: CausalEventLink[] } {
  const q = rawQuery.trim().toLowerCase();
  if (!q) return { entityDeltas: report.entity_deltas, eventLinks: report.events };

  const entityDeltas = report.entity_deltas.filter((delta) => {
    const label = formatEntityRef(delta.entity_id).toLowerCase();
    const shortLabel = `e${delta.entity_id.index}`;
    return (
      label.includes(q) ||
      shortLabel.includes(q) ||
      delta.change_kind.toLowerCase().includes(q) ||
      delta.changed_components.some((c) => c.toLowerCase().includes(q)) ||
      delta.linked_event_seqs.some((seq) => String(seq).includes(q))
    );
  });

  const eventLinks = report.events.filter((ev) => {
    const src = formatEntityRef(ev.source_entity).toLowerCase();
    const dst = formatEntityRef(ev.target_entity).toLowerCase();
    return (
      ev.kind.toLowerCase().includes(q) ||
      ev.phase.toLowerCase().includes(q) ||
      src.includes(q) ||
      dst.includes(q) ||
      String(ev.seq).includes(q) ||
      ev.payload_json.toLowerCase().includes(q)
    );
  });

  return { entityDeltas, eventLinks };
}

export function summarizeBranchReport(report: ReplayBranchReport): string {
  const status = report.diverged
    ? `diverged @ tick ${report.first_divergence_tick ?? report.end_tick}`
    : `converged over ${report.ticks_compared} ticks`;
  return `${status} · fork=${report.fork_tick}..${report.end_tick} · Δentities ${formatSignedDelta(
    report.entity_count_delta,
  )} · Δevents ${formatSignedDelta(report.event_count_delta)}`;
}

export function buildBranchPresetInputs(
  preset: BranchPresetId,
  horizonTicks: number,
): { baselineInputs: unknown[]; branchInputs: unknown[] } {
  const len = Math.max(1, Math.min(240, Math.floor(horizonTicks)));
  const neutral = { player_id: 0, move_x: 0, move_y: 0, aim_x: 32767, aim_y: 0, buttons: 0 };
  const baselineInputs = Array.from({ length: len }, () => ({ ...neutral }));
  if (preset === 'mirror_neutral') {
    return { baselineInputs, branchInputs: Array.from({ length: len }, () => ({ ...neutral })) };
  }
  const activeButtons = preset === 'neutral_vs_dash' ? 4 : 1;
  const moveX = preset === 'neutral_vs_dash' ? 1 : 0;
  const branchInputs = Array.from({ length: len }, (_v, idx) => ({
    player_id: 0,
    move_x: idx < 8 ? moveX : 0,
    move_y: 0,
    aim_x: 32767,
    aim_y: 0,
    buttons: idx < 4 ? activeButtons : 0,
  }));
  return { baselineInputs, branchInputs };
}

export function buildLocalPreviewTraceReport(
  currentTick: number,
  currentHash: string,
  violations: ViolationRecord[],
): TickTraceReport {
  const toTick = Math.max(0, Math.floor(currentTick));
  const fromTick = Math.max(0, toTick - 1);
  const hashAfter = currentHash || 'preview_hash_after_0000000000000000';
  const hashBefore =
    toTick === fromTick ? hashAfter : `prev_${hashAfter.slice(0, 27).padEnd(27, '0')}`;
  const events: CausalEventLink[] = [
    {
      tick: toTick,
      phase: 'GameplayIntent',
      kind: 'player_intent_applied',
      source_entity: { index: 1, gen: 1 },
      target_entity: null,
      seq: 1,
      payload_json: '{"move":[1,0],"buttons":0}',
    },
    {
      tick: toTick,
      phase: 'CombatAndState',
      kind: 'projectile_step',
      source_entity: { index: 1, gen: 1 },
      target_entity: { index: 4, gen: 1 },
      seq: 2,
      payload_json: '{"damage_bp":250}',
    },
  ];
  const entity_deltas: CausalEntityDelta[] = [
    {
      entity_id: { index: 1, gen: 1 },
      change_kind: 'modified',
      changed_components: ['core.transform', 'combat.cooldowns'],
      linked_event_seqs: [1, 2],
    },
    {
      entity_id: { index: 4, gen: 1 },
      change_kind: 'modified',
      changed_components: ['combat.health'],
      linked_event_seqs: [2],
    },
  ];
  return {
    from_tick: fromTick,
    to_tick: toTick,
    hash_before: hashBefore,
    hash_after: hashAfter,
    events,
    physics_events: [],
    entity_deltas,
    violations: violations.filter((v) => v.tick >= fromTick && v.tick <= toTick),
    omitted_deltas: 0,
    summary: `tick ${fromTick}->${toTick}: ${events.length} events, 0 physics, ${entity_deltas.length} entity deltas, ${violations.length} violations (local preview)`,
  };
}

export function buildLocalPreviewBranchCompare(
  forkTick: number,
  horizonTicks: number,
  currentHash: string,
  diverge: boolean,
): SliceCompareCounterfactualResponse {
  const safeFork = Math.max(0, Math.floor(forkTick));
  const safeHorizon = Math.max(1, Math.floor(horizonTicks));
  const baseHash = currentHash || 'baseline_00000000000000000000000000000000';
  const branchHash = diverge ? `branch_${baseHash.slice(0, 25).padEnd(25, 'f')}` : baseHash;
  const branch_report: ReplayBranchReport = {
    fork_tick: safeFork,
    end_tick: safeFork + safeHorizon,
    ticks_compared: safeHorizon,
    diverged: diverge,
    first_divergence_tick: diverge ? safeFork + 1 : null,
    baseline_final_hash: baseHash,
    branch_final_hash: branchHash,
    baseline_entity_count: 14,
    branch_entity_count: diverge ? 15 : 14,
    entity_count_delta: diverge ? 1 : 0,
    baseline_event_count: 3,
    branch_event_count: diverge ? 6 : 3,
    event_count_delta: diverge ? 3 : 0,
    metric_deltas: {
      entity_count_delta: diverge ? 1 : 0,
      event_count_delta: diverge ? 3 : 0,
      presentation_cue_delta: diverge ? 2 : 0,
      violation_count_delta: 0,
    },
  };
  return {
    branch_report,
    png_hash_a: '',
    png_hash_b: '',
    metric_deltas: { ...branch_report.metric_deltas, preview_mode: true },
  };
}

const parseOptionalTick = (raw: string): number | undefined => {
  const trimmed = raw.trim();
  if (!trimmed) return undefined;
  const n = Number(trimmed);
  return Number.isFinite(n) && n >= 0 ? Math.floor(n) : undefined;
};

export function CounterfactualTracePanel({
  daemonMode,
  currentTick,
  currentHash,
  violations,
  traceReport,
  traceRunning,
  onRunTrace,
  branchCompare,
  branchRunning,
  onRunBranchCompare,
}: CounterfactualTracePanelProps) {
  const [fromTickInput, setFromTickInput] = useState('');
  const [toTickInput, setToTickInput] = useState('');
  const [maxEntitiesInput, setMaxEntitiesInput] = useState(64);
  const [entityFilter, setEntityFilter] = useState('');
  const [forkTickInput, setForkTickInput] = useState('');
  const [horizonTicksInput, setHorizonTicksInput] = useState(30);
  const [preset, setPreset] = useState<BranchPresetId>('neutral_vs_primary');

  const handleRunTraceClick = () =>
    onRunTrace(
      parseOptionalTick(fromTickInput),
      parseOptionalTick(toTickInput),
      Math.max(1, Math.min(512, maxEntitiesInput || 64)),
    );

  const handleRunBranchClick = () => {
    const forkTick = parseOptionalTick(forkTickInput) ?? currentTick;
    const horizonTicks = Math.max(1, Math.min(600, horizonTicksInput || 30));
    const { baselineInputs, branchInputs } = buildBranchPresetInputs(preset, horizonTicks);
    onRunBranchCompare({ forkTick, horizonTicks, baselineInputs, branchInputs });
  };

  const filtered = traceReport ? filterCausalTrace(traceReport, entityFilter) : null;
  const branchReport = branchCompare?.branch_report ?? null;
  const mergedMetricDeltas: Array<[string, string]> = branchReport
    ? Object.entries(branchReport.metric_deltas).map(([k, v]) => [k, formatSignedDelta(v)])
    : Object.entries(branchCompare?.metric_deltas ?? {}).map(([k, v]) => [k, String(v)]);

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
      <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
        <span className={`badge ${daemonMode ? 'ok' : 'warn'}`}>
          {daemonMode ? 'DAEMON LIVE · world.trace & slice.compare' : 'LOCAL PREVIEW · offline sample'}
        </span>
        <span className="badge">tick={currentTick}</span>
        {currentHash && <span className="badge">hash={currentHash.slice(0, 12)}…</span>}
        <span className={`badge ${violations.length > 0 ? 'danger' : 'ok'}`}>
          session violations={violations.length}
        </span>
      </div>

      <div
        style={{
          display: 'grid',
          gridTemplateColumns: 'repeat(auto-fit, minmax(320px, 1fr))',
          gap: 10,
        }}
      >
        <div className="knob-card">
          <div className="knob-row" style={{ flexWrap: 'wrap' }}>
            <span className="knob-scope">world.trace · Causal Tick Trace</span>
            <button type="button" className="btn primary" disabled={traceRunning} onClick={handleRunTraceClick}>
              {traceRunning ? 'Tracing…' : 'Run Causal Trace'}
            </button>
          </div>

          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
            <label style={{ fontSize: 10, color: 'var(--text-dim)' }}>
              from
              <input
                type="number"
                className="input"
                aria-label="Trace from tick"
                style={{ width: 62, marginLeft: 4 }}
                min={0}
                placeholder={String(Math.max(0, currentTick - 1))}
                value={fromTickInput}
                onChange={(e) => setFromTickInput(e.target.value)}
              />
            </label>
            <label style={{ fontSize: 10, color: 'var(--text-dim)' }}>
              to
              <input
                type="number"
                className="input"
                aria-label="Trace to tick"
                style={{ width: 62, marginLeft: 4 }}
                min={0}
                placeholder={String(currentTick)}
                value={toTickInput}
                onChange={(e) => setToTickInput(e.target.value)}
              />
            </label>
            <label style={{ fontSize: 10, color: 'var(--text-dim)' }}>
              max
              <input
                type="number"
                className="input"
                aria-label="Trace max entities"
                style={{ width: 54, marginLeft: 4 }}
                min={1}
                max={512}
                value={maxEntitiesInput}
                onChange={(e) =>
                  setMaxEntitiesInput(Math.max(1, Math.min(512, Number(e.target.value) || 1)))
                }
              />
            </label>
            <input
              type="text"
              className="input"
              aria-label="Filter trace entities or events"
              style={{ flex: 1, minWidth: 130 }}
              placeholder="Filter entity (e1@1), component, kind…"
              value={entityFilter}
              onChange={(e) => setEntityFilter(e.target.value)}
            />
          </div>

          {!traceReport ? (
            <div style={{ color: 'var(--text-muted)' }}>
              Run <code>world.trace</code> to inspect ECS entity deltas, linked causal events, and
              invariant violations across ticks.
            </div>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
              <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
                <span className="badge">ticks {traceReport.from_tick}..{traceReport.to_tick}</span>
                <span className="badge">
                  {traceReport.hash_before.slice(0, 8)} → {traceReport.hash_after.slice(0, 8)}
                </span>
                <span className={`badge ${traceReport.violations.length > 0 ? 'danger' : 'ok'}`}>
                  {traceReport.violations.length} violations
                </span>
                {traceReport.omitted_deltas > 0 && (
                  <span className="badge warn">omitted={traceReport.omitted_deltas}</span>
                )}
              </div>

              <div style={{ color: 'var(--text-muted)' }}>{traceReport.summary}</div>

              {traceReport.violations.length > 0 && (
                <div style={{ display: 'flex', flexDirection: 'column', gap: 2 }}>
                  {traceReport.violations.map((v, i) => (
                    <div key={`${v.rule_id}-${v.tick}-${i}`} style={{ color: 'var(--danger)' }}>
                      [{v.severity}] t={v.tick} {v.rule_id}: {v.detail}
                    </div>
                  ))}
                </div>
              )}

              <div className="knob-scope">
                Entity Deltas ({filtered?.entityDeltas.length ?? 0}/{traceReport.entity_deltas.length})
              </div>
              {filtered && filtered.entityDeltas.length > 0 ? (
                <table className="bench-table">
                  <thead>
                    <tr>
                      <th>Entity</th>
                      <th>Change</th>
                      <th>Components</th>
                      <th>Linked Seqs</th>
                    </tr>
                  </thead>
                  <tbody>
                    {filtered.entityDeltas.map((d) => (
                      <tr key={`${d.entity_id.index}-${d.entity_id.gen}-${d.change_kind}`}>
                        <td>{formatEntityRef(d.entity_id)}</td>
                        <td>{d.change_kind}</td>
                        <td>{d.changed_components.join(', ') || '—'}</td>
                        <td>{d.linked_event_seqs.map((s) => `#${s}`).join(', ') || '—'}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              ) : (
                <div style={{ color: 'var(--text-dim)' }}>No matching entity deltas.</div>
              )}

              <div className="knob-scope">
                Causal Event Chain ({filtered?.eventLinks.length ?? 0}/{traceReport.events.length})
              </div>
              {filtered && filtered.eventLinks.length > 0 ? (
                <table className="bench-table">
                  <thead>
                    <tr>
                      <th>Seq</th>
                      <th>Tick</th>
                      <th>Phase</th>
                      <th>Kind</th>
                      <th>Route</th>
                    </tr>
                  </thead>
                  <tbody>
                    {filtered.eventLinks.map((ev) => (
                      <tr key={`${ev.tick}-${ev.seq}-${ev.kind}`}>
                        <td>#{ev.seq}</td>
                        <td>{ev.tick}</td>
                        <td>{ev.phase}</td>
                        <td>{ev.kind}</td>
                        <td>
                          {formatEntityRef(ev.source_entity)} → {formatEntityRef(ev.target_entity)}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              ) : (
                <div style={{ color: 'var(--text-dim)' }}>No matching causal event links.</div>
              )}
            </div>
          )}
        </div>

        <div className="knob-card">
          <div className="knob-row" style={{ flexWrap: 'wrap' }}>
            <span className="knob-scope">slice.compare · Counterfactual Branch</span>
            <button type="button" className="btn primary" disabled={branchRunning} onClick={handleRunBranchClick}>
              {branchRunning ? 'Comparing…' : 'Compare Branches'}
            </button>
          </div>

          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
            <label style={{ fontSize: 10, color: 'var(--text-dim)' }}>
              fork
              <input
                type="number"
                className="input"
                aria-label="Fork tick"
                style={{ width: 62, marginLeft: 4 }}
                min={0}
                placeholder={String(currentTick)}
                value={forkTickInput}
                onChange={(e) => setForkTickInput(e.target.value)}
              />
            </label>
            <label style={{ fontSize: 10, color: 'var(--text-dim)' }}>
              horizon
              <input
                type="number"
                className="input"
                aria-label="Horizon ticks"
                style={{ width: 62, marginLeft: 4 }}
                min={1}
                max={600}
                value={horizonTicksInput}
                onChange={(e) =>
                  setHorizonTicksInput(Math.max(1, Math.min(600, Number(e.target.value) || 1)))
                }
              />
            </label>
            <select
              className="select"
              aria-label="Counterfactual input preset"
              value={preset}
              onChange={(e) => setPreset(e.target.value as BranchPresetId)}
            >
              <option value="neutral_vs_primary">Neutral vs Primary Fire</option>
              <option value="neutral_vs_dash">Neutral vs Dash East</option>
              <option value="mirror_neutral">Mirror Neutral (No-op)</option>
            </select>
          </div>

          {!branchCompare ? (
            <div style={{ color: 'var(--text-muted)' }}>
              Forks two deterministic runners at <code>fork_tick</code> and compares baseline vs
              counterfactual branch over <code>horizon_ticks</code>.
            </div>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
              {branchReport && (
                <>
                  <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
                    <span className={`badge ${branchReport.diverged ? 'warn' : 'ok'}`}>
                      {branchReport.diverged ? 'DIVERGED' : 'CONVERGED'}
                    </span>
                    <span className="badge">fork {branchReport.fork_tick}..{branchReport.end_tick}</span>
                    <span className="badge">
                      first_div={branchReport.first_divergence_tick ?? 'none'}
                    </span>
                    <span className="badge">
                      Δentities={formatSignedDelta(branchReport.entity_count_delta)}
                    </span>
                    <span className="badge">
                      Δevents={formatSignedDelta(branchReport.event_count_delta)}
                    </span>
                  </div>

                  <div style={{ color: 'var(--text-muted)' }}>{summarizeBranchReport(branchReport)}</div>

                  <table className="bench-table">
                    <thead>
                      <tr>
                        <th>Branch</th>
                        <th>Entities</th>
                        <th>Events</th>
                        <th>Final Hash</th>
                      </tr>
                    </thead>
                    <tbody>
                      <tr>
                        <td>Baseline</td>
                        <td>{branchReport.baseline_entity_count}</td>
                        <td>{branchReport.baseline_event_count}</td>
                        <td title={branchReport.baseline_final_hash}>
                          {branchReport.baseline_final_hash.slice(0, 16)}…
                        </td>
                      </tr>
                      <tr>
                        <td>Counterfactual</td>
                        <td>{branchReport.branch_entity_count}</td>
                        <td>{branchReport.branch_event_count}</td>
                        <td title={branchReport.branch_final_hash}>
                          {branchReport.branch_final_hash.slice(0, 16)}…
                        </td>
                      </tr>
                    </tbody>
                  </table>
                </>
              )}

              {mergedMetricDeltas.length > 0 && (
                <>
                  <div className="knob-scope">Metric Deltas</div>
                  <table className="bench-table">
                    <thead>
                      <tr>
                        <th>Metric</th>
                        <th>Delta</th>
                      </tr>
                    </thead>
                    <tbody>
                      {mergedMetricDeltas.map(([metric, val]) => (
                        <tr key={metric}>
                          <td>{metric}</td>
                          <td>{val}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </>
              )}

              {(branchCompare.png_hash_a || branchCompare.png_hash_b) && (
                <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
                  <span className="badge">png_a={branchCompare.png_hash_a.slice(0, 12) || '—'}</span>
                  <span className="badge">png_b={branchCompare.png_hash_b.slice(0, 12) || '—'}</span>
                </div>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
