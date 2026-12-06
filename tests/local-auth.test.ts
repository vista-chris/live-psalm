import { describe, expect, it } from 'vitest';
import {
  BROADCAST_MESSAGE_ROLES,
  LocalAuth,
  RateLimiter,
  extractToken,
  ROLE_RANK
} from '../electron/local-auth.cjs';

describe('LocalAuth', () => {
  it('issues distinct 256-bit tokens for each role', () => {
    const auth = new LocalAuth();
    const monitor = auth.issue('monitor');
    const operator = auth.issue('operator');
    expect(monitor).not.toBe(operator);
    // base64url of 32 random bytes is 43 characters
    expect(monitor).toHaveLength(43);
    expect(auth.verify(monitor, 'monitor').ok).toBe(true);
  });

  it('enforces the role hierarchy', () => {
    const auth = new LocalAuth();
    const monitor = auth.issue('monitor');
    const operator = auth.issue('operator');

    expect(auth.verify(monitor, 'monitor').ok).toBe(true);
    expect(auth.verify(monitor, 'operator')).toMatchObject({ ok: false, reason: 'insufficient-role' });
    expect(auth.verify(operator, 'operator').ok).toBe(true);
    expect(auth.verify(operator, 'admin')).toMatchObject({ ok: false, reason: 'insufficient-role' });
    expect(ROLE_RANK.monitor).toBeLessThan(ROLE_RANK.operator);
    expect(ROLE_RANK.operator).toBeLessThan(ROLE_RANK.admin);
  });

  it('rejects unknown, empty and truncated tokens', () => {
    const auth = new LocalAuth();
    const token = auth.issue('monitor');
    expect(auth.verify('', 'monitor')).toMatchObject({ ok: false, reason: 'missing-token' });
    expect(auth.verify('not-a-token', 'monitor').ok).toBe(false);
    expect(auth.verify(token.slice(0, -1), 'monitor').ok).toBe(false);
    expect(auth.verify(token + 'x', 'monitor').ok).toBe(false);
  });

  it('expires tokens after the TTL', () => {
    let now = 1_000_000;
    const auth = new LocalAuth({ ttlMs: 1000, now: () => now });
    const token = auth.issue('monitor');
    expect(auth.verify(token, 'monitor').ok).toBe(true);
    now += 1001;
    expect(auth.verify(token, 'monitor')).toMatchObject({ ok: false, reason: 'invalid-or-expired' });
  });

  it('rotates every token, revoking the old ones', () => {
    const auth = new LocalAuth();
    const oldToken = auth.issue('operator');
    const rotated = auth.rotate();
    expect(auth.verify(oldToken, 'operator').ok).toBe(false);
    expect(auth.verify(rotated.operator, 'operator').ok).toBe(true);
    expect(auth.verify(rotated.monitor, 'monitor').ok).toBe(true);
  });

  it('revokes a single token without touching the others', () => {
    const auth = new LocalAuth();
    const first = auth.issue('operator');
    const second = auth.issue('operator');
    expect(auth.revoke(first)).toBe(true);
    expect(auth.verify(first, 'operator').ok).toBe(false);
    expect(auth.verify(second, 'operator').ok).toBe(true);
  });
});

describe('RateLimiter', () => {
  it('allows up to the limit inside the window and then refuses', () => {
    let now = 0;
    const limiter = new RateLimiter({ limit: 3, windowMs: 1000, now: () => now });
    expect(limiter.take('10.0.0.5')).toBe(true);
    expect(limiter.take('10.0.0.5')).toBe(true);
    expect(limiter.take('10.0.0.5')).toBe(true);
    expect(limiter.take('10.0.0.5')).toBe(false);
    // Another client is unaffected.
    expect(limiter.take('10.0.0.6')).toBe(true);
  });

  it('resets after the window expires', () => {
    let now = 0;
    const limiter = new RateLimiter({ limit: 1, windowMs: 1000, now: () => now });
    expect(limiter.take('client')).toBe(true);
    expect(limiter.take('client')).toBe(false);
    now += 1001;
    expect(limiter.take('client')).toBe(true);
  });
});

describe('extractToken', () => {
  const makeRequest = (headers = {}) => ({ headers });

  it('prefers the X-LP-Token header', () => {
    const request = makeRequest({ 'x-lp-token': 'header-token' });
    const url = new URL('http://localhost/api/events?token=query-token');
    expect(extractToken(request, url)).toBe('header-token');
  });

  it('falls back to the query string (EventSource cannot send headers)', () => {
    const request = makeRequest({});
    const url = new URL('http://localhost/api/events?token=query-token');
    expect(extractToken(request, url)).toBe('query-token');
  });

  it('returns an empty string when no token is present', () => {
    expect(extractToken(makeRequest({}), new URL('http://localhost/api/events'))).toBe('');
  });
});

describe('broadcast message roles', () => {
  it('requires operator for every command that changes the service', () => {
    const commands = [
      'LIVE_SLIDE_CHANGE',
      'PREVIEW_SLIDE_CHANGE',
      'EMERGENCY_STATE_CHANGE',
      'LOWER_THIRD_TRIGGER',
      'MEDIA_CMD_PLAY',
      'MEDIA_CMD_STOP',
      'COUNTDOWN_UPDATE'
    ];
    for (const command of commands) {
      expect(BROADCAST_MESSAGE_ROLES[command]).toBe('operator');
    }
  });

  it('allows monitors to read the initial state', () => {
    expect(BROADCAST_MESSAGE_ROLES.REQUEST_INITIAL_STATE).toBe('monitor');
  });

  it('does not list unknown message types', () => {
    expect(BROADCAST_MESSAGE_ROLES.ARBITRARY_COMMAND).toBeUndefined();
  });
});
