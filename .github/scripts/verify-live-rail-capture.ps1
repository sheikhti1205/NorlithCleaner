#Requires -Version 7.0
<#
.SYNOPSIS
    Runs one live rail capture and fails unless it exits cleanly inside a fixed
    deadline and leaves a real report and picture behind.

.DESCRIPTION
    Phase 1 live-capture gate. Starts the product executable with
    `--rail-show <folder>`, waits at most -TimeoutSeconds, and then checks the
    report, picture and timing trace that capture writes into that folder.

    This is a runner-side wrapper only. It adds a deadline the existing capture
    does not have, and it refuses to reuse a report left by an earlier run so a
    crash or a timeout cannot be mistaken for a pass. It does not change the
    app, the probe or any product setting, it does not raise privileges, and it
    does not claim a cause: an expired deadline is reported as an expired
    deadline and nothing more.

    Artifact names and the `self-check` root are left as they are, so the
    existing upload still collects the same files.

.PARAMETER AppPath
    The product executable to run, normally target\release\NorlithCleaner.exe.

.PARAMETER OutFolder
    An existing folder the capture writes rail-window.txt, rail-window.png and
    rail-window-timing.txt into. It must not already hold any of them.

.PARAMETER TimeoutSeconds
    Wall-clock deadline for the capture, in seconds. The default is a
    conservative 60.

.EXAMPLE
    ./verify-live-rail-capture.ps1 -AppPath target\release\NorlithCleaner.exe -OutFolder "$env:RUNNER_TEMP\self-check"
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$AppPath,
    [Parameter(Mandatory)][string]$OutFolder,
    [ValidateRange(1, 3600)][int]$TimeoutSeconds = 60
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$budgetMs = $TimeoutSeconds * 1000
$reportName = 'rail-window.txt'
$imageName = 'rail-window.png'
$timingName = 'rail-window-timing.txt'

if (-not (Test-Path -LiteralPath $AppPath -PathType Leaf)) {
    throw "The executable '$AppPath' does not exist."
}
if (-not (Test-Path -LiteralPath $OutFolder -PathType Container)) {
    throw "The output folder '$OutFolder' does not exist."
}

$report = Join-Path $OutFolder $reportName
$image = Join-Path $OutFolder $imageName
$resized = Join-Path $OutFolder 'rail-resized.png'
$timing = Join-Path $OutFolder $timingName

# A report left by an earlier run would let a deadline or a crash look like a
# pass, so refuse instead of overwriting it. The timing trace counts for the
# same reason: an old trace could describe a run that never happened here.
foreach ($stale in @($report, $image, $resized, $timing)) {
    if (Test-Path -LiteralPath $stale) {
        throw "Refusing to run: '$stale' already exists. Point -OutFolder at an empty folder or remove the earlier capture."
    }
}

$stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
# Quote the folder for the child's command-line parser. A trailing backslash
# would escape the closing quote, so double any trailing backslashes first.
$quotedFolder = '"' + ($OutFolder -replace '(\\+)$', '$1$1') + '"'
$app = Start-Process -FilePath $AppPath -ArgumentList @('--rail-show', $quotedFolder) -PassThru
if ($null -eq $app) {
    throw "The rail-show capture did not start at '$AppPath'."
}

$finished = $app.WaitForExit($budgetMs)
$stopwatch.Stop()

if (-not $finished) {
    # Stop only the process this wrapper started. Never kill by image name, and
    # leave any grandchild the product spawned alone. The process can exit
    # between the deadline check and the kill; that race is tolerated and still
    # reported as the deadline expiring.
    try {
        if (-not $app.HasExited) { $app.Kill() }
    }
    catch {
        if (-not $app.HasExited) { throw }
    }
    $null = $app.WaitForExit(5000)
    $elapsed = [math]::Round($stopwatch.Elapsed.TotalSeconds, 1)
    $kept = @(Get-ChildItem -LiteralPath $OutFolder -ErrorAction SilentlyContinue |
        Select-Object -ExpandProperty Name | Sort-Object)
    $keptText = if ($kept.Count -gt 0) { $kept -join ', ' } else { 'nothing' }
    # Show where the fresh trace stopped. A trace line narrows where the run
    # stalled; it does not prove why. The read is guarded so it cannot replace
    # the deadline failure.
    $lastTrace = $null
    try {
        $lastTrace = Get-Content -LiteralPath $timing -Tail 1 -ErrorAction Stop | Select-Object -Last 1
    }
    catch {
        $lastTrace = $null
    }
    $traceText = ''
    if ($null -ne $lastTrace) {
        $shown = ([string]$lastTrace).Trim()
        if ($shown.Length -gt 200) { $shown = $shown.Substring(0, 200) + '...' }
        if ($shown.Length -gt 0) { $traceText = " Last trace line: $shown." }
    }
    throw ("The rail-show capture did not exit within $TimeoutSeconds s " +
        "(scenario rail-show, elapsed $elapsed s, budget $TimeoutSeconds s). " +
        "Partial output kept in '$OutFolder': $keptText.$traceText " +
        "This is a runner-side deadline expiring, not a proven cause.")
}

if ($app.ExitCode -ne 0) {
    throw "The rail-show capture exited with code $($app.ExitCode) instead of a normal exit."
}

if (-not (Test-Path -LiteralPath $report -PathType Leaf)) {
    throw "The rail capture wrote no report at '$report'."
}

$text = Get-Content -LiteralPath $report -Raw
Write-Host $text

if ($text -notmatch '(?m)^visible=true[ \t]*\r?$') {
    throw 'The rail window was not visible when the screen was photographed.'
}
if ($text -notmatch '(?m)^phase: open=true closing=false hidden=false window-rect-ok=true(?=[ \t\r\n]|$)') {
    throw 'The rail capture did not report the expected settled open scene.'
}
if ($text -notmatch '(?m)^last-draw=ok[ \t]*\r?$') {
    throw 'The rail capture did not report a successful last draw.'
}
if ($text -notmatch '(?m)^live-resize: original=\d+ alternate=\d+ visible=true/true/true rect-ok=true/true/true width-changed=true width-restored=true draw=ok[ \t]*\r?$') {
    throw 'The rail capture did not prove a live resize kept the rail visible and restored its width.'
}
if ($text -notmatch '(?m)^resize-pixels: slab=(\d+)/(\d+)/\1 hwnd=(\d+)/\3/\3 surface=\3x\d+\r?$' -or $Matches[1] -eq $Matches[2]) {
    throw 'The slab must change width and return to its original size without resizing the window or surface.'
}

$window = [regex]::Match($text, '(?m)^rail-window=rail-window\.png colours=(\d+) bytes=(\d+)\s*$')
if (-not $window.Success) {
    throw 'The rail capture reported no screen picture.'
}
$colours = [int]$window.Groups[1].Value
$reportedBytes = [long]$window.Groups[2].Value
if ($colours -lt 2 -or $reportedBytes -lt 1) {
    throw "The rail capture reported a blank or empty picture ($colours colour(s), $reportedBytes byte(s)); a drawn rail needs at least 2 sampled colours."
}

if ($text -notmatch '(?m)^slab-screen=.*(saturated=[1-9]|light=[1-9])') {
    throw 'The photographed screen shows no rail pixels.'
}

$elapsed = [regex]::Match($text, '(?m)^elapsed: process=(\d+)ms')
if (-not $elapsed.Success) {
    throw 'The rail capture reported no process elapsed time.'
}
$processMs = [long]$elapsed.Groups[1].Value
if ($processMs -gt $budgetMs) {
    throw "The rail capture reports $processMs ms of process time, over the $budgetMs ms budget."
}

if (-not (Test-Path -LiteralPath $image -PathType Leaf)) {
    throw "The rail capture reported '$imageName' but wrote no such file."
}
$actualBytes = (Get-Item -LiteralPath $image).Length
if ($actualBytes -ne $reportedBytes) {
    throw "The picture is $actualBytes bytes on disk but the report says $reportedBytes."
}

# The byte count alone could match a corrupt or non-picture file; confirm the
# PNG signature without loading any image library.
foreach ($picture in @($image, $resized)) {
    $stream = [System.IO.File]::OpenRead($picture)
    try {
        $signature = [byte[]]::new(8)
        $read = $stream.Read($signature, 0, $signature.Length)
    }
    finally {
        $stream.Dispose()
    }
    if ($read -ne 8 -or [System.BitConverter]::ToString($signature) -ne '89-50-4E-47-0D-0A-1A-0A') {
        throw "The picture at '$picture' is not a PNG file."
    }
}

$drawn = [regex]::Match($text, '(?m)^elapsed: .*drawn-ago=(\d+)ms')
$drawnText = if ($drawn.Success) { ", after last draw $($drawn.Groups[1].Value) ms" } else { '' }

# The trace is required evidence of a completed run, not a diagnosis. It must
# be fresh (the stale check above guarantees that), nonempty, carry its header,
# and stop on the expected close marker.
if (-not (Test-Path -LiteralPath $timing -PathType Leaf)) {
    throw "The rail capture wrote no timing trace at '$timing'."
}
$traceLines = @(Get-Content -LiteralPath $timing -ErrorAction Stop | Where-Object { $_.Trim().Length -gt 0 })
if ($traceLines.Count -eq 0) {
    throw "The rail capture wrote an empty timing trace at '$timing'."
}
if ($traceLines[0] -notmatch '^# rail capture timing:') {
    throw 'The rail timing trace does not begin with its expected header.'
}
if ($traceLines[-1] -notmatch '^armed\+\d+ms stage=\d+ attempts=\d+ close post end ok=true$') {
    throw "The rail timing trace does not end with the expected close marker; last line: $($traceLines[-1])"
}

$wallSeconds = [math]::Round($stopwatch.Elapsed.TotalSeconds, 1)
Write-Host "Live rail capture passed: pid $($app.Id), process $processMs ms$drawnText, wall $wallSeconds s, budget $budgetMs ms."
