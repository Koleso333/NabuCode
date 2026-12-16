# One-file alwaysend: release server (nabu.exe) embedded into build\release\alwaysend-tauri.exe
$ErrorActionPreference = 'Stop'

function Invoke-Step {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE." }
}

$alwaysend = Split-Path -Parent $PSScriptRoot
$root = Split-Path -Parent $alwaysend

$previousServer = $env:NABUCODE_SERVER_EXE
$previousPanel = $env:NABUCODE_PANEL_DIR
Push-Location -LiteralPath $root
try {
    $env:NABUCODE_PANEL_DIR = Join-Path $alwaysend 'build\panel'
    $metadata = Invoke-Step cargo @('metadata', '--no-deps', '--format-version', '1') | ConvertFrom-Json
    # The side panel of the Chrome extension goes into build\panel first: nabu.exe carries the extension
    Invoke-Step npm.cmd @('run', 'build:panel', '--prefix', $alwaysend)
    Invoke-Step cargo @('build', '--release', '-p', 'nabu-server')
    $env:NABUCODE_SERVER_EXE = Join-Path $metadata.target_directory 'release\nabu.exe'

    Set-Location -LiteralPath $alwaysend
    Invoke-Step npm.cmd @('run', 'tauri', '--', 'build', '--no-bundle', '--features', 'embed-server')
} finally {
    $env:NABUCODE_SERVER_EXE = $previousServer
    $env:NABUCODE_PANEL_DIR = $previousPanel
    Pop-Location
}
