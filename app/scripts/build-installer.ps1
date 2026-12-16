# Installer for alwaysend: NabuCode.exe with the release server (nabu.exe) next to it, as an NSIS setup
$ErrorActionPreference = 'Stop'

function Invoke-Step {
    param([string]$Program, [string[]]$Arguments)
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE." }
}

$alwaysend = Split-Path -Parent $PSScriptRoot
$root = Split-Path -Parent $alwaysend

$previousTarget = $env:CARGO_TARGET_DIR
$previousPanel = $env:NABUCODE_PANEL_DIR
Push-Location -LiteralPath $root
try {
    $env:NABUCODE_PANEL_DIR = Join-Path $alwaysend 'build\panel'
    $metadata = Invoke-Step cargo @('metadata', '--no-deps', '--format-version', '1') | ConvertFrom-Json
    Invoke-Step npm.cmd @('run', 'build:panel', '--prefix', $alwaysend)
    Invoke-Step cargo @('build', '--release', '-p', 'nabu-server')
    $server = Join-Path $metadata.target_directory 'release\nabu.exe'

    # The server's path depends on the machine, so it is added to the config only for this build
    $config = Join-Path $metadata.target_directory 'installer.conf.json'
    @{ bundle = @{ resources = @{ $server = 'nabu.exe' } } } | ConvertTo-Json -Depth 5 | Out-File -LiteralPath $config -Encoding ascii

    Set-Location -LiteralPath $alwaysend
    # Apart from build\release, where the one-file build with the embedded server lives
    $env:CARGO_TARGET_DIR = Join-Path $alwaysend 'build\installer'
    Invoke-Step npm.cmd @('run', 'tauri', '--', 'build', '--bundles', 'nsis', '--config', $config)
} finally {
    $env:NABUCODE_PANEL_DIR = $previousPanel
    $env:CARGO_TARGET_DIR = $previousTarget
    Pop-Location
}
