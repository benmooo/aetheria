export interface TimelineScrubberProps {
  currentTick: number;
  maxTick: number;
  checkpoints: number[];
  violationTicks: number[];
  onScrub: (tick: number) => void;
  disabled?: boolean;
}

export function TimelineScrubber({
  currentTick,
  maxTick,
  checkpoints,
  violationTicks,
  onScrub,
  disabled,
}: TimelineScrubberProps) {
  const span = Math.max(1, maxTick);

  return (
    <div className="timeline-bar">
      <span className="badge">REWIND</span>
      <span style={{ fontFamily: 'var(--mono)', fontSize: 11, color: 'var(--text-muted)', minWidth: 52 }}>
        t={currentTick}
      </span>
      <div className="timeline-track-wrap">
        <input
          type="range"
          className="timeline-slider"
          min={0}
          max={Math.max(1, maxTick)}
          value={Math.min(currentTick, Math.max(1, maxTick))}
          disabled={disabled || maxTick === 0}
          onChange={(e) => onScrub(Number(e.target.value))}
          aria-label="Timeline rewind scrubber"
        />
        {checkpoints.map((cp) => (
          <span
            key={`cp-${cp}`}
            className="timeline-marker cp"
            style={{ left: `${Math.min(100, (cp / span) * 100)}%` }}
            title={`Checkpoint t=${cp}`}
          />
        ))}
        {violationTicks.map((vt) => (
          <span
            key={`vt-${vt}`}
            className="timeline-marker viol"
            style={{ left: `${Math.min(100, (vt / span) * 100)}%` }}
            title={`Violation t=${vt}`}
          />
        ))}
      </div>
      <span style={{ fontFamily: 'var(--mono)', fontSize: 11, color: 'var(--text-dim)', minWidth: 56, textAlign: 'right' }}>
        /{maxTick}
      </span>
    </div>
  );
}
