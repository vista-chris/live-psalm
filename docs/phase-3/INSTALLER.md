# Live Psalm 2.0 — Linux installer

## Built artifact

- Installer: `dist/live-psalm_0.1.0_amd64.deb`
- Checksums: `dist/SHA256SUMS`
- Package: `live-psalm` version `0.1.0`, architecture `amd64`
- Built binary: stripped release build, 45 MB installed binary, 15 MB `.deb`
- Build host: Ubuntu 26.04 LTS (resolute), glibc 2.43, rustc/cargo 1.100.1

The package contains:

- `/usr/bin/live-psalm`
- `/usr/share/applications/live-psalm.desktop`
- hicolor app icons from 16×16 through 512×512
- `/usr/share/doc/live-psalm/` with README, copyright, Inter OFL licence and
  bundled Bible licence notes
- best-effort desktop/icon cache refresh scripts

## Install

From the repository directory:

```bash
sudo apt install ./dist/live-psalm_0.1.0_amd64.deb
```

`apt` resolves and installs the runtime dependencies. `sudo dpkg -i` also works
if the dependencies listed by `dpkg-deb -f dist/live-psalm_0.1.0_amd64.deb Depends`
are already installed.

Launch **Live Psalm** from the desktop application menu or run:

```bash
live-psalm
```

The application stores user content in the standard per-user XDG directories:

- configuration: `~/.config/live-psalm/`
- content database and backups: `~/.local/share/live-psalm/`
- logs: `~/.local/state/live-psalm/logs/`

The package does not create system-wide user data and does not bundle a
network, browser or WebView runtime.

## Uninstall

```bash
sudo apt remove live-psalm
```

Removing the package preserves user content. To remove user content as well,
delete the three XDG directories listed above.

## Compatibility

The binary requires glibc 2.43 or newer (declared as `libc6 (>= 2.43)`), so this
particular build targets Ubuntu 26.04 / Debian testing-or-newer amd64 systems.
For an older distribution, rebuild the package inside that distribution with:

```bash
./scripts/build-linux-deb.sh
```

The script builds the optimized binary, stages the desktop entry, icons and
documentation, writes the Debian control metadata and produces both the `.deb`
and `dist/SHA256SUMS`. Set `SKIP_BUILD=1` to reuse an existing
`target/release/live-psalm`.

Linux build prerequisites are listed in
[docs/phase-1/BUILD_LINUX.md](../phase-1/BUILD_LINUX.md). In particular Slint's
font backend needs `pkg-config` and `libfontconfig1-dev` (or
`libfontconfig-dev`) at build time.

## Verification performed

- `dpkg-deb --info` and `dpkg-deb --contents` inspected the control fields,
  dependencies, doc files, desktop entry and icons.
- `desktop-file-validate` passed for the packaged desktop entry.
- The `.deb` was extracted with `dpkg-deb -x`; the packaged binary was then run
  under the native headless smoke script (`scripts/smoke-linux.sh`), which
  created the real Slint window under Xvfb, initialized the core, seeded
  content, opened and closed a SQLite session, wrote structured logs and shut
  down cleanly.
- Runtime dependency package names were checked on the build host; all are
  available in the Ubuntu repositories.
- A physical desktop install through `apt` was not performed in this
  environment (no interactive sudo approval); the supplied package is intended
  for the operator to install and test directly.
