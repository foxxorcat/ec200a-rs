#requires -Version 7.0
<#
.SYNOPSIS
    One-shot build pipeline for an EC200A application (BETA0002 / BETA0905 base).

.DESCRIPTION
    Steps (outputs default to dist/<App>/ under the selected project):
      1. cargo build --release -p <App>
      2. llvm-objcopy -O binary  (ELF -> flat image, base 0x07330000)
      3. LZMA-alone compress     (raw -> app.bin, tools/lzma_alone.py)
      4. assembly / ABI checks   (tools/check_image.py --app <App>: generic +
                                  app-specific assertions)
      5. pack single-layer ZIP   (tools/pack_zip.py; layout from vendor BETA0001,
                                  100% of images from vendor BETA0002/BETA0905)
      6. verify ZIP              (tools/verify_zip.py; hard FBF == 9,534,100 assert)
      7. base round-trip check   (pack + verify a pure-BETA0002 ZIP; -SkipRoundtrip to skip)
      8. SHA256SUMS.txt + summary

    Every step must PASS; any non-zero exit stops the build.

.PARAMETER App
    Application crate / binary name (bringup | embassy_demo | os_demo | net_demo | periph_demo).

.PARAMETER ManifestPath
    External standalone project directory or Cargo.toml. Builds its single binary offline and locked.

.PARAMETER OutDir
    Dedicated external output directory, relative to the caller. Defaults to <project>/dist/<binary>.

.PARAMETER Python
    Python interpreter to use (default: $env:EC200A_PYTHON, then `python` on PATH,
    then the known DSH runtime path).

.PARAMETER SkipRoundtrip
    Skip step 7 (pure-BETA0002 round-trip pack + verify).

.EXAMPLE
    pwsh -File tools/build.ps1 -App bringup | embassy_demo | os_demo | net_demo | periph_demo
#>
param(
    [ValidateSet('bringup', 'embassy_demo', 'os_demo', 'net_demo', 'periph_demo')]
    [string]$App = 'bringup',

    [string]$Python = '',

    [switch]$SkipRoundtrip,

    [Alias('Project')]
    [ValidateNotNullOrEmpty()]
    [string]$ManifestPath,

    [ValidateNotNullOrEmpty()]
    [string]$OutDir
)

$ErrorActionPreference = 'Stop'
$Root = Split-Path -Parent $PSScriptRoot
$ProjectDir = $Root
$TargetDir = Join-Path $Root 'target'
$ProfileName = $App
$External = $PSBoundParameters.ContainsKey('ManifestPath')
if ($External) {
    if ($PSBoundParameters.ContainsKey('App')) { throw 'Choose -ManifestPath or -App, not both' }
    if (Test-Path -LiteralPath $ManifestPath -PathType Container) {
        $ManifestPath = Join-Path $ManifestPath 'Cargo.toml'
    }
    $ManifestPath = (Resolve-Path -LiteralPath $ManifestPath).ProviderPath
    $ProjectDir = Split-Path -Parent $ManifestPath
    Push-Location -LiteralPath $ProjectDir
    try {
        $json = cargo metadata --format-version 1 --no-deps --offline --locked --manifest-path $ManifestPath
        if ($LASTEXITCODE) { throw 'cargo metadata failed' }
        $meta = $json | ConvertFrom-Json
    } finally { Pop-Location }
    $bins = @($meta.packages.targets | Where-Object { $_.kind -contains 'bin' })
    if ($meta.packages.Count -ne 1 -or $bins.Count -ne 1 -or $meta.packages[0].manifest_path -ne $ManifestPath) {
        throw 'Expected a standalone Cargo package with one binary'
    }
    $Binary = $bins[0].name
    if ($Binary -cnotmatch '^[a-zA-Z_][a-zA-Z0-9_-]*$' -or $Binary -match '^(orig_roundtrip|CON|PRN|AUX|NUL|COM\d|LPT\d)$') {
        throw "Unsupported binary name: $Binary"
    }
    $TargetDir = $meta.target_directory
    $ProfileName = 'external'
    $env:PYTHONIOENCODING = 'utf-8'
} else {
    if ($OutDir) { throw '-OutDir requires -ManifestPath' }
    $Binary = $App
}
$Dist = if ($OutDir) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutDir) } else { Join-Path $ProjectDir "dist\$Binary" }
$Elf = Join-Path $TargetDir "armv7r-none-eabi\release\$Binary"
$Raw  = Join-Path $Dist "$Binary.raw.bin"
$AppBin = Join-Path $Dist 'app.bin'
$Zip  = Join-Path $Dist "EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_$Binary.zip"
$Fbf  = Join-Path $Dist "EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_${Binary}_fbf.bin"
$RtZip = Join-Path $Dist 'EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_orig_roundtrip.zip'
$RtFbf = Join-Path $Dist 'EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_orig_roundtrip_fbf.bin'

# ---- resolve python (must provide `lzma` + `capstone`) ----------------------
$cands = @()
if ($Python) { $cands += $Python }
if ($env:EC200A_PYTHON) { $cands += $env:EC200A_PYTHON }
$c = Get-Command python -ErrorAction SilentlyContinue
if ($c) { $cands += $c.Source }
$cands += (Join-Path $env:USERPROFILE '.dsh\dsh-runtimes\dsh-next-primary-runtime\dependencies\python\python.exe')
$c = Get-Command py -ErrorAction SilentlyContinue
if ($c) { $cands += $c.Source }
$chosen = $null
$probed = @()
foreach ($cand in $cands) {
    if (-not $cand -or -not (Test-Path $cand)) { continue }
    if ($cand -match '\\py\.exe$') { $argv = @('-3', '-c', 'import capstone, lzma') } else { $argv = @('-c', 'import capstone, lzma') }
    & $cand @argv 2>$null | Out-Null
    $ok = ($LASTEXITCODE -eq 0)
    $probed += ("{0} [{1}]" -f $cand, $(if ($ok) { 'ok' } else { 'no capstone/lzma' }))
    if ($ok -and -not $chosen) { $chosen = $cand }
}
if (-not $chosen) {
    throw ("no usable python (needs `lzma` + `capstone`): pass -Python <path> or set EC200A_PYTHON; probed: " + ($probed -join '; '))
}
$Python = $chosen

# ---- resolve llvm-objcopy ---------------------------------------------------
$Objcopy = $env:EC200A_OBJCOPY
if (-not $Objcopy) {
    $c = Get-Command llvm-objcopy -ErrorAction SilentlyContinue
    if ($c) { $Objcopy = $c.Source }
}
if (-not $Objcopy) {
    $c = Get-Command arm-none-eabi-objcopy -ErrorAction SilentlyContinue
    if ($c) { $Objcopy = $c.Source }
}
if (-not $Objcopy) {
    $sr = (& rustc --print sysroot 2>$null)
    if ($sr) {
        $cand = Join-Path $sr.Trim() 'lib\rustlib\x86_64-pc-windows-gnu\bin\llvm-objcopy.exe'
        if (Test-Path $cand) { $Objcopy = $cand }
    }
}
if (-not $Objcopy -or -not (Test-Path $Objcopy)) {
    throw 'llvm-objcopy not found: install LLVM (scoop install llvm) or set EC200A_OBJCOPY'
}

$Tools = $PSScriptRoot

function Invoke-Step {
    param([string]$Name, [scriptblock]$Body)
    Write-Host ''
    Write-Host "=== $Name ===" -ForegroundColor Cyan
    & $Body
    if ($LASTEXITCODE -ne 0) { throw "step failed: $Name (exit $LASTEXITCODE)" }
}

Write-Host '================================================================================' -ForegroundColor DarkGray
Write-Host "EC200A build  app=$Binary  root=$Root" -ForegroundColor DarkGray
Write-Host "  python  : $Python" -ForegroundColor DarkGray
Write-Host "  objcopy : $Objcopy" -ForegroundColor DarkGray
Write-Host '================================================================================' -ForegroundColor DarkGray

# Never empty a caller-supplied path. Only reuse a directory initialized for
# this binary. Invalidate previous PASS evidence before starting a new build.
if ($External) {
    $marker = Join-Path $Dist '.ec200a-build'
    $owner = @($ManifestPath, $Binary)
    if (Test-Path -LiteralPath $Dist) {
        if ((Get-Item -LiteralPath $Dist).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw "Refusing linked output: $Dist" }
        if (Get-ChildItem -LiteralPath $Dist -Force) {
            $previous = if (Test-Path -LiteralPath $marker -PathType Leaf) { Get-Content -LiteralPath $marker -Encoding utf8 }
            if ($previous.Count -ne 2 -or $previous[0] -ne $ManifestPath -or $previous[1] -cne $Binary) {
                throw "Choose an empty output directory or an existing build of this project: $Dist"
            }
        }
    }
    [IO.Directory]::CreateDirectory($Dist) | Out-Null
    Set-Content -LiteralPath $marker -Value $owner -Encoding utf8
    foreach ($report in 'SHA256SUMS.txt', 'verify_orig_roundtrip.txt') {
        $file = Join-Path $Dist $report
        if (Test-Path -LiteralPath $file -PathType Leaf) { Remove-Item -LiteralPath $file }
    }
} else {
    # Only the five fixed SDK paths may be cleared, never a junction.
    foreach ($dir in (Join-Path $Root 'dist'), $Dist) {
        if ((Test-Path -LiteralPath $dir) -and ((Get-Item -LiteralPath $dir).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw "Refusing linked output: $dir"
        }
    }
    if (Test-Path -LiteralPath $Dist) { Get-ChildItem -LiteralPath $Dist -Force | Remove-Item -Recurse -Force }
    New-Item -ItemType Directory -Force -Path $Dist | Out-Null
}

# ---- 1. cargo build ---------------------------------------------------------
Invoke-Step '1/7 cargo build --release' {
    Push-Location -LiteralPath $ProjectDir
    try {
        if ($External) {
            # MinGW links host build scripts before the ARM image. Give it a
            # writable scratch path even if the user's TEMP denies creation.
            $saved = $env:TMP, $env:TEMP, $env:TMPDIR
            try {
                $env:TMP = $env:TEMP = $env:TMPDIR = $Dist
                cargo build --offline --locked --release --target armv7r-none-eabi --manifest-path $ManifestPath --bin $Binary
            } finally { $env:TMP, $env:TEMP, $env:TMPDIR = $saved }
        } else {
            cargo build --release -p $App
        }
    } finally { Pop-Location }
}
if (-not (Test-Path -LiteralPath $Elf)) { throw "ELF not found after build: $Elf" }

# ---- 2. llvm-objcopy --------------------------------------------------------
Invoke-Step '2/7 llvm-objcopy -> flat image' {
    & $Objcopy -O binary $Elf $Raw
    if ($LASTEXITCODE -eq 0) { Copy-Item -LiteralPath $Elf -Destination (Join-Path $Dist "$Binary.elf") -Force }
}

# ---- 3. LZMA-alone ----------------------------------------------------------
Invoke-Step '3/7 LZMA-alone app.bin' {
    & $Python (Join-Path $Tools 'lzma_alone.py') $Raw $AppBin
}

# ---- 4. assembly / ABI / image checks ---------------------------------------
Invoke-Step '4/7 assembly / ABI / image checks' {
    & $Python (Join-Path $Tools 'check_image.py') --app $ProfileName --elf $Elf --raw $Raw --expect-bin $AppBin --report (Join-Path $Dist 'check.txt')
}

# ---- 5. pack single-layer ZIP -----------------------------------------------
Invoke-Step '5/7 pack_zip.py (BETA0002 images + BETA0001 layout)' {
    & $Python (Join-Path $Tools 'pack_zip.py') --app $AppBin --out $Zip --fbf-out $Fbf --report (Join-Path $Dist 'layout.txt')
}

# ---- 6. verify ZIP ----------------------------------------------------------
Invoke-Step '6/7 verify_zip.py' {
    & $Python (Join-Path $Tools 'verify_zip.py') --zip $Zip --expect-app $AppBin --report (Join-Path $Dist 'verify.txt')
}

# ---- 7. base round-trip -----------------------------------------------------
if (-not $SkipRoundtrip) {
    Invoke-Step '7/7 base round-trip (pure BETA0002 pack + verify)' {
        & $Python (Join-Path $Tools 'pack_zip.py') --roundtrip --out $RtZip --fbf-out $RtFbf --report (Join-Path $Dist 'layout_orig_roundtrip.txt')
        if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
        & $Python (Join-Path $Tools 'verify_zip.py') --zip $RtZip --report (Join-Path $Dist 'verify_orig_roundtrip.txt')
    }
}

# ---- 8. checksums + summary -------------------------------------------------
$sums = @()
foreach ($f in @($Raw, $AppBin, $Zip, $Fbf)) {
    if (Test-Path -LiteralPath $f) {
        $h = (Get-FileHash -Algorithm SHA256 -LiteralPath $f).Hash.ToLower()
        $sums += ('{0}  {1}' -f $h, (Split-Path -Leaf $f))
    }
}
if (-not $SkipRoundtrip) {
    foreach ($f in @($RtZip, $RtFbf)) {
        if (Test-Path -LiteralPath $f) {
            $h = (Get-FileHash -Algorithm SHA256 -LiteralPath $f).Hash.ToLower()
            $sums += ('{0}  {1}' -f $h, (Split-Path -Leaf $f))
        }
    }
}
$sums | Set-Content -Encoding ASCII -LiteralPath (Join-Path $Dist 'SHA256SUMS.txt')

Write-Host ''
Write-Host '================================================================================' -ForegroundColor Green
Write-Host "BUILD PASS  app=$Binary" -ForegroundColor Green
Write-Host '================================================================================' -ForegroundColor Green
foreach ($r in @('check.txt', 'verify.txt', 'verify_orig_roundtrip.txt')) {
    $p = Join-Path $Dist $r
    if (Test-Path -LiteralPath $p) {
        Get-Content -LiteralPath $p | Where-Object { $_ -match '^RESULT:' } | ForEach-Object { Write-Host ("  {0}: {1}" -f $r, $_) }
    }
}
Write-Host ''
Write-Host "outputs in $Dist :" -ForegroundColor Green
Get-ChildItem -LiteralPath $Dist | Sort-Object Name | ForEach-Object { Write-Host ("  {0,12}  {1}" -f $_.Length, $_.Name) }
Write-Host ''
Write-Host 'SHA256SUMS.txt :' -ForegroundColor Green
$sums | ForEach-Object { Write-Host "  $_" }
exit 0
