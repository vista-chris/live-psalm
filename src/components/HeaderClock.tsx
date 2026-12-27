import React from 'react';
import { Clock } from 'lucide-react';

export function formatClockTime(date: Date): string {
  return [date.getHours(), date.getMinutes(), date.getSeconds()]
    .map(part => String(part).padStart(2, '0'))
    .join(':');
}

export function formatClockDate(date: Date): string {
  try {
    return date.toLocaleDateString(undefined, {
      weekday: 'long',
      year: 'numeric',
      month: 'long',
      day: 'numeric'
    });
  } catch {
    return date.toDateString();
  }
}

/**
 * Compact local clock beside the global search field. Updates every second and
 * exposes the full local date in its tooltip.
 */
export const HeaderClock: React.FC = () => {
  const [now, setNow] = React.useState(() => new Date());

  React.useEffect(() => {
    // Align the first tick with the next wall-clock second so the display
    // does not visibly skip or linger, then tick once per second.
    let interval: ReturnType<typeof setInterval> | null = null;
    const align = setTimeout(() => {
      setNow(new Date());
      interval = setInterval(() => setNow(new Date()), 1000);
    }, 1000 - (Date.now() % 1000));
    return () => {
      clearTimeout(align);
      if (interval) clearInterval(interval);
    };
  }, []);

  const time = formatClockTime(now);
  const date = formatClockDate(now);
  return (
    <time
      dateTime={now.toISOString()}
      title={`${date} · Local time`}
      aria-label={`Local time ${time}, ${date}`}
      className="flex h-8 shrink-0 items-center gap-1.5 rounded-md border border-border bg-background/50 px-2 text-2xs tabular-nums text-muted-foreground"
      data-testid="header-clock"
    >
      <Clock className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
      <span className="whitespace-nowrap">{time}</span>
    </time>
  );
};
