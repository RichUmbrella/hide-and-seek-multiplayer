# Hide and Seek Multiplayer: installer for Windows. Installs the mod, or updates it to this version.
#   irm https://github.com/RichUmbrella/hide-and-seek-multiplayer/releases/latest/download/install-windows.ps1 | iex
# To remove the mod instead, run  $env:HNS_UNINSTALL = 1  first.
& {
$ErrorActionPreference = 'Stop'
$Exe = 'HelloNeighbor-Win64-Shipping.exe'
$Build = '0f79cf018fa35172f1c5b903968e2219bf63393a154c9e315ad31255992c938f'
$Dll = 'XAPOFX1_5.dll'
$Url = 'https://github.com/RichUmbrella/hide-and-seek-multiplayer/releases/download/@TAG@/XAPOFX1_5.dll'
$Sha = '@SHA@'
$remove = [bool]$env:HNS_UNINSTALL

if (Get-Process -Name ($Exe -replace '\.exe$') -ErrorAction SilentlyContinue) { Write-Host 'Close the game first, then run this again.'; return }

Write-Host 'Looking for the game...'
# Epic keeps a note of where each game is installed.
$roots = @()
$manifests = Join-Path $env:ProgramData 'Epic\EpicGamesLauncher\Data\Manifests'
if (Test-Path $manifests) {
  foreach ($f in Get-ChildItem $manifests -Filter *.item) {
    try { $roots += (Get-Content $f.FullName -Raw | ConvertFrom-Json).InstallLocation } catch {}
  }
}
# Hello Neighbor, the first game, has a program of the same name, so the contents decide.
function Find-Game($places) {
  @($places | Where-Object { $_ -and (Test-Path $_) } |
    ForEach-Object { Get-ChildItem $_ -Recurse -Filter $Exe -ErrorAction SilentlyContinue } |
    Where-Object { (Get-FileHash $_.FullName -Algorithm SHA256).Hash -eq $Build } |
    ForEach-Object { $_.DirectoryName } | Select-Object -Unique)
}
$games = Find-Game $roots
if (-not $games) {
  $d = Read-Host 'Did not find Hello Neighbor: Hide and Seek (Epic). Paste the game''s folder, or press Enter to stop'
  if (-not $d) { return }
  $games = Find-Game @($d.Trim('"'))
  if (-not $games) { Write-Host 'The game is not in that folder, or it is another version than the mod was made for.'; return }
}

if ($remove) {
  foreach ($g in $games) { Remove-Item (Join-Path $g $Dll) -ErrorAction SilentlyContinue; Write-Host "Removed from $g" }
  return
}

Write-Host 'Downloading the mod...'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor 3072 # TLS 1.2 for older Windows
$tmp = Join-Path $env:TEMP "hns-mp-$PID.dll"
try {
  $ProgressPreference = 'SilentlyContinue' # the progress bar makes the download many times slower
  Invoke-WebRequest $Url -OutFile $tmp -UseBasicParsing
  if ((Get-FileHash $tmp -Algorithm SHA256).Hash -ne $Sha) { Write-Host 'The download is damaged. Run this again.'; return }
  foreach ($g in $games) {
    Copy-Item $tmp (Join-Path $g "$Dll.new") -Force
    Move-Item (Join-Path $g "$Dll.new") (Join-Path $g $Dll) -Force
    Write-Host "Installed in $g"
  }
  Write-Host 'Done. Start the game: MULTIPLAYER is in the main menu.'
} finally { Remove-Item $tmp -ErrorAction SilentlyContinue }
}
