# Builds the stable-channel update manifest for a reviewed release archive.
#
# The manifest is deliberately produced before signing: the release workflow
# writes this exact file beside the archive, and the private Ed25519 key signs
# its bytes offline. The schema must match norlith_core::update's strict parser.
#
# This is a file-reading and hashing step only. It starts nothing and does not
# touch signing keys.

[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$ArchivePath,
    [Parameter(Mandatory = $true)][string]$StageDir,
    [Parameter(Mandatory = $true)][string]$OutputPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$expectedFiles = @('NorlithCleaner.exe', 'LICENSE', 'NOTICE')
$maxArchiveBytes = 256L * 1024L * 1024L
$maxManifestBytes = 64 * 1024

function Get-Sha256Hex {
    param([Parameter(Mandatory = $true)][string]$Path)

    $stream = [System.IO.File]::OpenRead($Path)
    try {
        $sha = [System.Security.Cryptography.SHA256]::Create()
        try {
            $digest = $sha.ComputeHash($stream)
        } finally {
            $sha.Dispose()
        }
    } finally {
        $stream.Dispose()
    }

    return ([System.BitConverter]::ToString($digest) -replace '-', '').ToLowerInvariant()
}

if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "The update manifest is only for a stable MAJOR.MINOR.PATCH version, not '$Version'."
}

$expectedArchive = "NorlithCleaner-$Version-win-x64.zip"
$resolvedArchive = (Resolve-Path -LiteralPath $ArchivePath -ErrorAction Stop).Path
$archive = Get-Item -LiteralPath $resolvedArchive -ErrorAction Stop
if ($archive.PSIsContainer) {
    throw "The release archive path '$ArchivePath' is a directory, not a file."
}
if ($archive.Name -ne $expectedArchive) {
    throw "The release archive is named '$($archive.Name)', not '$expectedArchive'."
}
if ($archive.Length -le 0 -or $archive.Length -gt $maxArchiveBytes) {
    throw "The release archive size $($archive.Length) is outside the allowed range."
}

$resolvedStage = (Resolve-Path -LiteralPath $StageDir -ErrorAction Stop).Path
$stageItem = Get-Item -LiteralPath $resolvedStage -ErrorAction Stop
if (-not $stageItem.PSIsContainer) {
    throw "The release stage path '$StageDir' is not a directory."
}

$entries = @(Get-ChildItem -LiteralPath $resolvedStage -Force)
if ($entries.Count -ne $expectedFiles.Count) {
    throw "The release stage has $($entries.Count) entries, not $($expectedFiles.Count)."
}
foreach ($entry in $entries) {
    if ($entry.PSIsContainer) {
        throw "The release stage contains directory '$($entry.Name)'."
    }
}

$stageNames = @($entries | ForEach-Object { $_.Name } | Sort-Object)
$expectedSorted = @($expectedFiles | Sort-Object)
$difference = @(Compare-Object -ReferenceObject $expectedSorted -DifferenceObject $stageNames)
if ($difference.Count -ne 0) {
    throw "The release stage files do not match the three expected archive files."
}

$fileRecords = @()
$expanded = 0L
foreach ($name in $expectedFiles) {
    $path = Join-Path $resolvedStage $name
    $item = Get-Item -LiteralPath $path -ErrorAction Stop
    if ($item.Length -le 0) {
        throw "The release file '$name' is empty."
    }
    $expanded += $item.Length
    if ($expanded -gt $maxArchiveBytes) {
        throw "The released files exceed the allowed expanded size."
    }
    $fileRecords += [pscustomobject]@{
        Name = $name
        Size = [long]$item.Length
        Sha256 = Get-Sha256Hex -Path $path
    }
}

$archiveSize = [long]$archive.Length
$archiveHash = Get-Sha256Hex -Path $resolvedArchive

$lines = @(
    '{',
    '  "product": "norlith-cleaner",',
    '  "channel": "stable",',
    "  `"version`": `"$Version`",",
    '  "architecture": "x64",',
    '  "archive": {',
    "    `"name`": `"$expectedArchive`",",
    "    `"size`": $archiveSize,",
    "    `"sha256`": `"$archiveHash`"",
    '  },',
    '  "files": ['
)
for ($index = 0; $index -lt $fileRecords.Count; $index++) {
    $record = $fileRecords[$index]
    $comma = if ($index -lt ($fileRecords.Count - 1)) { ',' } else { '' }
    $lines += '    {'
    $lines += "      `"name`": `"$($record.Name)`","
    $lines += "      `"size`": $($record.Size),"
    $lines += "      `"sha256`": `"$($record.Sha256)`""
    $lines += "    }$comma"
}
$lines += '  ]'
$lines += '}'
$json = ($lines -join "`n") + "`n"

$outputBytes = (New-Object System.Text.UTF8Encoding($false)).GetBytes($json)
if ($outputBytes.Length -gt $maxManifestBytes) {
    throw "The generated update manifest is too large."
}

# Refuse to emit a file that the strict app-side schema would not accept.
$parsed = $json | ConvertFrom-Json
if ($parsed.product -ne 'norlith-cleaner' -or
    $parsed.channel -ne 'stable' -or
    $parsed.version -ne $Version -or
    $parsed.architecture -ne 'x64' -or
    $parsed.archive.name -ne $expectedArchive -or
    @($parsed.files).Count -ne $expectedFiles.Count) {
    throw "The generated update manifest failed its own shape check."
}

$resolvedOutput = [System.IO.Path]::GetFullPath($OutputPath)
$outputDir = Split-Path -Parent $resolvedOutput
if (-not [string]::IsNullOrEmpty($outputDir)) {
    New-Item -ItemType Directory -Path $outputDir -Force | Out-Null
}
[System.IO.File]::WriteAllBytes($resolvedOutput, $outputBytes)

Write-Host "update manifest: $resolvedOutput"
Write-Host "archive: $($archive.Name) ($archiveSize bytes) sha256=$archiveHash"
