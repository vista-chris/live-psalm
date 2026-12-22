<#
.SYNOPSIS
  Builds the Windows NDI receiver (ndi_receiver.exe) with MinGW-w64 gcc.

.DESCRIPTION
  The Linux Makefile cannot build the Windows binary: it links libjpeg and
  libdl and emits an ELF PIE.  This script compiles the same sources with
  MinGW-w64 instead, where

    * threads come from winpthreads (the POSIX pthread API),
    * sockets come from ws2_32,
    * JPEG encoding comes from the OS Windows Imaging Component, so the
      receiver has no third-party runtime DLL to ship.

  The result is statically linked against the MinGW runtime so the packaged
  app only depends on DLLs that ship with Windows.

.PARAMETER Compiler
  Explicit path to a MinGW gcc.  Discovered automatically when omitted.

.PARAMETER Output
  Output path for the executable.  Defaults to native\ndi_receiver.exe.
#>
[CmdletBinding()]
param(
  [string]$Compiler,
  [string]$Output
)

$ErrorActionPreference = 'Stop'
$nativeDir = Split-Path -Parent $MyInvocation.MyCommand.Path

function Find-MingwGcc {
  param([string]$Explicit)

  if ($Explicit) {
    if (-not (Test-Path $Explicit)) { throw "The compiler passed in -Compiler was not found: $Explicit" }
    return (Resolve-Path $Explicit).Path
  }

  foreach ($name in @('x86_64-w64-mingw32-gcc.exe', 'gcc.exe')) {
    $command = Get-Command $name -ErrorAction SilentlyContinue
    if ($command) { return $command.Source }
  }

  # WinGet installs WinLibs under LocalAppData\Microsoft\WinGet\Packages.
  $wingetRoot = Join-Path $env:LOCALAPPDATA 'Microsoft\WinGet\Packages'
  if (Test-Path $wingetRoot) {
    $found = Get-ChildItem $wingetRoot -Filter 'x86_64-w64-mingw32-gcc.exe' -Recurse -ErrorAction SilentlyContinue |
      Select-Object -First 1
    if ($found) { return $found.FullName }
  }

  foreach ($candidate in @(
      'C:\msys64\mingw64\bin\x86_64-w64-mingw32-gcc.exe',
      'C:\msys64\mingw64\bin\gcc.exe',
      'C:\tools\mingw64\bin\x86_64-w64-mingw32-gcc.exe',
      'C:\mingw64\bin\gcc.exe',
      'C:\WinLibs\mingw64\bin\gcc.exe',
      'C:\Program Files\WinLibs\mingw64\bin\gcc.exe')) {
    if (Test-Path $candidate) { return $candidate }
  }

  return $null
}

$gcc = Find-MingwGcc -Explicit $Compiler
if (-not $gcc) {
  throw @"
No MinGW-w64 gcc found.

Install one of these and re-run:

  winget install --id BrechtSanders.WinLibs.POSIX.UCRT --exact    # portable, no admin
  winget install --id MSYS2.MSYS2 --exact                        # full MSYS2

The NDI receiver is written for POSIX threads, so use a "POSIX threads"
(POSIX.UCRT / POSIX.MSVCRT) build, not the MCF one.
"@
}

$gccDir = Split-Path -Parent $gcc
$env:PATH = "$gccDir;$env:PATH"

if (-not $Output) { $Output = Join-Path $nativeDir 'ndi_receiver.exe' }
if (Test-Path $Output) { Remove-Item $Output -Force }

$version = (& $gcc --version | Select-Object -First 1)
Write-Host "Compiler : $version"
Write-Host "Building : $Output"

$sources = @(
  (Join-Path $nativeDir 'ndi_receiver.c'),
  (Join-Path $nativeDir 'frame_hub.c')
)

$gccArgs = @(
  '-O2', '-g',
  '-Wall', '-Wextra', '-Wno-unused-parameter',
  # The vendored NDI 6 headers still declare the deprecated NDI 4 structs.
  '-Wno-deprecated-declarations',
  # Stack protection is cheap and works on both toolchains.
  '-fstack-protector-strong',
  # POSIX threads via winpthreads.
  '-pthread',
  '-I', (Join-Path $nativeDir 'ndi/include'),
  '-o', $Output
) + $sources + @(
  # Self-contained: no libgcc/winpthread DLL to ship beside the exe.
  '-static', '-static-libgcc',
  # JPEG through the OS codec; sockets, COM and GUIDs from the system.
  '-lwindowscodecs', '-lole32', '-loleaut32', '-luuid', '-lws2_32', '-lwinpthread',
  # PE hardening: ASLR (also with high entropy) and DEP.
  '-Wl,--dynamicbase', '-Wl,--nxcompat', '-Wl,--high-entropy-va'
)

& $gcc @gccArgs
if ($LASTEXITCODE -ne 0) { throw "gcc failed with exit code $LASTEXITCODE" }
if (-not (Test-Path $Output)) { throw "gcc reported success but $Output is missing" }

$size = [math]::Round((Get-Item $Output).Length / 1KB, 1)
Write-Host "Built    : $Output ($size KB)"
Write-Host "Hint     : run '& '$Output' --version' to smoke-test it."

# Native D3D11 broadcast renderer / shared-texture projector core.
# It is Windows-only (Direct3D 11) and shares the same MinGW toolchain.
$gxx = Join-Path $gccDir 'g++.exe'
if (-not (Test-Path $gxx)) {
  throw "g++.exe was not found next to gcc at $gccDir. Install a MinGW-w64 C++ toolchain."
}
$rendererDir = Join-Path $nativeDir 'render'
$rendererSource = Join-Path $rendererDir 'live_psalms_renderer.cpp'
$rendererOutput = Join-Path $rendererDir 'live_psalms_renderer.exe'
if (Test-Path $rendererOutput) { Remove-Item $rendererOutput -Force }
Write-Host "Building : $rendererOutput"
& $gxx @(
  '-std=c++17', '-O2', '-g', '-Wall', '-Wextra', '-Wno-unused-parameter',
  '-fstack-protector-strong',
  '-I', $rendererDir,
  '-o', $rendererOutput, $rendererSource,
  '-ld3d11', '-ldxgi', '-ld3dcompiler', '-ld2d1', '-ldwrite', '-lwindowscodecs', '-lgdi32', '-luser32', '-lole32',
  '-lmfplat', '-lmfreadwrite', '-lmfuuid', '-lmf', '-lpropsys',
  '-luuid',
  '-lws2_32',
  '-static', '-static-libgcc', '-static-libstdc++',
  '-Wl,--dynamicbase', '-Wl,--nxcompat', '-Wl,--high-entropy-va'
)
if ($LASTEXITCODE -ne 0) { throw "g++ failed with exit code $LASTEXITCODE" }
if (-not (Test-Path $rendererOutput)) { throw "g++ reported success but $rendererOutput is missing" }
$rendererSize = [math]::Round((Get-Item $rendererOutput).Length / 1KB, 1)
Write-Host "Built    : $rendererOutput ($rendererSize KB)"
Write-Host "Hint     : run '& '$rendererOutput' --selftest' to verify shared-texture projection."
