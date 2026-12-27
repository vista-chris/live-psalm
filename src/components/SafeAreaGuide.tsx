import React from 'react';
import type { SafeAreaMargins } from '../types/presentation';
import { normaliseSafeMargins } from '../services/safeArea';
import { cn } from '../lib/utils';

/**
 * Preview-only broadcast-safe guide. Drawn over a slide preview and never
 * included in an output, mirroring myPresenter's safe-area overlay.
 */
export const SafeAreaGuide: React.FC<{
  margins?: Partial<SafeAreaMargins> | null;
  label?: boolean;
  className?: string;
}> = ({ margins, label = true, className }) => {
  const safe = normaliseSafeMargins(margins);
  return (
    <div
      data-testid="safe-area-guide"
      data-safe-top={safe.top}
      data-safe-right={safe.right}
      data-safe-bottom={safe.bottom}
      data-safe-left={safe.left}
      aria-hidden="true"
      className={cn('pointer-events-none absolute z-[25]', className)}
      style={{
        top: `${safe.top}%`,
        right: `${safe.right}%`,
        bottom: `${safe.bottom}%`,
        left: `${safe.left}%`
      }}
    >
      <div className="absolute inset-0 border border-dashed border-white/80 shadow-[0_0_0_1px_rgba(0,0,0,0.45)]" />
      {label && (
        <span className="absolute left-1 top-1 rounded-sm bg-black/65 px-1 py-0.5 text-[10px] leading-none text-white/85">
          Safe area
        </span>
      )}
    </div>
  );
};
