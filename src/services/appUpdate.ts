import { APP_REPOSITORY, APP_VERSION } from '../version';
import { getElectronIpc } from './electronBridge';

export interface UpdateReleaseAsset {
  name?: string | null;
  browser_download_url?: string | null;
  url?: string | null;
  size?: number | null;
}

export interface GitHubReleasePayload {
  tag_name?: string;
  name?: string;
  html_url?: string;
  published_at?: string | null;
  body?: string;
  draft?: boolean;
  prerelease?: boolean;
  assets?: UpdateReleaseAsset[];
}

export interface UpdateCheckResult {
  status: 'available' | 'up-to-date' | 'error';
  currentVersion: string;
  latestVersion?: string;
  tagName?: string;
  releaseName?: string;
  releaseUrl?: string;
  downloadUrl?: string;
  assetName?: string | null;
  assetSize?: number | null;
  publishedAt?: string | null;
  notes?: string;
  checkedAt: number;
  error?: string;
}

function parseVersion(value: unknown): { core: number[]; prerelease: string[] } | null {
  const raw = String(value ?? '').trim().replace(/^v/i, '').split('+')[0];
  const match = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/.exec(raw);
  if (!match) return null;
  return {
    core: [Number(match[1]), Number(match[2]), Number(match[3])],
    prerelease: match[4] ? match[4].split('.') : []
  };
}

export function normaliseVersion(value: unknown): string {
  const raw = String(value ?? '').trim().replace(/^v/i, '');
  return parseVersion(raw) ? raw : '';
}

/** Semver comparison; null when either version is invalid. */
export function compareVersions(a: unknown, b: unknown): number | null {
  const left = parseVersion(a);
  const right = parseVersion(b);
  if (!left || !right) return null;
  for (let index = 0; index < 3; index += 1) {
    if (left.core[index] !== right.core[index]) {
      return left.core[index] > right.core[index] ? 1 : -1;
    }
  }
  if (left.prerelease.length === 0 && right.prerelease.length === 0) return 0;
  if (left.prerelease.length === 0) return 1;
  if (right.prerelease.length === 0) return -1;
  const length = Math.max(left.prerelease.length, right.prerelease.length);
  for (let index = 0; index < length; index += 1) {
    const l = left.prerelease[index];
    const r = right.prerelease[index];
    if (l === undefined) return -1;
    if (r === undefined) return 1;
    if (l === r) continue;
    const lNumeric = /^\d+$/.test(l);
    const rNumeric = /^\d+$/.test(r);
    if (lNumeric && rNumeric) return Number(l) > Number(r) ? 1 : -1;
    if (lNumeric !== rNumeric) return lNumeric ? -1 : 1;
    return l > r ? 1 : -1;
  }
  return 0;
}

function detectBrowserPlatform(): string {
  if (typeof navigator === 'undefined') return 'linux';
  const description = `${navigator.platform || ''} ${navigator.userAgent || ''}`.toLowerCase();
  if (description.includes('win')) return 'win32';
  if (description.includes('mac')) return 'darwin';
  return 'linux';
}

export function selectReleaseAsset(
  assets: UpdateReleaseAsset[] | undefined,
  platform = detectBrowserPlatform()
): { name: string; url: string; size: number | null } | null {
  if (!Array.isArray(assets)) return null;
  const usable = assets.filter(
    asset =>
      asset &&
      typeof asset.name === 'string' &&
      /^https:\/\//i.test(String(asset.browser_download_url || asset.url || ''))
  );
  if (usable.length === 0) return null;
  const firstMatch = (patterns: RegExp[]) => {
    for (const pattern of patterns) {
      const found = usable.find(asset => pattern.test(asset.name as string));
      if (found) return found;
    }
    return null;
  };

  let asset: UpdateReleaseAsset | null = null;
  if (platform === 'win32' || platform === 'Windows') {
    asset = firstMatch([
      /^LivePsalms-Setup\.exe$/i,
      /Setup.*\.exe$/i,
      /Portable.*\.exe$/i,
      /\.exe$/i
    ]);
  } else if (platform === 'darwin' || platform === 'mac' || platform === 'macOS') {
    asset = firstMatch([/\.dmg$/i, /\.pkg$/i, /\.zip$/i, /mac|darwin/i]);
  } else {
    asset = firstMatch([
      /^LivePsalms-Ubuntu.*\.deb$/i,
      /\.deb$/i,
      /\.AppImage$/i,
      /linux|ubuntu/i
    ]);
  }
  if (!asset || typeof asset.name !== 'string') return null;
  return {
    name: asset.name,
    url: (asset.browser_download_url || asset.url) as string,
    size: typeof asset.size === 'number' ? asset.size : null
  };
}

export function evaluateReleasePayload({
  currentVersion,
  release,
  platform = detectBrowserPlatform(),
  repository = APP_REPOSITORY,
  checkedAt = Date.now()
}: {
  currentVersion: string;
  release: GitHubReleasePayload | null | undefined;
  platform?: string;
  repository?: string;
  checkedAt?: number;
}): UpdateCheckResult {
  const current = normaliseVersion(currentVersion);
  if (!current) {
    return {
      status: 'error',
      currentVersion: String(currentVersion ?? ''),
      checkedAt,
      error: 'The installed app version could not be read.'
    };
  }
  if (!release || typeof release !== 'object') {
    return {
      status: 'error',
      currentVersion: current,
      checkedAt,
      error: 'GitHub returned an empty release response.'
    };
  }
  const tagName = String(release.tag_name || '').trim();
  const latest = normaliseVersion(tagName);
  if (!latest) {
    return {
      status: 'error',
      currentVersion: current,
      checkedAt,
      error: 'The latest GitHub release has no valid version tag.'
    };
  }

  const releaseUrl =
    typeof release.html_url === 'string' && /^https:\/\//i.test(release.html_url)
      ? release.html_url
      : `https://github.com/${repository}/releases/tag/${encodeURIComponent(
          tagName || `v${latest}`
        )}`;
  const base = {
    currentVersion: current,
    latestVersion: latest,
    tagName: tagName || `v${latest}`,
    releaseName:
      typeof release.name === 'string' && release.name.trim()
        ? release.name.trim()
        : `Live Psalms v${latest}`,
    releaseUrl,
    publishedAt: typeof release.published_at === 'string' ? release.published_at : null,
    notes: typeof release.body === 'string' ? release.body.slice(0, 4000) : '',
    checkedAt
  };
  const comparison = compareVersions(latest, current);
  if (comparison !== null && comparison > 0) {
    const asset = selectReleaseAsset(release.assets, platform);
    return {
      status: 'available',
      ...base,
      downloadUrl: asset?.url || releaseUrl,
      assetName: asset?.name || null,
      assetSize: asset?.size ?? null
    };
  }
  return {
    status: 'up-to-date',
    ...base,
    downloadUrl: releaseUrl,
    assetName: null,
    assetSize: null
  };
}

async function checkFromGitHub({
  currentVersion,
  platform,
  fetchImpl,
  timeoutMs,
  now
}: {
  currentVersion: string;
  platform?: string;
  fetchImpl?: typeof fetch;
  timeoutMs: number;
  now: () => number;
}): Promise<UpdateCheckResult> {
  const checkedAt = now();
  const current = normaliseVersion(currentVersion);
  if (!current) {
    return {
      status: 'error',
      currentVersion: String(currentVersion ?? ''),
      checkedAt,
      error: 'The installed app version could not be read.'
    };
  }
  const fetcher = fetchImpl ?? (typeof fetch === 'function' ? fetch : undefined);
  if (!fetcher) {
    return {
      status: 'error',
      currentVersion: current,
      checkedAt,
      error: 'This build cannot check for updates.'
    };
  }
  const controller = typeof AbortController !== 'undefined' ? new AbortController() : null;
  const timer = setTimeout(() => controller?.abort(), Math.max(1000, timeoutMs));
  try {
    const response = await fetcher(
      `https://api.github.com/repos/${APP_REPOSITORY}/releases/latest`,
      {
        method: 'GET',
        headers: { Accept: 'application/vnd.github+json' },
        signal: controller?.signal
      }
    );
    if (!response.ok) {
      let message = `Update server responded with ${response.status}.`;
      if (response.status === 404) message = 'No published update was found on GitHub yet.';
      else if (response.status === 403 || response.status === 429) {
        message = 'GitHub rate-limited the update check. Try again later.';
      }
      return { status: 'error', currentVersion: current, checkedAt, error: message };
    }
    const payload = (await response.json()) as GitHubReleasePayload;
    return evaluateReleasePayload({
      currentVersion: current,
      release: payload,
      platform: platform ?? detectBrowserPlatform(),
      checkedAt
    });
  } catch (error) {
    const aborted = error instanceof Error && error.name === 'AbortError';
    return {
      status: 'error',
      currentVersion: current,
      checkedAt,
      error: aborted
        ? 'The update check timed out. Check your internet connection.'
        : error instanceof Error && error.message
        ? error.message
        : 'Could not reach the update server.'
    };
  } finally {
    clearTimeout(timer);
  }
}

export async function checkForAppUpdate(options: {
  currentVersion?: string;
  platform?: string;
  fetchImpl?: typeof fetch;
  timeoutMs?: number;
  now?: () => number;
} = {}): Promise<UpdateCheckResult> {
  const ipc = getElectronIpc();
  if (ipc) {
    try {
      const result = await ipc.invoke<UpdateCheckResult>('check-for-update');
      if (result && typeof result === 'object' && typeof result.status === 'string') {
        return result;
      }
      return {
        status: 'error',
        currentVersion: options.currentVersion ?? APP_VERSION,
        checkedAt: (options.now ?? Date.now)(),
        error: 'The update service returned an unexpected response.'
      };
    } catch (error) {
      return {
        status: 'error',
        currentVersion: options.currentVersion ?? APP_VERSION,
        checkedAt: (options.now ?? Date.now)(),
        error:
          error instanceof Error && error.message
            ? error.message
            : 'Could not reach the update service.'
      };
    }
  }
  return checkFromGitHub({
    currentVersion: options.currentVersion ?? APP_VERSION,
    platform: options.platform,
    fetchImpl: options.fetchImpl,
    timeoutMs: options.timeoutMs ?? 8000,
    now: options.now ?? Date.now
  });
}
