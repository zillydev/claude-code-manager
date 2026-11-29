/** A short bar and a percentage. Dim below 70%, amber from 70%, red from 90%. */
export default function Meter({ value, title, compact = false }: { value: number; title: string; compact?: boolean }) {
  const v = Math.max(0, Math.min(1, value));
  const tone = v >= 0.9 ? "var(--color-error)" : v >= 0.7 ? "var(--color-system)" : "var(--color-text-dim)";
  return (
    <span className="inline-flex items-center gap-1.5 text-xs" style={{ color: tone }} title={title}>
      {!compact && (
        <span className="relative inline-block h-1.5 w-10 overflow-hidden rounded-full bg-[var(--color-border)]">
          <span className="absolute inset-y-0 left-0 rounded-full" style={{ width: `${v * 100}%`, background: tone }} />
        </span>
      )}
      {Math.round(v * 100)}%
    </span>
  );
}
