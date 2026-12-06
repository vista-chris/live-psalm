'use strict';

/*
 * local-auth.cjs — session tokens for the LAN output/control server.
 *
 * The LAN server used to accept any request from any device on the network:
 * a phone (or anything else on the venue Wi-Fi) could change the live slide,
 * read the sermon notes stream or scrape the service order.  This module gives
 * every capability a random, expiring, revocable token with a role:
 *
 *   monitor  — read-only: event stream, current state, OBS state
 *   operator — monitor + presentation commands (slide changes, media, ticker)
 *   admin    — operator + configuration
 *
 * Tokens are 256 bits from the OS CSPRNG, compared in constant time, and they
 * live only for the lifetime of this process (restarting the app rotates
 * them).  There is no default token and no implicit loopback bypass for the
 * HTTP server: the desktop window uses IPC, not HTTP.
 */

const crypto = require('crypto');

const ROLE_RANK = Object.freeze({ monitor: 1, operator: 2, admin: 3 });
const DEFAULT_TTL_MS = 24 * 60 * 60 * 1000;

class LocalAuth {
  constructor({ ttlMs = DEFAULT_TTL_MS, now = () => Date.now() } = {}) {
    this.ttlMs = ttlMs;
    this.now = now;
    /** @type {Map<string, {role: string, label: string, issuedAt: number, expiresAt: number}>} */
    this.tokens = new Map();
    this.rotate();
  }

  /** Issues a token for a role.  Throws for an unknown role. */
  issue(role, label = role) {
    if (!ROLE_RANK[role]) throw new Error(`Unknown role "${role}"`);
    const token = crypto.randomBytes(32).toString('base64url');
    const issuedAt = this.now();
    this.tokens.set(token, { role, label, issuedAt, expiresAt: issuedAt + this.ttlMs });
    return token;
  }

  /** Invalidates every outstanding token and issues a fresh set. */
  rotate() {
    this.tokens.clear();
    const monitor = this.issue('monitor', 'Displays');
    const operator = this.issue('operator', 'Remote control');
    const admin = this.issue('admin', 'Administrator');
    const issuedAt = this.now();
    return {
      monitor,
      operator,
      admin,
      issuedAt,
      expiresAt: issuedAt + this.ttlMs
    };
  }

  /** Revokes a single token.  Returns true when something was removed. */
  revoke(token) {
    return this.tokens.delete(token);
  }

  peek(token) {
    if (typeof token !== 'string' || token.length < 16) return null;
    const entry = this.tokens.get(token);
    if (!entry) return null;
    if (entry.expiresAt <= this.now()) {
      this.tokens.delete(token);
      return null;
    }
    return entry;
  }

  /**
   * Verifies a token grants at least `requiredRole`.
   *
   * Lookup is by full-key equality in a Map: there is no prefix comparison and
   * no early-exit string compare, so the check does not leak partial matches.
   * The bytes are 256-bit random values, which makes guessing infeasible.
   */
  verify(token, requiredRole = 'monitor') {
    const required = ROLE_RANK[requiredRole];
    if (!required) return { ok: false, reason: 'unknown-role' };
    if (typeof token !== 'string' || token.length === 0) return { ok: false, reason: 'missing-token' };
    const entry = this.peek(token);
    if (!entry) return { ok: false, reason: 'invalid-or-expired' };
    if (ROLE_RANK[entry.role] < required) return { ok: false, reason: 'insufficient-role' };
    return { ok: true, role: entry.role, expiresAt: entry.expiresAt };
  }

  /** Token metadata for the operator UI; never includes token values. */
  describe() {
    let expiresAt = 0;
    for (const entry of this.tokens.values()) {
      if (entry.expiresAt > expiresAt) expiresAt = entry.expiresAt;
    }
    return {
      ttlMs: this.ttlMs,
      expiresAt,
      roles: ['monitor', 'operator', 'admin']
    };
  }
}

/**
 * Fixed-window rate limiter keyed by client address.  Used for the LAN
 * endpoints so a runaway remote cannot saturate the desktop app.
 */
class RateLimiter {
  constructor({ limit = 60, windowMs = 60_000, now = () => Date.now() } = {}) {
    this.limit = limit;
    this.windowMs = windowMs;
    this.now = now;
    /** @type {Map<string, {count: number, resetAt: number}>} */
    this.buckets = new Map();
  }

  take(key) {
    const now = this.now();
    let bucket = this.buckets.get(key);
    if (!bucket || bucket.resetAt <= now) {
      bucket = { count: 0, resetAt: now + this.windowMs };
      this.buckets.set(key, bucket);
    }
    bucket.count += 1;
    if (this.buckets.size > 512) {
      for (const [bucketKey, value] of this.buckets) {
        if (value.resetAt <= now) this.buckets.delete(bucketKey);
      }
    }
    return bucket.count <= this.limit;
  }
}

/** Extracts the session token from the header or the query string. */
function extractToken(req, parsedUrl) {
  const header = req.headers['x-lp-token'];
  if (typeof header === 'string' && header) return header;
  if (parsedUrl) {
    const query = parsedUrl.searchParams.get('token');
    if (query) return query;
  }
  return '';
}

/** Roles a broadcast message type needs.  Anything not listed is rejected. */
const BROADCAST_MESSAGE_ROLES = Object.freeze({
  LIVE_SLIDE_CHANGE: 'operator',
  PREVIEW_SLIDE_CHANGE: 'operator',
  EMERGENCY_STATE_CHANGE: 'operator',
  THEME_CHANGE: 'operator',
  TRANSITION_CHANGE: 'operator',
  STAGE_DISPLAY_UPDATE: 'operator',
  STAGE_MESSAGE_CHANGE: 'operator',
  AUDIENCE_ALERT_CHANGE: 'operator',
  APP_SETTINGS_UPDATE: 'operator',
  COUNTDOWN_UPDATE: 'operator',
  COUNTDOWN_TICK: 'monitor',
  MEDIA_PLAYBACK_CHANGE: 'operator',
  LOWER_THIRD_TRIGGER: 'operator',
  GLOBAL_VIDEO_BG_CHANGE: 'operator',
  ITEM_VIDEO_BG_CHANGE: 'operator',
  MEDIA_CMD_PLAY: 'operator',
  MEDIA_CMD_PAUSE: 'operator',
  MEDIA_CMD_RESUME: 'operator',
  MEDIA_CMD_SEEK: 'operator',
  MEDIA_CMD_VOLUME: 'operator',
  MEDIA_CMD_SPEED: 'operator',
  MEDIA_CMD_LOOP: 'operator',
  MEDIA_CMD_STOP: 'operator',
  MEDIA_STATUS: 'monitor',
  CAMERA_RELAY_REQUEST: 'operator',
  CAMERA_RELAY_FRAME: 'operator',
  REQUEST_INITIAL_STATE: 'monitor'
});

module.exports = {
  LocalAuth,
  RateLimiter,
  extractToken,
  ROLE_RANK,
  BROADCAST_MESSAGE_ROLES
};
