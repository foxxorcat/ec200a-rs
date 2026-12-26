#requires -Version 7.0
# Offline regression only. Never dot-source the download script or call its device functions.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$flash = Join-Path $PSScriptRoot 'flash.ps1'
$tokens = $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($flash, [ref] $tokens, [ref] $errors)
if ($errors.Count) { throw $errors[0] }
foreach ($fn in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst]}, $false)) {
    if ($fn.Name -in 'Get-FlashInventory','Get-SingleTarget','Initialize-FlashStage','Get-FlashFailure') {
        . ([scriptblock]::Create($fn.Extent.Text))
    }
}

$warning = 'Dircetory have not written permission: example.'
$timeoutLine = 'SWDConsole download images timeout,please increase timeout time to retry'
if ((Get-FlashFailure $warning) -notlike 'TIM output redirected*' -or
    (Get-FlashFailure $timeoutLine) -ne $timeoutLine -or
    (Get-FlashFailure 'Successfully to prepare temp folder file for wtptp download') -or
    -not (Get-FlashFailure 'Error: Images TIMH and OBMI overlap in flash') -or
    (Get-FlashFailure 'GenerateTim  Successfully.....') -or
    (Get-FlashFailure 'InitializeBL successfully....')) { throw 'Incorrect SWDConsole output classification' }

# Exercise only file operations on synthetic names, never run an executable.
$root = Join-Path ([IO.Path]::GetTempPath()) ('ec200a-stage-test-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $root
$probe = Join-Path $root 'marvellswd_testfile'
$blf = Join-Path $root 'synthetic.blf'
$Bundled = Join-Path $root 'fixture.exe'
$EngineHash = 'wrong'
$copy = Join-Path $root 'SWDConsole.exe'
try {
    [IO.File]::WriteAllText($probe, 'keep')
    try { $null = Initialize-FlashStage 'external.exe' $blf $root; throw 'Probe collision accepted' }
    catch [IO.IOException] { }
    if ([IO.File]::ReadAllText($probe) -ne 'keep') { throw 'Probe overwritten' }
    [IO.File]::Delete($probe)
    if ((Initialize-FlashStage 'external.exe' $blf $root) -ne 'external.exe') { throw 'External engine relocated' }
    [IO.File]::WriteAllText($Bundled, 'fixture')
    try { $null = Initialize-FlashStage $Bundled $blf $root; throw 'Invalid engine accepted' }
    catch { if ($_.Exception.Message -ne 'Staged SWDConsole hash mismatch') { throw } }
} finally {
    foreach ($path in $probe,$copy,$Bundled) { [IO.File]::Delete($path) }
    [IO.Directory]::Delete($root)
}
Write-Host 'PASS TIM redirect, overlap, probe collision, external path and staged hash checks'

$parent = @{ PNPDeviceID = 'USB\VID_2C7C&PID_6005\A'; Name = 'USB Composite Device' }
$repl = @{ PNPDeviceID = 'USB\VID_2C7C&PID_6005&MI_20\A'; Name = 'REPL (COM120)' }
$at = @{ PNPDeviceID = 'USB\VID_2C7C&PID_6005&MI_03\A'; Name = 'AT (COM119)' }
$dl = @{ PNPDeviceID = 'USB\VID_1286&PID_8130\A'; Name = 'Quectel USB Download Port' }
$other = @{ PNPDeviceID = 'USB\VID_19D2&PID_1491\B'; Name = 'ZTE OBM USB Device' }
$dump = @{ PNPDeviceID = 'USB\VID_2C7C&PID_6000\B'; Name = 'Quectel USB Dump Debug Port' }
function Assert-Selection($Devices, $Skip, $Port, $Expected) {
    $inventory = Get-FlashInventory $Devices
    try { $actual = Get-SingleTarget $inventory $Skip $Port }
    catch {
        if ($Expected -or $_.Exception.Message -notmatch '^(Expected one|SkipBoot requires|COM.* is not)') { throw }
        return
    }
    if (-not $Expected -or $actual -ne $Expected) { throw "Unexpected selection: $actual" }
}
Assert-Selection @($parent,$repl,$at) $false '' 'COM120'
Assert-Selection @($parent,$repl,$at) $false 'COM120' 'COM120'
Assert-Selection @($parent,$repl,$at) $false 'COM119' ''
Assert-Selection @($parent,$repl,$dl) $false '' ''
Assert-Selection @($parent,$repl,$parent) $false '' ''
Assert-Selection @($parent,$repl,$repl) $false '' ''
Assert-Selection @($parent,$at) $false '' ''
Assert-Selection @() $false '' ''
Assert-Selection @($dl) $true '' $dl.PNPDeviceID
Assert-Selection @($other) $true '' ''
Assert-Selection @($dl,$other) $true '' ''
Assert-Selection @($dl,$parent) $true '' ''
Assert-Selection @($dump) $true '' ''
Assert-Selection @($parent,$repl,$dump) $false '' ''
Write-Host 'PASS synthetic inventory (14 cases)'

foreach ($app in 'bringup','embassy_demo','os_demo','net_demo','periph_demo') {
    $log = & pwsh -NoProfile -File $flash -App $app -DryRun 2>&1
    if ($LASTEXITCODE -or @($log -match '^\[SHA256 OK\]').Count -ne 3 -or
        -not ($log -match 'FBF: 13 descriptors OK') -or -not ($log -match 'EraseOnly #1 enable=1') -or
        -not ($log -match 'FS_U .*CALW') -or -not ($log -match 'Command: .* -f .* -n 1 -t 180$') -or
        -not ($log -match "DRY RUN PASS app=$app")) { throw ($log -join [Environment]::NewLine) }
    $path = ($log -match '^BLF: ')[0].Substring(5)
    $stage = [IO.FileInfo]::new($path).Directory.Parent.Parent.FullName
    $copy = Join-Path $stage 'SWDConsole.exe'
    $expected = 'Command: "{0}" -f "{1}" -n 1 -t 180' -f $copy,$path
    if (-not ($log -match '^BLF directory probe OK') -or $log -notcontains "Staged SWDConsole SHA256 OK: $copy" -or
        $log -notcontains $expected) { throw ($log -join [Environment]::NewLine) }
    if (Test-Path -LiteralPath $stage) { throw "Unclean staging: $stage" }
    Write-Host "PASS $app hashes, layout, erase plan, probe, isolated command and cleanup"
}
