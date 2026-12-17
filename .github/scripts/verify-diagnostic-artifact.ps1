# Checks the public boundary of the built diagnostic artifact.
#
# Expected: a separate NorlithCleanerDiagnostic.exe with the GUI PE subsystem and
# an embedded manifest whose root is asm.v1 assembly, primary assemblyIdentity
# name is exactly NorlithCleanerDiagnostic, and single asm.v3
# requestedPrivileges/requestedExecutionLevel is asInvoker with explicit
# uiAccess="false". The full product is rejected in its place, even when renamed.
#
# This is a static read. It starts neither program. Process privilege, sentinel
# invariants and Exit behaviour are separate checks; a PE header and a manifest
# prove none of them.
#
# The manifest is read with the Windows SDK Manifest Tool (mt.exe), documented at
# https://learn.microsoft.com/windows/win32/sbscs/mt-exe and invoked as
# `mt.exe -nologo -inputresource:<artifact> -out:<temp file>`. With no resource
# ID, mt.exe defaults to RT_MANIFEST resource ID 1. A copy of the product under
# the diagnostic name is rejected by the SHA-256 comparison.

[CmdletBinding()]
param(
    # Relative paths resolve from the repository root, not the caller's directory.
    [string]$Path = 'target\release\NorlithCleanerDiagnostic.exe',
    [string]$ProductPath = 'target\release\NorlithCleaner.exe'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

# This script lives in .github\scripts, so the repository root is two levels up.
$repoRoot = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)

function Resolve-RepoPath {
    param([string]$Candidate)

    if ([System.IO.Path]::IsPathRooted($Candidate)) {
        return [System.IO.Path]::GetFullPath($Candidate)
    }
    return [System.IO.Path]::GetFullPath((Join-Path $repoRoot $Candidate))
}

function Find-ManifestTool {
    $onPath = @(Get-Command -Name 'mt.exe' -CommandType Application -ErrorAction SilentlyContinue) | Select-Object -First 1
    if ($null -ne $onPath) {
        return $onPath.Path
    }

    $programFilesX86 = [Environment]::GetFolderPath('ProgramFilesX86')
    if ([string]::IsNullOrEmpty($programFilesX86)) {
        return $null
    }
    $sdkBin = Join-Path $programFilesX86 'Windows Kits\10\bin'
    if (-not (Test-Path -LiteralPath $sdkBin -PathType Container)) {
        return $null
    }

    # Windows SDK layout: bin\<version>\x64\mt.exe. Take the highest version.
    $candidate = Get-ChildItem -LiteralPath $sdkBin -Directory -ErrorAction SilentlyContinue |
        Sort-Object -Property Name -Descending |
        ForEach-Object { Join-Path $_.FullName 'x64\mt.exe' } |
        Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } |
        Select-Object -First 1
    if ($null -eq $candidate) {
        return $null
    }
    return $candidate
}

function Assert-GuiPeSubsystem {
    param([string]$ArtifactPath)

    $bytes = [System.IO.File]::ReadAllBytes($ArtifactPath)
    if ($bytes.Length -lt 64) {
        throw "The diagnostic artifact is too small to be a PE file."
    }
    if ($bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
        throw "The diagnostic artifact is not a PE file: it has no MZ header."
    }

    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    if ($peOffset -lt 0 -or ($peOffset + 24) -gt $bytes.Length) {
        throw "The diagnostic artifact has an invalid PE header offset."
    }
    if ($bytes[$peOffset] -ne 0x50 -or $bytes[$peOffset + 1] -ne 0x45 -or $bytes[$peOffset + 2] -ne 0 -or $bytes[$peOffset + 3] -ne 0) {
        throw "The diagnostic artifact has no PE signature."
    }

    $coffOffset = $peOffset + 4
    $optionalSize = [BitConverter]::ToUInt16($bytes, $coffOffset + 16)
    $optionalOffset = $coffOffset + 20
    if ($optionalSize -lt 70 -or ($optionalOffset + $optionalSize) -gt $bytes.Length) {
        throw "The diagnostic artifact has an invalid optional header."
    }

    $magic = [BitConverter]::ToUInt16($bytes, $optionalOffset)
    if ($magic -ne 0x10B -and $magic -ne 0x20B) {
        throw "The diagnostic artifact has an unknown optional header format."
    }

    # Subsystem sits at offset 68 in both PE32 and PE32+ optional headers.
    $subsystem = [BitConverter]::ToUInt16($bytes, $optionalOffset + 68)
    if ($subsystem -ne 2) {
        throw "The diagnostic must use the GUI PE subsystem (2), but its subsystem is $subsystem."
    }
}

$artifactPath = Resolve-RepoPath $Path
$productPath = Resolve-RepoPath $ProductPath

if (-not (Test-Path -LiteralPath $artifactPath -PathType Leaf)) {
    throw "The diagnostic artifact is missing at $artifactPath. Build the diagnostic target before running this check."
}
if (-not (Test-Path -LiteralPath $productPath -PathType Leaf)) {
    throw "The full product artifact is missing at $productPath. The diagnostic check compares against the built product."
}
if ([System.IO.Path]::GetFileName($artifactPath) -ne 'NorlithCleanerDiagnostic.exe') {
    throw "The artifact at $artifactPath is not the expected separate diagnostic NorlithCleanerDiagnostic.exe."
}
if ($artifactPath -eq $productPath) {
    throw "The diagnostic path is the full product path. The diagnostic must be a separate executable."
}

$artifactHash = (Get-FileHash -LiteralPath $artifactPath -Algorithm SHA256).Hash
$productHash = (Get-FileHash -LiteralPath $productPath -Algorithm SHA256).Hash
if ($artifactHash -eq $productHash) {
    throw "The artifact at $artifactPath is byte-for-byte the full product. The diagnostic must be a separate build."
}

Assert-GuiPeSubsystem -ArtifactPath $artifactPath

$mtPath = Find-ManifestTool
if ($null -eq $mtPath) {
    throw "The Windows SDK manifest tool (mt.exe) was not found, so the embedded manifest cannot be read."
}

$manifestPath = Join-Path ([System.IO.Path]::GetTempPath()) ("norlith-diagnostic-manifest-{0}.xml" -f [guid]::NewGuid().ToString('N'))
try {
    & $mtPath -nologo "-inputresource:$artifactPath" "-out:$manifestPath" | Out-Null
    $mtExit = $LASTEXITCODE
    if ($mtExit -ne 0) {
        throw "mt.exe failed to extract the embedded manifest from $artifactPath (exit code $mtExit)."
    }
    if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
        throw "mt.exe reported success but wrote no manifest for $artifactPath. The artifact has no embedded manifest."
    }
    $manifestText = [System.IO.File]::ReadAllText($manifestPath)
}
finally {
    if (Test-Path -LiteralPath $manifestPath -PathType Leaf) {
        Remove-Item -LiteralPath $manifestPath -Force -ErrorAction SilentlyContinue
    }
}

try {
    $manifest = New-Object System.Xml.XmlDocument
    $manifest.XmlResolver = $null
    $manifest.LoadXml($manifestText)
}
catch {
    throw "The embedded manifest is not valid XML: $($_.Exception.Message)"
}

$root = $manifest.DocumentElement
if ($null -eq $root -or $root.LocalName -ne 'assembly' -or $root.NamespaceURI -ne 'urn:schemas-microsoft-com:asm.v1') {
    throw "The manifest root must be assembly in namespace urn:schemas-microsoft-com:asm.v1."
}

$namespaces = New-Object System.Xml.XmlNamespaceManager($manifest.NameTable)
$namespaces.AddNamespace('asmv1', 'urn:schemas-microsoft-com:asm.v1')
$namespaces.AddNamespace('asmv3', 'urn:schemas-microsoft-com:asm.v3')

# Manifest contract for the diagnostic:
# - Root assembly in asm.v1 with exactly one direct asm.v1 assemblyIdentity whose
#   name is exactly NorlithCleanerDiagnostic. This rejects an unrelated GUI
#   asInvoker executable copied to the diagnostic path; it does not authenticate
#   provenance or prove capability isolation.
# - Exactly one requestedExecutionLevel anywhere in the document, at the asm.v3
#   requestedPrivileges/requestedExecutionLevel path, level asInvoker and explicit
#   uiAccess="false". An omitted uiAccess attribute is rejected.
$identities = @($manifest.SelectNodes("/asmv1:assembly/asmv1:assemblyIdentity", $namespaces))
if ($identities.Count -ne 1) {
    throw "The manifest must have exactly one asm.v1 assemblyIdentity directly under assembly, but it has $($identities.Count)."
}
$identityName = ([System.Xml.XmlElement]$identities[0]).GetAttribute('name')
if ($identityName -cne 'NorlithCleanerDiagnostic') {
    throw "The manifest assemblyIdentity name is '$identityName'. It must be exactly NorlithCleanerDiagnostic."
}

$allLevels = @($manifest.SelectNodes("//*[local-name()='requestedExecutionLevel']"))
if ($allLevels.Count -ne 1) {
    throw "The manifest must declare exactly one requestedExecutionLevel element anywhere in the document, but it declares $($allLevels.Count)."
}
$levels = @($manifest.SelectNodes("/asmv1:assembly/asmv3:trustInfo/asmv3:security/asmv3:requestedPrivileges/asmv3:requestedExecutionLevel", $namespaces))
if ($levels.Count -ne 1) {
    throw "The single requestedExecutionLevel must sit at /asmv1:assembly/asmv3:trustInfo/asmv3:security/asmv3:requestedPrivileges/asmv3:requestedExecutionLevel, not another path."
}

$levelElement = [System.Xml.XmlElement]$levels[0]
$level = $levelElement.GetAttribute('level')
if ($level -cne 'asInvoker') {
    throw "The diagnostic manifest requests '$level'. The diagnostic must run with an asInvoker execution level."
}
if ($levelElement.GetAttribute('uiAccess') -cne 'false') {
    throw "The diagnostic manifest must set uiAccess to false."
}

Write-Host "diagnostic artifact: $artifactPath"
Write-Host "product artifact: $productPath"
Write-Host "pe subsystem: gui"
Write-Host "embedded manifest: asm.v1 assemblyIdentity NorlithCleanerDiagnostic, one asm.v3 requestedExecutionLevel asInvoker uiAccess=false"
Write-Host "Static check only. Privilege, sentinel and Exit checks run separately."
