# Compatibility only. The supported cross-terminal entry point is cargo ec200a build.
param(
    [ValidateSet('bringup','embassy_demo','os_demo','net_demo','periph_demo')]
    [string]$App = 'bringup',
    [string]$Python,
    [switch]$SkipRoundtrip,
    [Alias('Project')][ValidateNotNullOrEmpty()][string]$ManifestPath,
    [ValidateNotNullOrEmpty()][string]$OutDir
)
$ErrorActionPreference = 'Stop'
if ($SkipRoundtrip) { Write-Warning 'Roundtrip verification is now mandatory.' }
if ($ManifestPath) {
    if ($PSBoundParameters.ContainsKey('App')) { throw 'Choose -ManifestPath or -App' }
    $options = @('--project', (Resolve-Path -LiteralPath $ManifestPath).ProviderPath)
    if ($OutDir) { $options += @('--out-dir', $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir)) }
} else {
    if ($OutDir) { throw '-OutDir requires -ManifestPath' }
    $options = @('--app', $App.ToLowerInvariant())
}
$previous = $env:EC200A_PYTHON
Push-Location -LiteralPath (Split-Path -Parent $PSScriptRoot)
try {
    if ($Python) { $env:EC200A_PYTHON = $Python }
    cargo --offline ec200a build @options
    if ($LASTEXITCODE) { throw "ec200a-cli failed (exit $LASTEXITCODE)" }
} finally {
    $env:EC200A_PYTHON = $previous
    Pop-Location
}
