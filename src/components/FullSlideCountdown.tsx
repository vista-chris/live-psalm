import React from 'react';

export interface FullSlideCountdownProps {
  remaining: number;
  running: boolean;
  title?: string;
  overtimeTitle?: string;
  layerClassName?: string;
}

let countdownAudioContext: AudioContext | null = null;

/** Short, clean beep for the final ten seconds of a full-slide countdown. */
function playCountdownBeep(): void {
  try {
    countdownAudioContext ||= new AudioContext();
    const context = countdownAudioContext;
    if (context.state === 'suspended') void context.resume();
    const oscillator = context.createOscillator();
    const gain = context.createGain();
    const now = context.currentTime;
    oscillator.type = 'sine';
    oscillator.frequency.setValueAtTime(1000, now);
    gain.gain.setValueAtTime(0.0001, now);
    gain.gain.exponentialRampToValueAtTime(0.22, now + 0.012);
    gain.gain.exponentialRampToValueAtTime(0.0001, now + 0.18);
    oscillator.connect(gain);
    gain.connect(context.destination);
    oscillator.start(now);
    oscillator.stop(now + 0.2);
  } catch {
    /* audio output is optional; visuals still fire */
  }
}

export function formatCountdownDisplay(secs: number): string {
  const isOvertime = secs < 0;
  const totalSecs = Math.abs(secs);
  const days = Math.floor(totalSecs / 86400);
  const hours = Math.floor((totalSecs % 86400) / 3600);
  const minutes = Math.floor((totalSecs % 3600) / 60);
  const seconds = totalSecs % 60;
  const base = days > 0
    ? `${days}d ${hours.toString().padStart(2, '0')}:${minutes.toString().padStart(2, '0')}:${seconds.toString().padStart(2, '0')}`
    : hours > 0
      ? `${hours}:${minutes.toString().padStart(2, '0')}:${seconds.toString().padStart(2, '0')}`
      : `${minutes.toString().padStart(2, '0')}:${seconds.toString().padStart(2, '0')}`;
  return isOvertime ? `+${base}` : base;
}

/**
 * Full-screen countdown shared by Audience and LED outputs. Heading is plain
 * oversized text (not a pill); the final ten running seconds pulse/flash and
 * beep once per whole-second tick.
 */
export const FullSlideCountdown: React.FC<FullSlideCountdownProps> = ({
  remaining,
  running,
  title,
  overtimeTitle,
  layerClassName = 'z-30'
}) => {
  const critical = running && remaining >= 0 && remaining <= 10;
  const lastBeepSecond = React.useRef<number | null>(null);

  React.useEffect(() => {
    if (!critical) {
      lastBeepSecond.current = null;
      return;
    }
    if (lastBeepSecond.current === remaining) return;
    lastBeepSecond.current = remaining;
    playCountdownBeep();
  }, [critical, remaining]);

  const heading = remaining < 0
    ? (overtimeTitle || 'IN PROGRESS')
    : (title || 'SERVICE STARTING IN');

  return (
    <div className={`absolute inset-0 ${layerClassName} flex flex-col items-center justify-center text-center px-[6vw] animate-slide-fade`}>
      <div
        key={critical ? `heading-${remaining}` : 'heading-steady'}
        className={`font-black uppercase tracking-[0.22em] text-white/90 mb-[2.4vh] max-w-[92vw] ${
          critical ? 'lp-countdown-heading-flash' : ''
        }`}
        style={{
          fontSize: 'clamp(1.2rem, 3vw, 3.75rem)',
          textShadow: '0 4px 24px rgba(0,0,0,0.75)'
        }}
      >
        {heading}
      </div>
      <div
        key={critical ? `number-${remaining}` : 'number-steady'}
        className={`font-mono font-black tracking-wider drop-shadow-[0_8px_30px_rgba(0,0,0,0.95)] tabular-nums ${
          remaining < 0
            ? 'text-rose-400'
            : remaining <= 60
              ? 'text-amber-300 '
              : 'text-white'
        } ${critical ? 'lp-countdown-pulse' : ''}`}
        style={{
          fontSize:
            Math.abs(remaining) >= 86400
              ? 'clamp(2.75rem, 12vw, 13rem)'
              : Math.abs(remaining) >= 3600
                ? 'clamp(3.25rem, 15vw, 17rem)'
                : 'clamp(4.5rem, 22vw, 24rem)',
          lineHeight: 1
        }}
      >
        {formatCountdownDisplay(remaining)}
      </div>
    </div>
  );
};
