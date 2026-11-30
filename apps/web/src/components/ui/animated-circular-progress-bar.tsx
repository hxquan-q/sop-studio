// Source: https://magicui.design/r/animated-circular-progress-bar.json — MIT (Magic UI), adapted for compact stats.
export function AnimatedCircularProgressBar({ value, max, label }: { value: number; max: number; label: string }) {
  const ratio = max > 0 ? Math.min(1, Math.max(0, value / max)) : 0;
  const circumference = 2 * Math.PI * 40;
  return (
    <div className="agent-progress-ring" role="progressbar" aria-label={label} aria-valuenow={value} aria-valuemax={max}>
      <svg viewBox="0 0 100 100" aria-hidden>
        <circle className="agent-ring-track" cx="50" cy="50" r="40" />
        <circle className="agent-ring-value" cx="50" cy="50" r="40" style={{ strokeDasharray: `${circumference * ratio} ${circumference}` }} />
      </svg>
      <span>{value}<small>/{max}</small></span>
    </div>
  );
}
