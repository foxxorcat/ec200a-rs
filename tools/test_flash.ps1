#requires -Version 7.0
# Offline regression only. Never dot-source the download script or call its device functions.
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$flash = Join-Path $PSScriptRoot 'flash.ps1'
$tokens = $errors = $null
$ast = [System.Management.Automation.Language.Parser]::ParseFile($flash, [ref] $tokens, [ref] $errors)
if ($errors.Count) { throw $errors[0] }
foreach ($fn in $ast.FindAll({param($n) $n -is [System.Management.Automation.Language.FunctionDefinitionAst]}, $false)) {
    if ($fn.Name -in 'Get-FlashInventory','Get-SingleTarget') { . ([scriptblock]::Create($fn.Extent.Text)) }
}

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
    if (Test-Path -LiteralPath $path) { throw "Unclean staging: $path" }
    Write-Host "PASS $app hashes, layout, erase plan, command and cleanup"
}
