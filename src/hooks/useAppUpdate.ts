import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  checkForAppUpdate,
  type UpdateCheckResult
} from '../services/appUpdate';

export interface AppUpdateState {
  checking: boolean;
  result: UpdateCheckResult | null;
  /** True once a check has finished (successfully or not). */
  checked: boolean;
  updateAvailable: boolean;
  check: () => Promise<UpdateCheckResult | null>;
}

/**
 * Background update check, modeled on myPresenter: check once after startup,
 * keep errors silent until the operator opens Settings, and allow an explicit
 * check at any time.
 */
export function useAppUpdate(autoCheck = true): AppUpdateState {
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState<UpdateCheckResult | null>(null);
  const [checked, setChecked] = useState(false);
  const inFlight = useRef(false);
  const mounted = useRef(true);

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);

  const check = useCallback(async () => {
    if (inFlight.current) return null;
    inFlight.current = true;
    setChecking(true);
    let next: UpdateCheckResult;
    try {
      next = await checkForAppUpdate();
    } catch (error) {
      next = {
        status: 'error',
        currentVersion: '',
        checkedAt: Date.now(),
        error: error instanceof Error ? error.message : 'Update check failed.'
      };
    } finally {
      inFlight.current = false;
    }
    if (mounted.current) {
      setResult(next);
      setChecking(false);
      setChecked(true);
    }
    return next;
  }, []);

  useEffect(() => {
    if (!autoCheck) return;
    const timer = window.setTimeout(() => {
      void check();
    }, 1800);
    return () => window.clearTimeout(timer);
  }, [autoCheck, check]);

  return useMemo(
    () => ({
      checking,
      result,
      checked,
      updateAvailable: result?.status === 'available',
      check
    }),
    [checking, result, checked, check]
  );
}
