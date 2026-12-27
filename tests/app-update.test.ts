import { createRequire } from 'node:module';
import { describe, expect, it, vi } from 'vitest';
import {
  compareVersions as compareBrowserVersions,
  evaluateReleasePayload as evaluateBrowserRelease,
  normaliseVersion as normaliseBrowserVersion,
  selectReleaseAsset
} from '../src/services/appUpdate';

const require = createRequire(import.meta.url);
const updateCheck = require('../electron/update-check.cjs') as {
  compareVersions: (a: string, b: string) => number | null;
  normaliseVersion: (value: unknown) => string;
  selectAsset: (
    assets: Array<{ name: string; browser_download_url?: string; url?: string; size?: number }>,
    platform: string
  ) => { name: string; url: string; size: number | null } | null;
  evaluateReleasePayload: (input: Record<string, unknown>) => Record<string, any>;
  checkForUpdate: (input: Record<string, unknown>) => Promise<Record<string, any>>;
};

const release = {
  tag_name: 'v1.6.0',
  name: 'Live Psalms 1.6.0',
  html_url: 'https://github.com/vista-chris/live-psalm/releases/tag/v1.6.0',
  published_at: '2026-12-27T10:00:00Z',
  body: 'Safe area and header clock.',
  assets: [
    {
      name: 'LivePsalms-Setup.exe',
      browser_download_url:
        'https://github.com/vista-chris/live-psalm/releases/download/v1.6.0/LivePsalms-Setup.exe',
      size: 12345
    },
    {
      name: 'LivePsalms-Ubuntu-amd64.deb',
      browser_download_url:
        'https://github.com/vista-chris/live-psalm/releases/download/v1.6.0/LivePsalms-Ubuntu-amd64.deb',
      size: 23456
    }
  ]
};

describe('semver comparison', () => {
  it('matches between the Electron helper and browser fallback', () => {
    const cases: Array<[string, string, number | null]> = [
      ['1.5.39', '1.5.39', 0],
      ['v1.6.0', '1.5.39', 1],
      ['1.5.39', '1.6.0', -1],
      ['1.5.39', '1.5.40', -1],
      ['1.6.0-beta.1', '1.6.0', -1],
      ['1.6.0', '1.6.0-beta.2', 1],
      ['1.6.0-beta.2', '1.6.0-beta.10', -1],
      ['not-a-version', '1.0.0', null]
    ];
    for (const [a, b, expected] of cases) {
      expect(updateCheck.compareVersions(a, b)).toBe(expected);
      expect(compareBrowserVersions(a, b)).toBe(expected);
    }
  });

  it('normalises v-prefixed versions and rejects malformed values', () => {
    expect(updateCheck.normaliseVersion(' v1.5.39+build.7 ')).toBe('1.5.39+build.7');
    expect(normaliseBrowserVersion('v2.0.0')).toBe('2.0.0');
    expect(updateCheck.normaliseVersion('latest')).toBe('');
    expect(normaliseBrowserVersion(undefined)).toBe('');
  });
});

describe('release asset selection', () => {
  it('picks the Windows installer, the Linux deb and the release fallback', () => {
    expect(updateCheck.selectAsset(release.assets, 'win32')?.name).toBe('LivePsalms-Setup.exe');
    expect(selectReleaseAsset(release.assets, 'win32')?.name).toBe('LivePsalms-Setup.exe');
    expect(updateCheck.selectAsset(release.assets, 'linux')?.name).toBe(
      'LivePsalms-Ubuntu-amd64.deb'
    );
    expect(selectReleaseAsset(release.assets, 'linux')?.name).toBe(
      'LivePsalms-Ubuntu-amd64.deb'
    );
    expect(updateCheck.selectAsset(release.assets, 'darwin')).toBeNull();
  });

  it('ignores assets with non-https download URLs', () => {
    const unsafe = [
      {
        name: 'LivePsalms-Setup.exe',
        browser_download_url: 'javascript:alert(1)',
        size: 10
      }
    ];
    expect(updateCheck.selectAsset(unsafe, 'win32')).toBeNull();
    expect(selectReleaseAsset(unsafe, 'win32')).toBeNull();
  });
});

describe('release evaluation', () => {
  it('reports a newer release for the current platform', () => {
    const result = updateCheck.evaluateReleasePayload({
      currentVersion: '1.5.39',
      release,
      platform: 'linux',
      checkedAt: 1700000000000
    });
    expect(result).toMatchObject({
      status: 'available',
      currentVersion: '1.5.39',
      latestVersion: '1.6.0',
      tagName: 'v1.6.0',
      assetName: 'LivePsalms-Ubuntu-amd64.deb',
      assetSize: 23456,
      checkedAt: 1700000000000
    });
    expect(result.downloadUrl).toContain('LivePsalms-Ubuntu-amd64.deb');
    expect(result.releaseUrl).toBe(release.html_url);
    expect(result.notes).toContain('Safe area');
  });

  it('reports up-to-date when the installed version is current or newer', () => {
    const same = updateCheck.evaluateReleasePayload({
      currentVersion: '1.6.0',
      release
    });
    expect(same.status).toBe('up-to-date');
    expect(same.downloadUrl).toBe(release.html_url);
    const newer = updateCheck.evaluateReleasePayload({
      currentVersion: '1.7.0',
      release
    });
    expect(newer.status).toBe('up-to-date');
  });

  it('returns structured errors for bad versions or payloads', () => {
    expect(
      updateCheck.evaluateReleasePayload({ currentVersion: 'bad', release }).status
    ).toBe('error');
    expect(
      updateCheck.evaluateReleasePayload({ currentVersion: '1.5.39', release: null }).status
    ).toBe('error');
    expect(
      updateCheck.evaluateReleasePayload({
        currentVersion: '1.5.39',
        release: { tag_name: 'no-version' }
      }).status
    ).toBe('error');
  });

  it('keeps the browser fallback in agreement with the Electron helper', () => {
    const browser = evaluateBrowserRelease({
      currentVersion: '1.5.39',
      release,
      platform: 'win32',
      checkedAt: 1700000000000
    });
    expect(browser).toMatchObject({
      status: 'available',
      latestVersion: '1.6.0',
      assetName: 'LivePsalms-Setup.exe',
      downloadUrl: expect.stringContaining('LivePsalms-Setup.exe')
    });
  });
});

describe('update fetch helper', () => {
  it('parses a successful GitHub API response', async () => {
    const fetchImpl = vi.fn(async () => ({
      ok: true,
      status: 200,
      json: async () => release
    }));
    const result = await updateCheck.checkForUpdate({
      currentVersion: '1.5.39',
      platform: 'win32',
      fetchImpl,
      now: () => 1234
    });
    expect(fetchImpl).toHaveBeenCalledTimes(1);
    const [url, options] = fetchImpl.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe('https://api.github.com/repos/vista-chris/live-psalm/releases/latest');
    expect(options.headers).toMatchObject({ Accept: 'application/vnd.github+json' });
    expect(result.status).toBe('available');
    expect(result.checkedAt).toBe(1234);
  });

  it('turns rate limits and network failures into user-facing errors', async () => {
    const limited = await updateCheck.checkForUpdate({
      currentVersion: '1.5.39',
      fetchImpl: async () => ({ ok: false, status: 429 })
    });
    expect(limited.status).toBe('error');
    expect(limited.error).toContain('rate-limited');

    const offline = await updateCheck.checkForUpdate({
      currentVersion: '1.5.39',
      fetchImpl: async () => {
        throw new Error('network down');
      }
    });
    expect(offline.status).toBe('error');
    expect(offline.error).toBe('network down');
  });

  it('handles a missing release and an invalid local version', async () => {
    const missing = await updateCheck.checkForUpdate({
      currentVersion: '1.5.39',
      fetchImpl: async () => ({ ok: false, status: 404 })
    });
    expect(missing.status).toBe('error');
    expect(missing.error).toContain('No published update');

    const fetchImpl = vi.fn();
    const invalid = await updateCheck.checkForUpdate({ currentVersion: '', fetchImpl });
    expect(invalid.status).toBe('error');
    expect(fetchImpl).not.toHaveBeenCalled();
  });
});
