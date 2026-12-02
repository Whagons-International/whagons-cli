# Install the prebuilt Whagons CLI & MCP server (whagons-mcp) on Windows.
# Verifies the SHA-256 digest against SHA256SUMS.txt before extracting.
$ErrorActionPreference = "Stop"

$Repo = if ($env:WHAGONS_MCP_REPO) { $env:WHAGONS_MCP_REPO } else { "Whagons-International/whagons-cli" }
$Tag = if ($env:WHAGONS_MCP_TAG) { $env:WHAGONS_MCP_TAG } else { "whagons-mcp-v0.1.0" }
$InstallDir = if ($env:WHAGONS_MCP_INSTALL_DIR) { $env:WHAGONS_MCP_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "Whagons\bin" }

$Asset = "whagons-mcp-windows-x86_64.zip"
$BaseUrl = "https://github.com/$Repo/releases/download/$Tag"
$TmpDir = Join-Path ([System.IO.Path]::GetTempPath()) ("whagons-mcp-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $TmpDir | Out-Null

try {
    $ZipPath = Join-Path $TmpDir $Asset
    $SumsPath = Join-Path $TmpDir "SHA256SUMS.txt"

    Write-Host "Downloading $Asset ($Tag)..."
    Invoke-WebRequest -Uri "$BaseUrl/$Asset" -OutFile $ZipPath
    Invoke-WebRequest -Uri "$BaseUrl/SHA256SUMS.txt" -OutFile $SumsPath

    $ExpectedLine = (Get-Content $SumsPath | Where-Object { $_ -match "\s$([regex]::Escape($Asset))$" } | Select-Object -First 1)
    if (-not $ExpectedLine) {
        throw "Checksum entry for $Asset not found in SHA256SUMS.txt"
    }
    $Expected = ($ExpectedLine -split "\s+")[0].ToLowerInvariant()
    $Actual = (Get-FileHash -Algorithm SHA256 -Path $ZipPath).Hash.ToLowerInvariant()
    if ($Expected -ne $Actual) {
        throw "Checksum mismatch for $Asset! Expected $Expected, got $Actual."
    }

    Expand-Archive -Path $ZipPath -DestinationPath $TmpDir -Force
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    Copy-Item -Path (Join-Path $TmpDir "whagons-mcp.exe") -Destination (Join-Path $InstallDir "whagons-mcp.exe") -Force

    $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
    if ($UserPath -notlike "*$InstallDir*") {
        [Environment]::SetEnvironmentVariable("Path", "$UserPath;$InstallDir", "User")
        Write-Host "Added $InstallDir to your User PATH (restart your terminal to pick it up)."
    }

    Write-Host "Installed whagons-mcp.exe to $InstallDir\whagons-mcp.exe"
    & (Join-Path $InstallDir "whagons-mcp.exe") --version
} finally {
    Remove-Item -Recurse -Force $TmpDir -ErrorAction SilentlyContinue
}
