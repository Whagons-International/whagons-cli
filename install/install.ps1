# Install the whagons CLI on Windows:
#
#   irm https://docs.staging.whagons.com/install.ps1 | iex
#
# Options (environment variables):
#   WHAGONS_VERSION      version to install (default: latest)
#   WHAGONS_INSTALL_DIR  target directory (default: %LOCALAPPDATA%\Programs\whagons)
#   WHAGONS_NPM_REGISTRY registry mirror (default: https://registry.npmjs.org)
#
# The binary comes from the whagons-cli-windows-<arch> npm package and is checked
# against the registry's sha512 integrity hash before it is installed.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$version = if ($env:WHAGONS_VERSION) { $env:WHAGONS_VERSION } else { 'latest' }
$registry = if ($env:WHAGONS_NPM_REGISTRY) { $env:WHAGONS_NPM_REGISTRY.TrimEnd('/') } else { 'https://registry.npmjs.org' }
$installDir = if ($env:WHAGONS_INSTALL_DIR) { $env:WHAGONS_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA 'Programs\whagons' }

$osArch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture
$arch = if ($osArch -eq [System.Runtime.InteropServices.Architecture]::Arm64) { 'arm64' } else { 'x64' }
$pkg = "whagons-cli-windows-$arch"

if ($version -eq 'latest') {
  $version = (Invoke-RestMethod -UseBasicParsing "$registry/whagons/latest").version
  if (-not $version) { throw 'Could not find the latest whagons version.' }
}
$meta = Invoke-RestMethod -UseBasicParsing "$registry/$pkg/$version"
$tarball = $meta.dist.tarball
$integrity = $meta.dist.integrity
if (-not $tarball) { throw "No download for $pkg@$version." }

$tmp = Join-Path ([IO.Path]::GetTempPath()) ("whagons-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
  Write-Host "Downloading whagons $version for windows-$arch..."
  $tgz = Join-Path $tmp 'pkg.tgz'
  Invoke-WebRequest -UseBasicParsing -Uri $tarball -OutFile $tgz

  if ($integrity -like 'sha512-*') {
    $sha = [System.Security.Cryptography.SHA512]::Create()
    $stream = [IO.File]::OpenRead($tgz)
    try { $actual = [Convert]::ToBase64String($sha.ComputeHash($stream)) } finally { $stream.Dispose() }
    if ("sha512-$actual" -ne $integrity) { throw "Integrity check failed for $pkg@$version." }
  }

  # tar.exe ships with Windows 10 1803 and later.
  tar -xzf $tgz -C $tmp
  if ($LASTEXITCODE -ne 0) { throw 'Could not extract the package (tar.exe failed).' }

  New-Item -ItemType Directory -Force -Path $installDir | Out-Null
  $target = Join-Path $installDir 'whagons.exe'
  if (Test-Path $target) {
    $old = "$target.old"
    Remove-Item -Force -ErrorAction SilentlyContinue $old
    Rename-Item -Path $target -NewName 'whagons.exe.old'
  }
  Copy-Item -Force (Join-Path $tmp 'package\bin\whagons.exe') $target
  Copy-Item -Force $target (Join-Path $installDir 'whagons-mcp.exe')
}
finally {
  Remove-Item -Recurse -Force -ErrorAction SilentlyContinue $tmp
}

$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not (($userPath -split ';') -contains $installDir)) {
  $newPath = if ($userPath) { "$userPath;$installDir" } else { $installDir }
  [Environment]::SetEnvironmentVariable('Path', $newPath, 'User')
  $env:Path = "$env:Path;$installDir"
  Write-Host "Added $installDir to your PATH (open a new terminal to pick it up)."
}

Write-Host "Installed whagons $version to $target"
Write-Host ''
Write-Host 'Next: whagons auth login'
