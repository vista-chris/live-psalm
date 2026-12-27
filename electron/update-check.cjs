/*
 * Update checking against the public GitHub Releases feed.
 *
 * The app ships installers through GitHub Releases (see
 * .github/workflows/release.yml), so a lightweight release check needs no
 * extra runtime dependency: read /releases/latest, compare semver, and point
 * the operator at the matching platform asset. Installation stays an explicit
 * operator action, matching myPresenter's "you choose when to update" model.
 */
'use strict';

const DEFAULT_REPOSITORY = 'vista-chris/live-psalm';

function parseVersion(value) {
  const raw = String(value ?? '').trim().replace(/^v/i, '').split('+')[0];
  const match = /^(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z.-]+))?$/.exec(raw);
  if (!match) return null;
  return {
    core: [Number(match[1]), Number(match[2]), Number(match[3])],
    prerelease: match[4] ? match[4].split('.') : []
  };
}

function normaliseVersion(value) {
  const raw = String(value ?? '').trim().replace(/^v/i, '');
  return parseVersion(raw) ? raw : '';
}

/** Semver comparison: <0 when a < b, 0 when equal, >0 when a > b; null if invalid. */
function compareVersions(a, b) {
  const left = parseVersion(a);
  const right = parseVersion(b);
  if (!left || !right) return null;
  for (let index = 0; index < 3; index += 1) {
    if (left.core[index] !== right.core[index]) {
      return left.core[index] > right.core[index] ? 1 : -1;
    }
  }
  const leftPre = left.prerelease;
  const rightPre = right.prerelease;
  if (leftPre.length === 0 && rightPre.length === 0) return 0;
  if (leftPre.length === 0) return 1;
  if (rightPre.length === 0) return -1;
  const length = Math.max(leftPre.length, rightPre.length);
  for (let index = 0; index < length; index += 1) {
    const l = leftPre[index];
    const r = rightPre[index];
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

function selectAsset(assets, platform) {
  if (!Array.isArray(assets)) return null;
  const usable = assets.filter(
    asset =>
      asset &&
      typeof asset.name === 'string' &&
      /^https:\/\//i.test(String(asset.browser_download_url || asset.url || ''))
  );
  if (usable.length === 0) return null;
  const firstMatch = (patterns) => {
    for (const pattern of patterns) {
      const found = usable.find(asset => pattern.test(asset.name));
      if (found) return found;
    }
    return null;
  };

  let asset = null;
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
  if (!asset) return null;
  return {
    name: asset.name,
    url: asset.browser_download_url || asset.url,
    size: typeof asset.size === 'number' ? asset.size : null
  };
}

function releaseUrlFor(repository, tagName, latestVersion) {
  return `https://github.com/${repository}/releases/tag/${encodeURIComponent(
    tagName || `v${latestVersion}`
  )}`;
}

function evaluateReleasePayload({
  currentVersion,
  release,
  platform = process.platform,
  repository = DEFAULT_REPOSITORY,
  checkedAt = Date.now()
}) {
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
  const tagName = String(release.tag_name || release.tagName || '').trim();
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
      : releaseUrlFor(repository, tagName, latest);
  const comparison = compareVersions(latest, current);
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

  if (comparison !== null && comparison > 0) {
    const asset = selectAsset(release.assets, platform);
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

/**
 * Ask GitHub for the latest stable release. Never throws: network failures are
 * returned as `{ status: 'error', error }` so startup checks stay silent.
 */
async function checkForUpdate({
  currentVersion,
  repository = DEFAULT_REPOSITORY,
  platform = process.platform,
  fetchImpl = globalThis.fetch,
  timeoutMs = 8000,
  now = Date.now
}) {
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
  if (typeof fetchImpl !== 'function') {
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
    const response = await fetchImpl(
      `https://api.github.com/repos/${repository}/releases/latest`,
      {
        method: 'GET',
        headers: {
          Accept: 'application/vnd.github+json',
          'User-Agent': 'Live-Psalms-Update-Check',
          'X-GitHub-Api-Version': '2022-11-28'
        },
        signal: controller?.signal
      }
    );
    if (!response || !response.ok) {
      const status = response?.status;
      let message = `Update server responded with ${status ?? 'an error'}.`;
      if (status === 404) message = 'No published update was found on GitHub yet.';
      else if (status === 403 || status === 429) {
        message = 'GitHub rate-limited the update check. Try again later.';
      }
      return { status: 'error', currentVersion: current, checkedAt, error: message };
    }
    const payload = await response.json();
    return evaluateReleasePayload({
      currentVersion: current,
      release: payload,
      platform,
      repository,
      checkedAt
    });
  } catch (error) {
    const aborted = error?.name === 'AbortError';
    return {
      status: 'error',
      currentVersion: current,
      checkedAt,
      error: aborted
        ? 'The update check timed out. Check your internet connection.'
        : error?.message || 'Could not reach the update server.'
    };
  } finally {
    clearTimeout(timer);
  }
}

module.exports = {
  DEFAULT_REPOSITORY,
  compareVersions,
  normaliseVersion,
  parseVersion,
  selectAsset,
  evaluateReleasePayload,
  checkForUpdate
};
