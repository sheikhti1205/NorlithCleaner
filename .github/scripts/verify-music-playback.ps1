param(
    [Parameter(Mandatory = $true)][string]$AppPath,
    [Parameter(Mandatory = $true)][string]$OutFolder
)

$ErrorActionPreference = 'Stop'

if (-not (Test-Path -LiteralPath $AppPath -PathType Leaf)) {
    throw "The app executable was not found at $AppPath."
}
if (Test-Path -LiteralPath $OutFolder) {
    throw "The music playback output folder already exists at $OutFolder. Refusing to reuse stale evidence."
}
New-Item -ItemType Directory -Path $OutFolder -Force | Out-Null

$work = Join-Path $env:TEMP ("norlith-music-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $work -Force | Out-Null
$script:LaunchProfiles = [System.Collections.Generic.List[string]]::new()

function Stop-MusicBrowsers {
    $processes = Get-CimInstance Win32_Process -Filter "Name='msedge.exe' OR Name='chrome.exe'" -ErrorAction SilentlyContinue
    foreach ($process in @($processes)) {
        if (-not $process.CommandLine) { continue }
        foreach ($profile in $script:LaunchProfiles) {
            if ($process.CommandLine.Contains($profile)) {
                & taskkill.exe /PID $process.ProcessId /T /F 2>$null | Out-Null
                break
            }
        }
    }
    # On a CI runner there is no user browser session to protect, so also clear
    # any helper process whose command line no longer names our profile.
    if ($env:CI -eq 'true') {
        & taskkill.exe /IM msedge.exe /T /F 2>$null | Out-Null
        & taskkill.exe /IM chrome.exe /T /F 2>$null | Out-Null
    }
    Start-Sleep -Milliseconds 700
}

function New-ToneWav {
    param([string]$Path, [double]$Frequency = 440.0, [double]$Seconds = 90.0)
    $sampleRate = 44100
    $samples = [int]($sampleRate * $Seconds)
    $dataBytes = $samples * 2
    $writer = [System.IO.BinaryWriter]::new([System.IO.File]::Create($Path))
    try {
        $writer.Write([System.Text.Encoding]::ASCII.GetBytes('RIFF'))
        $writer.Write([int](36 + $dataBytes))
        $writer.Write([System.Text.Encoding]::ASCII.GetBytes('WAVE'))
        $writer.Write([System.Text.Encoding]::ASCII.GetBytes('fmt '))
        $writer.Write([int]16)
        $writer.Write([int16]1)
        $writer.Write([int16]1)
        $writer.Write([int]$sampleRate)
        $writer.Write([int]($sampleRate * 2))
        $writer.Write([int16]2)
        $writer.Write([int16]16)
        $writer.Write([System.Text.Encoding]::ASCII.GetBytes('data'))
        $writer.Write([int]$dataBytes)
        for ($index = 0; $index -lt $samples; $index++) {
            $value = [int16]([Math]::Sin(2.0 * [Math]::PI * $Frequency * $index / $sampleRate) * 1800)
            $writer.Write($value)
        }
    }
    finally {
        $writer.Dispose()
    }
}

function New-MusicPage {
    param(
        [string]$Path,
        [string]$Title,
        [string]$Artist,
        [string]$Album,
        [ValidateSet('file', 'blob')][string]$Mode
    )
    $blob = if ($Mode -eq 'blob') { 'true' } else { 'false' }
    $html = @"
<!doctype html>
<html>
<head>
<meta charset="utf-8">
<title>$Title</title>
<style>
html,body{margin:0;height:100%;background:#10140f;color:#1ed760;font-family:Segoe UI,sans-serif}
main{height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:10px}
strong{font-size:22px}span{color:#ddd;font-size:13px}
audio{max-width:240px}
</style>
</head>
<body>
<main><strong id="status">Starting local player</strong><span>$Title - $Artist</span>
<audio id="media" controls preload="auto"></audio></main>
<script>
const isBlob = $blob;
const metadata = { title: "$Title", artist: "$Artist", album: "$Album" };
const media = document.getElementById('media');
const status = document.getElementById('status');
function makeGeneratedWav() {
  const sampleRate = 22050;
  const seconds = 90;
  const samples = sampleRate * seconds;
  const buffer = new ArrayBuffer(44 + samples * 2);
  const view = new DataView(buffer);
  const text = (offset, value) => {
    for (let i = 0; i < value.length; i++) {
      view.setUint8(offset + i, value.charCodeAt(i));
    }
  };
  text(0, 'RIFF');
  view.setUint32(4, 36 + samples * 2, true);
  text(8, 'WAVE');
  text(12, 'fmt ');
  view.setUint32(16, 16, true);
  view.setUint16(20, 1, true);
  view.setUint16(22, 1, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * 2, true);
  view.setUint16(32, 2, true);
  view.setUint16(34, 16, true);
  text(36, 'data');
  view.setUint32(40, samples * 2, true);
  for (let i = 0; i < samples; i++) {
    const value = Math.sin(2 * Math.PI * 440 * i / sampleRate) * 1800;
    view.setInt16(44 + i * 2, value, true);
  }
  return new Blob([buffer], { type: 'audio/wav' });
}
async function begin() {
  try {
    if (isBlob) {
      media.src = URL.createObjectURL(makeGeneratedWav());
      media.load();
    } else {
      media.src = 'tone.wav';
      media.load();
    }
    if (navigator.mediaSession) {
      navigator.mediaSession.metadata = new MediaMetadata(metadata);
      navigator.mediaSession.playbackState = 'playing';
      try {
        navigator.mediaSession.setActionHandler('play', function () { media.play(); });
        navigator.mediaSession.setActionHandler('pause', function () { media.pause(); });
      } catch (error) {}
    }
    await media.play();
    if (navigator.mediaSession) {
      navigator.mediaSession.playbackState = 'playing';
    }
    status.textContent = 'Playing ' + metadata.title;
  } catch (error) {
    status.textContent = 'Play failed: ' + error;
    document.title = 'ERR ' + error;
  }
}
if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', begin);
} else {
  begin();
}
</script>
</body>
</html>
"@
    Set-Content -LiteralPath $Path -Value $html -Encoding utf8
}

function Invoke-MusicProbe {
    param([string]$App, [string]$Folder)
    New-Item -ItemType Directory -Path $Folder -Force | Out-Null
    $output = (& $App '--music-probe' $Folder 2>&1 | Out-String)
    Set-Content -LiteralPath (Join-Path $Folder 'music-probe.txt') -Value $output -Encoding utf8
    return $output
}

function Test-Capture {
    param(
        [string]$Text,
        [string]$Title,
        [string]$Artist,
        [string]$AppName,
        [bool]$ExpectPlaying
    )
    $session = $Text -match '(?m)^music-session=true\s*$'
    $playing = if ($ExpectPlaying) {
        $Text -match '(?m)^music-playing=true\s*$'
    } else {
        $Text -match '(?m)^music-playing=false\s*$'
    }
    $panel = $Text -match '(?m)^music-panel=ok colours=\d+ bytes=\d+\s*$'
    $autoPanel = $Text -match '(?m)^music-auto-hide-panel=ok colours=\d+ bytes=\d+\s*$'
    $visible = $Text -match '(?m)^music-rail-visible=true\s*$'
    $disc = $Text -match '(?m)^music-disc-visible=true\s*$'
    $auto = $Text -match '(?m)^music-autohide-setting=true\s*$'
    $titleMatch = $Text -match ("(?m)^music-title=" + [regex]::Escape($Title) + "\s*$")
    $artistMatch = $Text -match ("(?m)^music-artist=" + [regex]::Escape($Artist) + "\s*$")
    $appMatch = $Text -match ("(?m)^music-app=" + [regex]::Escape($AppName) + "\s*$")
    return $session -and $playing -and $panel -and $autoPanel -and $visible -and $disc -and $auto -and $titleMatch -and $artistMatch -and $appMatch
}

New-ToneWav -Path (Join-Path $work 'tone.wav')

$browserCandidates = @(
    @{
        Name = 'Edge'
        App = 'Edge'
        Paths = @(
            (Join-Path $env:ProgramFiles 'Microsoft\Edge\Application\msedge.exe'),
            (Join-Path ${env:ProgramFiles(x86)} 'Microsoft\Edge\Application\msedge.exe')
        )
    },
    @{
        Name = 'Chrome'
        App = 'Chrome'
        Paths = @(
            (Join-Path $env:ProgramFiles 'Google\Chrome\Application\chrome.exe'),
            (Join-Path ${env:ProgramFiles(x86)} 'Google\Chrome\Application\chrome.exe')
        )
    }
)

$available = @()
foreach ($candidate in $browserCandidates) {
    foreach ($path in $candidate.Paths) {
        if (Test-Path -LiteralPath $path -PathType Leaf) {
            $available += @{ Name = $candidate.Name; App = $candidate.App; Path = $path }
            break
        }
    }
}
if ($available.Count -eq 0) {
    throw 'No local media provider browser (Edge or Chrome) was available to play music in the runner.'
}

$runs = @()
$edge = $available | Where-Object { $_.Name -eq 'Edge' } | Select-Object -First 1
$chrome = $available | Where-Object { $_.Name -eq 'Chrome' } | Select-Object -First 1
if ($edge) {
    $runs += @{
        Tag = 'edge-audio-file'
        Provider = $edge
        Mode = 'file'
        Title = 'Local File Morning'
        Artist = 'Norlith Test Artist'
        Album = 'Local Audio Album'
    }
    $runs += @{
        Tag = 'edge-generated-blob'
        Provider = $edge
        Mode = 'blob'
        Title = 'Generated Blob Night'
        Artist = 'Second Test Artist'
        Album = 'Generated Blob Album'
    }
}
if ($chrome) {
    $runs += @{
        Tag = 'chrome-audio-file'
        Provider = $chrome
        Mode = 'file'
        Title = 'Chrome Stream Evening'
        Artist = 'Third Test Artist'
        Album = 'Chrome Audio Album'
    }
}

$summary = @()
$failures = @()
try {
    Stop-MusicBrowsers
    $runIndex = 0
    foreach ($run in $runs) {
        $runIndex++
        $slug = $run.Tag
        $providerOut = Join-Path $OutFolder $slug
        New-Item -ItemType Directory -Path $providerOut -Force | Out-Null
        $htmlPath = Join-Path $work "music-$slug.html"
        New-MusicPage -Path $htmlPath -Title $run.Title -Artist $run.Artist -Album $run.Album -Mode $run.Mode
        $url = ([System.Uri]::new($htmlPath)).AbsoluteUri
        $matched = $false
        $lastText = ''
        for ($launch = 1; $launch -le 2 -and -not $matched; $launch++) {
            Stop-MusicBrowsers
            $profileDir = Join-Path $work "profile-$slug-$launch"
            if (Test-Path -LiteralPath $profileDir) {
                Remove-Item -LiteralPath $profileDir -Recurse -Force
            }
            $script:LaunchProfiles.Add($profileDir)
            $arguments = @(
                "--user-data-dir=`"$profileDir`"",
                '--no-first-run',
                '--no-default-browser-check',
                '--disable-extensions',
                '--disable-background-networking',
                '--disable-background-timer-throttling',
                '--disable-backgrounding-occluded-windows',
                '--disable-renderer-backgrounding',
                '--autoplay-policy=no-user-gesture-required',
                '--window-size=460,280',
                '--window-position=40,40',
                "--app=`"$url`""
            )
            $browser = Start-Process -FilePath $run.Provider.Path -ArgumentList ($arguments -join ' ') -PassThru
            for ($attempt = 1; $attempt -le 7; $attempt++) {
                if ($attempt -eq 1) {
                    Start-Sleep -Milliseconds 2800
                } else {
                    Start-Sleep -Milliseconds 900
                }
                $attemptFolder = Join-Path $providerOut ("attempt-$launch-$attempt")
                if (Test-Path -LiteralPath $attemptFolder) {
                    Remove-Item -LiteralPath $attemptFolder -Recurse -Force
                }
                $lastText = Invoke-MusicProbe -App $AppPath -Folder $attemptFolder
                if (Test-Capture -Text $lastText -Title $run.Title -Artist $run.Artist -AppName $run.Provider.App -ExpectPlaying $true) {
                    $matched = $true
                    Copy-Item -LiteralPath (Join-Path $attemptFolder 'music-panel.png') -Destination (Join-Path $providerOut 'music-panel.png') -Force
                    Copy-Item -LiteralPath (Join-Path $attemptFolder 'rail-auto-hide.png') -Destination (Join-Path $providerOut 'rail-auto-hide.png') -Force
                    Copy-Item -LiteralPath (Join-Path $attemptFolder 'music-probe.txt') -Destination (Join-Path $providerOut 'music-probe.txt') -Force
                    break
                }
            }
            Stop-MusicBrowsers
        }
        Get-ChildItem -LiteralPath $providerOut -Directory -Filter 'attempt-*' -ErrorAction SilentlyContinue |
            Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
        if (-not $matched) {
            Set-Content -LiteralPath (Join-Path $providerOut 'last-output.txt') -Value $lastText -Encoding utf8
            $failures += "Provider $($run.Tag) did not expose the expected live media session, metadata and panel captures."
        }
        else {
            $line = "music: captured $($run.Tag) provider=$($run.Provider.App) mode=$($run.Mode) title=$($run.Title)"
            Write-Host $line
            $summary += $line
        }
        Stop-MusicBrowsers
    }

    if ($failures.Count -gt 0) {
        throw ($failures -join ' ')
    }

    # After every player is stopped, the probe should see no session, auto-hide
    # must remove the music disc, and the empty panel still renders honestly.
    $afterOut = Join-Path $OutFolder 'after-stop'
    $afterText = Invoke-MusicProbe -App $AppPath -Folder $afterOut
    $noSession = $afterText -match '(?m)^music-session=false\s*$'
    $notPlaying = $afterText -match '(?m)^music-playing=false\s*$'
    $notVisible = $afterText -match '(?m)^music-rail-visible=false\s*$'
    $discHidden = $afterText -match '(?m)^music-disc-visible=false\s*$'
    $autoOk = $afterText -match '(?m)^music-autohide-setting=true\s*$'
    $panelOk = $afterText -match '(?m)^music-panel=ok colours=\d+ bytes=\d+\s*$'
    $autoPanelOk = $afterText -match '(?m)^music-auto-hide-panel=ok colours=\d+ bytes=\d+\s*$'
    if (-not ($noSession -and $notPlaying -and $notVisible -and $discHidden -and $autoOk -and $panelOk -and $autoPanelOk)) {
        throw "After stopping all music players the probe still reported a session or visible music disc, or failed to hide it. Last output: $afterText"
    }
    $line = 'music: after all players stop, session=false playing=false rail-visible=false disc-visible=false autohide-setting=true and empty panel rendered'
    Write-Host $line
    $summary += $line
    Set-Content -LiteralPath (Join-Path $OutFolder 'music-summary.txt') -Value $summary -Encoding utf8
}
finally {
    Stop-MusicBrowsers
    Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
exit 0
