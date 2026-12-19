/**
 * The text shown for the active countdown everywhere (overlay, stage and now
 * scene text bindings). Overtime is marked with a leading plus sign.
 */
export function formatCountdownText(seconds: number): string {
  const safeSeconds = Number.isFinite(seconds) ? Math.trunc(seconds) : 0;
  const isOvertime = safeSeconds < 0;
  const total = Math.abs(safeSeconds);
  const days = Math.floor(total / 86400);
  const hours = Math.floor((total % 86400) / 3600);
  const minutes = Math.floor((total % 3600) / 60);
  const secs = total % 60;
  const base =
    days > 0
      ? `${days}d ${String(hours).padStart(2, '0')}:${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}`
      : hours > 0
      ? `${hours}:${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}`
      : `${String(minutes).padStart(2, '0')}:${String(secs).padStart(2, '0')}`;
  return isOvertime ? `+${base}` : base;
}
