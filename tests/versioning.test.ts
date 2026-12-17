import { execFileSync, spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describe, expect, it } from 'vitest';

const root = fileURLToPath(new URL('..', import.meta.url));
const script = resolve(root, 'scripts/version.cjs');
const pkg = JSON.parse(readFileSync(resolve(root, 'package.json'), 'utf8'));

describe('release versioning', () => {
  it('keeps package.json, VERSION, lockfile and changelog on the same semantic version', () => {
    expect(pkg.version).toMatch(/^\d+\.\d+\.\d+$/);
    expect(readFileSync(resolve(root, 'VERSION'), 'utf8').trim()).toBe(pkg.version);
    const lock = JSON.parse(readFileSync(resolve(root, 'package-lock.json'), 'utf8'));
    expect(lock.version).toBe(pkg.version);
    expect(lock.packages[''].version).toBe(pkg.version);
    const changelog = readFileSync(resolve(root, 'CHANGELOG.md'), 'utf8');
    expect(changelog).toContain(`## [${pkg.version}]`);
    const output = execFileSync(process.execPath, [script, 'check'], { cwd: root, encoding: 'utf8' });
    expect(output).toContain(`OK: version ${pkg.version}`);
  });

  it('derives the git tag from the package version', () => {
    const tag = execFileSync(process.execPath, [script, 'tag'], { cwd: root, encoding: 'utf8' }).trim();
    expect(tag).toBe(`v${pkg.version}`);
    const ok = spawnSync(process.execPath, [script, 'check-tag', tag], { cwd: root, encoding: 'utf8' });
    expect(ok.status).toBe(0);
    const wrong = spawnSync(process.execPath, [script, 'check-tag', 'v0.0.0'], { cwd: root, encoding: 'utf8' });
    expect(wrong.status).not.toBe(0);
    expect(wrong.stderr).toContain('does not match package version');
  });

  it('documents the current release and previous semantic versions in the changelog', () => {
    const changelog = readFileSync(resolve(root, 'CHANGELOG.md'), 'utf8');
    expect(changelog).toContain(`## [${pkg.version}] - 2026-12-17`);
    expect(changelog).toContain('## [1.1.0] - 2026-12-06');
    expect(changelog).toContain('## [1.0.0] - 2026-10-16');
    for (const scriptName of ['version:show', 'version:check', 'release:all']) {
      expect(pkg.scripts[scriptName]).toBeTruthy();
    }
    expect(pkg.scripts['release:all']).not.toContain('v1.1.0');
  });
});
