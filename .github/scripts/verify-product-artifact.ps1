# Checks the elevation boundary of the built product artifact.
#
# Expected: NorlithCleaner.exe with the GUI PE subsystem and an embedded
# Windows manifest whose single requestedExecutionLevel is requireAdministrator
# with an explicit uiAccess="false". Elevation happens once, at launch, for the
# whole app, so the manifest is the only place that promise is stated.
#
# This is a static read. It starts neither the program nor anything else. A PE
# header and a manifest prove neither privilege nor behaviour; those are
# separate checks.
#
# The manifest is read with the Windows SDK Manifest Tool (mt.exe), documented at
# https://learn.microsoft.com/windows/win32/sbscs/mt-exe and invoked as
# `mt.exe -nologo -inputresource:<artifact> -out:<temp file>`. With no resource
# ID, mt.exe defaults to RT_MANIFEST resource ID 1. The MSVC linker normally
# embeds a default manifest with an asInvoker execution level, so the expected
# failure on an unconfigured product build is the requestedExecutionLevel check
# below, not a missing manifest. A manifest that is genuinely missing or
# unreadable also fails: mt.exe returns nonzero and this script reports that it
# could not extract the manifest.

[CmdletBinding()]
param(
    # Relative paths resolve from the repository root, not the caller's directory.
    [string]$Path = 'target\release\NorlithCleaner.exe'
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
        throw "The product artifact is too small to be a PE file."
    }
    if ($bytes[0] -ne 0x4D -or $bytes[1] -ne 0x5A) {
        throw "The product artifact is not a PE file: it has no MZ header."
    }

    $peOffset = [BitConverter]::ToInt32($bytes, 0x3C)
    if ($peOffset -lt 0 -or ($peOffset + 24) -gt $bytes.Length) {
        throw "The product artifact has an invalid PE header offset."
    }
    if ($bytes[$peOffset] -ne 0x50 -or $bytes[$peOffset + 1] -ne 0x45 -or $bytes[$peOffset + 2] -ne 0 -or $bytes[$peOffset + 3] -ne 0) {
        throw "The product artifact has no PE signature."
    }

    $coffOffset = $peOffset + 4
    $optionalSize = [BitConverter]::ToUInt16($bytes, $coffOffset + 16)
    $optionalOffset = $coffOffset + 20
    if ($optionalSize -lt 70 -or ($optionalOffset + $optionalSize) -gt $bytes.Length) {
        throw "The product artifact has an invalid optional header."
    }

    $magic = [BitConverter]::ToUInt16($bytes, $optionalOffset)
    if ($magic -ne 0x10B -and $magic -ne 0x20B) {
        throw "The product artifact has an unknown optional header format."
    }

    # Subsystem sits at offset 68 in both PE32 and PE32+ optional headers.
    $subsystem = [BitConverter]::ToUInt16($bytes, $optionalOffset + 68)
    if ($subsystem -ne 2) {
        throw "The product must use the GUI PE subsystem (2), but its subsystem is $subsystem."
    }
}

$artifactPath = Resolve-RepoPath $Path

if (-not (Test-Path -LiteralPath $artifactPath -PathType Leaf)) {
    throw "The product artifact is missing at $artifactPath. Build the product before running this check."
}

Assert-GuiPeSubsystem -ArtifactPath $artifactPath

$mtPath = Find-ManifestTool
if ($null -eq $mtPath) {
    throw "The Windows SDK manifest tool (mt.exe) was not found, so the embedded manifest cannot be read."
}

$manifestPath = Join-Path ([System.IO.Path]::GetTempPath()) ("norlith-product-manifest-{0}.xml" -f [guid]::NewGuid().ToString('N'))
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

# Manifest contract for the product:
# - Exactly one requestedExecutionLevel anywhere in the document, so a second one
#   cannot be slipped into another namespace or branch.
# - That single element sits at the asm.v3 requestedPrivileges/
#   requestedExecutionLevel path under asm.v1 assembly/asm.v3 trustInfo/asm.v3
#   security, not at another path.
# - Level is requireAdministrator and uiAccess is explicitly "false". An omitted
#   uiAccess attribute is rejected, as are asInvoker and highestAvailable.
$allLevels = @($manifest.SelectNodes("//*[local-name()='requestedExecutionLevel']"))
if ($allLevels.Count -ne 1) {
    throw "The product manifest must declare exactly one requestedExecutionLevel element anywhere in the document, but it declares $($allLevels.Count)."
}
$levels = @($manifest.SelectNodes("/asmv1:assembly/asmv3:trustInfo/asmv3:security/asmv3:requestedPrivileges/asmv3:requestedExecutionLevel", $namespaces))
if ($levels.Count -ne 1) {
    throw "The single requestedExecutionLevel must sit at /asmv1:assembly/asmv3:trustInfo/asmv3:security/asmv3:requestedPrivileges/asmv3:requestedExecutionLevel, not another path."
}

$levelElement = [System.Xml.XmlElement]$levels[0]
$level = $levelElement.GetAttribute('level')
if ($level -cne 'requireAdministrator') {
    throw "The product manifest requests '$level'. The product must request requireAdministrator."
}
if ($levelElement.GetAttribute('uiAccess') -cne 'false') {
    throw "The product manifest must set uiAccess to false."
}

Write-Host "product artifact: $artifactPath"
Write-Host "pe subsystem: gui"
Write-Host "embedded manifest: requireAdministrator uiAccess=false"
Write-Host "Static check only. Privilege and behaviour checks run separately."
