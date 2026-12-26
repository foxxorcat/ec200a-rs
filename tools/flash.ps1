#requires -Version 7.0
<#
.SYNOPSIS
Check an EC200A BETA0905 full BLF package, then flash one Windows USB target.
.DESCRIPTION
Use -DryRun for host-only checks. Without it, SWDConsole can erase boot,
filesystem and calibration regions. The -App selector does NOT limit writes.
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [ValidateSet('bringup','embassy_demo','os_demo','net_demo','periph_demo')]
    [string] $App,
    [switch] $Build,
    [switch] $DryRun,
    [ValidatePattern('^COM[1-9][0-9]*$')] [string] $ReplPort,
    [string] $SwdConsole,
    [ValidateRange(1, 86400)] [int] $TimeoutSec = 180,
    [switch] $SkipBoot,
    [switch] $Ping
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$App = $App.ToLowerInvariant()
$Bundled = Join-Path $PSScriptRoot 'swdconsole/SWDConsole.exe'
$EngineHash = '13fc957a9d93305a51badafebbc52f7e414ba8997ddd67fc3c7b1545fa1388e3'

function Resolve-FlashEngine {
    if ($SwdConsole) {
        $path = $SwdConsole
    } elseif (Test-Path -LiteralPath $Bundled -PathType Leaf) {
        $path = $Bundled
    } elseif ($env:EC200A_SWDCONSOLE) {
        $path = $env:EC200A_SWDCONSOLE
    } else {
        $path = 'E:\串口调试工具\QPYcom_V4.2.0\exes\blf_tools\SWDConsole.exe'
    }
    $file = Get-Item -LiteralPath $path
    if ($file.PSIsContainer -or $file.Extension -ne '.exe') { throw "Not an executable: $path" }
    $digest = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
    if ($file.FullName -eq $Bundled -and $digest -ne $EngineHash) { throw 'Bundled SWDConsole hash mismatch' }
    Write-Host "Engine: $($file.FullName) SHA256=$digest"
    return $file.FullName
}

function Initialize-FlashStage([string] $Engine, [string] $Blf, [string] $Stage) {
    # 4.9.1.3 may delete an existing probe. Only create a new file in the
    # verified extraction tree, never truncate or delete a pre-existing one.
    $probe = Join-Path ([IO.Path]::GetDirectoryName($Blf)) 'marvellswd_testfile'
    $stream = [IO.File]::Open($probe, 'CreateNew', 'ReadWrite', 'None')
    try { $stream.Flush() } finally { $stream.Dispose() }
    [IO.File]::Delete($probe)
    Write-Host "BLF directory probe OK ($($probe.Length) characters)"

    # Temp files follow the executable, regardless of WorkingDirectory.
    # Keep external installations with their own DLLs and configuration.
    if ($Engine -ne $Bundled) { return $Engine }
    $copy = Join-Path $Stage 'SWDConsole.exe'
    [IO.File]::Copy($Engine, $copy, $false)
    if ((Get-FileHash -LiteralPath $copy -Algorithm SHA256).Hash -ne $EngineHash) {
        throw 'Staged SWDConsole hash mismatch'
    }
    Write-Host "Staged SWDConsole SHA256 OK: $copy"
    return $copy
}

function Get-FlashFailure([string] $Line) {
    if ($Line -match 'Dircetory have not written permission') {
        return "TIM output redirected, original TIMH may overlap OBMI. $Line"
    }
    if ($Line -match 'failed|timeout|invalid parameters|error:') { return $Line }
}

# Keep inventory parsing independent of device I/O. Group physical parents, not
# COM interfaces. Include every WTPTP ID in the local Quectel WinUSB INF.
function Get-FlashInventory([object[]] $Devices) {
    $normal = @()
    $download = @()
    $quectel = @()
    $ports = @()
    foreach ($dev in $Devices) {
        $id = $dev.PNPDeviceID
        if ($id -match '^USB\\VID_2C7C&PID_6005\\') { $normal += $id }
        if ($id -match '^USB\\VID_2C7C&PID_6005&MI_20\\' -and
            $dev.Name -match '\((COM[0-9]+)\)$') { $ports += $Matches[1] }
        $knownId = $id -match '^USB\\VID_(1286&PID_(8130|8181|812A)|2ECC&PID_300[123])\\'
        if ($knownId -and $dev.Name -match '^Quectel USB Download Port\b') { $quectel += $id }
        # A crash dump port is another board state, never an eligible downloader.
        if ($knownId -or $id -match '^USB\\VID_(19D2&PID_1491|305A&PID_1413|2C7C&PID_6000)\\' -or
            $dev.Name -match 'Quectel USB (Download|Dump Debug) Port|WTPTP|OBM USB Device') { $download += $id }
    }
    return @{ Normal = $normal; Download = $download; Quectel = $quectel; Ports = $ports }
}

function Read-FlashInventory {
    $present = Get-CimInstance -ClassName Win32_PnPEntity -Filter 'Present = TRUE' -Property Name,PNPDeviceID
    return Get-FlashInventory $present
}

function Get-SingleTarget($Inventory, [bool] $InDownload, [string] $Requested) {
    if ($InDownload) {
        if ($Inventory.Normal.Count -or $Inventory.Ports.Count -or $Inventory.Download.Count -ne 1 -or
            $Inventory.Quectel.Count -ne 1) {
            throw 'SkipBoot requires one recognized Quectel download port and no other targets'
        }
        return $Inventory.Download[0]
    }
    if ($Inventory.Normal.Count -ne 1 -or $Inventory.Ports.Count -ne 1 -or $Inventory.Download.Count) {
        throw 'Expected one EC200A with one MI_20 REPL and no download devices'
    }
    if ($Requested -and $Requested -ne $Inventory.Ports[0]) { throw "$Requested is not the unique EC200A REPL" }
    return $Inventory.Ports[0]
}

function Open-FlashRepl([string] $Name) {
    $serial = [System.IO.Ports.SerialPort]::new($Name, 115200)
    $serial.WriteTimeout = 1500
    try { $serial.Open(); return $serial } catch { $serial.Dispose(); throw }
}

function Invoke-FlashDownload([string] $Engine, [string] $Blf, [string] $Stage) {
    if (-not $IsWindows) { throw 'Live download requires Windows' }
    if (Get-Process -Name SWDConsole,QFlash,QPYcom -ErrorAction SilentlyContinue) {
        throw 'Close other download tools first'
    }
    $initial = Read-FlashInventory
    $target = Get-SingleTarget $initial $SkipBoot.IsPresent $ReplPort
    Write-Host "Single target: $target"
    $si = [Diagnostics.ProcessStartInfo]::new($Engine)
    $si.WorkingDirectory = $Stage
    $si.UseShellExecute = $false
    $si.CreateNoWindow = $true
    $si.RedirectStandardOutput = $true
    $si.RedirectStandardError = $true
    foreach ($arg in @('-f', $Blf, '-n', '1', '-t', "$TimeoutSec")) { $si.ArgumentList.Add($arg) }
    $serial = $null
    $proc = $null
    $reads = @($null, $null)
    try {
        if (-not $SkipBoot) { $serial = Open-FlashRepl $target }
        $proc = [Diagnostics.Process]::Start($si)
        $watch = [Diagnostics.Stopwatch]::StartNew()
        $streams = @($proc.StandardOutput, $proc.StandardError)
        foreach ($i in 0,1) { $reads[$i] = $streams[$i].ReadLineAsync() }
        $initialized = $false
        $sent = $false
        $completed = $false
        $failure = $null
        $warned = $false
        while ($reads[0] -or $reads[1] -or -not $proc.HasExited) {
            foreach ($i in 0,1) {
                if (-not $reads[$i] -or -not $reads[$i].IsCompleted) { continue }
                $line = $reads[$i].GetAwaiter().GetResult()
                if ($null -eq $line) { $reads[$i] = $null; continue }
                $reads[$i] = $streams[$i].ReadLineAsync()
                Write-Host $line
                # Preserve the first failure even if ReadBLF emits a generic error next.
                if (-not $failure) { $failure = Get-FlashFailure $line }
                if ($line -match 'InitializeBL successfully') { $initialized = $true }
                if ($line -match 'Download Completed successfully') { $completed = $true }
                if (-not $SkipBoot -and $initialized -and -not $sent -and -not $failure -and
                    $line -match 'please plug in USB device') {
                    # No retry, even after a short write or a lost response.
                    try {
                        $now = Read-FlashInventory
                        $null = Get-SingleTarget $now $false $target
                        if ($now.Normal[0] -ne $initial.Normal[0] -or $proc.HasExited -or
                            $watch.Elapsed.TotalSeconds -ge [Math]::Min(15, $TimeoutSec)) {
                            throw 'Target changed or engine no longer ready'
                        }
                        $sent = $true
                        $serial.Write("BOOT" + [char]13 + [char]10)
                        $serial.BaseStream.Flush()
                        Write-Host "Sent one BOOT to $target"
                    } catch { $failure = $_.Exception.Message; Write-Warning $failure }
                    finally { $serial.Dispose(); $serial = $null }
                }
            }
            if (-not $SkipBoot -and -not $sent -and -not $failure -and $watch.Elapsed.TotalSeconds -ge 15) {
                $failure = 'No timely ready marker. BOOT suppressed. Waiting for vendor timeout.'
                Write-Warning $failure
            }
            if (-not $warned -and $watch.Elapsed.TotalSeconds -gt $TimeoutSec + 10) {
                $warned = $true
                $message = 'Vendor timeout exceeded. Do not interrupt an active burn. Waiting for engine exit.'
                if (-not $failure) { $failure = $message }
                Write-Warning $message
            }
            Start-Sleep -Milliseconds 10
        }
        $proc.WaitForExit()
        Write-Host "SWDConsole exit=$($proc.ExitCode) completed=$completed"
        if ($failure -or $proc.ExitCode -ne 0 -or -not $completed -or (-not $SkipBoot -and -not $sent)) {
            throw "Download not confirmed. No automatic retry. $failure"
        }
    } finally {
        if ($serial) { $serial.Dispose() }
        if ($proc) {
            # Never kill a burn or delete images while the engine still owns them.
            if (-not $proc.HasExited) {
                # Only one asynchronous read can own each pipe at a time.
                $streams = @($proc.StandardOutput, $proc.StandardError)
                $draining = @($false, $false)
                while (-not $proc.WaitForExit(50)) {
                    foreach ($i in 0,1) {
                        if (-not $draining[$i] -and (-not $reads[$i] -or $reads[$i].IsCompleted)) {
                            $draining[$i] = $true
                            $null = $streams[$i].BaseStream.CopyToAsync([IO.Stream]::Null)
                        }
                    }
                }
            }
            $proc.Dispose()
        }
    }
}

function Wait-FlashRepl {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 750
        $seen = Read-FlashInventory
        if ($seen.Normal.Count -gt 1 -or $seen.Ports.Count -gt 1 -or $seen.Download.Count -gt 1) {
            throw 'Multiple targets after download'
        }
        if ($seen.Normal.Count -eq 1 -and $seen.Ports.Count -eq 1 -and -not $seen.Download.Count) {
            $port = $seen.Ports[0]
            Write-Host "REPL enumerated: $port"
            if ($Ping) {
                $serial = Open-FlashRepl $port
                try {
                    $serial.DiscardInBuffer()
                    $serial.Write("PING" + [char]13 + [char]10)
                    $reply = ''
                    for ($i = 0; $i -lt 50; $i++) {
                        Start-Sleep -Milliseconds 100
                        $reply += $serial.ReadExisting()
                        if ($reply -match '\bPONG\b') { Write-Host 'PING PASS'; return }
                    }
                    throw 'No PONG in 5 s. Download completed, liveness unconfirmed.'
                } finally { $serial.Dispose() }
            }
            return
        }
    } while ($watch.Elapsed.TotalSeconds -lt 60)
    throw 'No EC200A REPL within 60 s after download. Do not reflash automatically.'
}

if ($SkipBoot -and $ReplPort) { throw '-SkipBoot and -ReplPort are mutually exclusive' }
if ($Ping -and $App -eq 'bringup') { throw 'bringup does not support PING' }
if ($Build) {
    & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'build.ps1') -App $App
    if ($LASTEXITCODE -ne 0) { throw "Build failed: $LASTEXITCODE" }
}
$engine = Resolve-FlashEngine
$python = if ($env:EC200A_PYTHON) { $env:EC200A_PYTHON } else { 'python' }
$stage = Join-Path ([IO.Path]::GetTempPath()) ('ec200a-flash-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $stage
try {
    Write-Host "BETA0905 FULL BLF app=$App dryRun=$DryRun skipBoot=$SkipBoot timeout=$TimeoutSec s"
    & $python -B -X utf8 (Join-Path $PSScriptRoot 'flash_plan.py') $App $stage
    if ($LASTEXITCODE -ne 0) { throw 'Package validation failed before any device access' }
    $files = @(Get-ChildItem -LiteralPath $stage -Recurse -File -Filter '*.blf')
    if ($files.Count -ne 1) { throw 'Expected one BLF' }
    $blf = $files[0].FullName
    $engine = Initialize-FlashStage $engine $blf $stage
    Write-Host ('Command: "{0}" -f "{1}" -n 1 -t {2}' -f $engine, $blf, $TimeoutSec)
    if ($DryRun) {
        Write-Host "DRY RUN PASS app=$App (offline only)"
        return
    }
    Invoke-FlashDownload $engine $blf $stage
} finally {
    $actual = Get-Item -LiteralPath $stage -Force
    if ($actual.FullName -ne [IO.Path]::GetFullPath($stage) -or $actual.LinkType -or
        $actual.Name -notmatch '^ec200a-flash-[0-9a-f]{32}$') { throw 'Unexpected staging path' }
    Remove-Item -LiteralPath $actual.FullName -Recurse -Force
}
Wait-FlashRepl
