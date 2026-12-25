# Install KochuKunj on Windows, for the current user (no admin needed):
#
#   irm https://raw.githubusercontent.com/AbyvargheseMandapathel/entebot/main/scripts/install.ps1 | iex
#
# It downloads the latest release, checks its SHA-256, installs it in %LOCALAPPDATA%\KochuKunj Server, starts it in
# the background, starts it again when you sign in, and prints the address to open. Run it again to update.
#
# Options: run it as a script block to pass them, e.g.
#   & ([scriptblock]::Create((irm .../install.ps1))) -Uninstall
#   -Version vX.Y.Z   install that release instead of the latest
#   -NoService        install only; start it yourself with `kochukunj serve`
#   -Uninstall        stop it and remove the program (your data is kept)
# Environment: KOCHUKUNJ_REPO (owner/repo), KOCHUKUNJ_DOWNLOAD_URL (folder with the release files, for mirrors and tests),
# KOCHUKUNJ_INSTALL_DIR (another folder; PATH is left alone).
param([string]$Version = "latest", [switch]$NoService, [switch]$Uninstall)
$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue" # Invoke-WebRequest is many times slower with the progress bar

$Repo = if ($env:KOCHUKUNJ_REPO) { $env:KOCHUKUNJ_REPO } else { "AbyvargheseMandapathel/entebot" }
# KOCHUKUNJ_INSTALL_DIR: install somewhere else, and leave PATH alone (for tests and portable copies).
# Not %LOCALAPPDATA%\KochuKunj: the desktop app installs there, and both keep their UI in a "web" folder.
$Dir = if ($env:KOCHUKUNJ_INSTALL_DIR) { $env:KOCHUKUNJ_INSTALL_DIR } else { Join-Path $env:LOCALAPPDATA "KochuKunj Server" }
# Where kochukunj.exe keeps agents and chats unless told otherwise (data_dir in crates/headless/src/main.rs).
$Data = if ($env:KOCHUKUNJ_DATA_DIR) { $env:KOCHUKUNJ_DATA_DIR } else { Join-Path $env:LOCALAPPDATA "KochuKunj\data" }
$Exe = Join-Path $Dir "kochukunj.exe"
$Startup = Join-Path ([Environment]::GetFolderPath("Startup")) "KochuKunj.vbs"
$Url = "http://127.0.0.1:8787"

function Say($m) { Write-Host "==> $m" -ForegroundColor Cyan }
function Stop-KochuKunj {
  Get-Process -Name kochukunj -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe } | Stop-Process -Force -ErrorAction SilentlyContinue
  Start-Sleep -Milliseconds 300
}
function Set-UserPath([bool]$add) {
  if ($env:KOCHUKUNJ_INSTALL_DIR) { return }
  $p = [Environment]::GetEnvironmentVariable("Path", "User"); if (-not $p) { $p = "" }
  $parts = $p.Split(";") | Where-Object { $_ -and $_ -ne $Dir }
  if ($add) { $parts = @($parts) + $Dir }
  [Environment]::SetEnvironmentVariable("Path", ($parts -join ";"), "User")
}

if ($Uninstall) {
  Say "Removing KochuKunj"
  Stop-KochuKunj
  Remove-Item $Startup -Force -ErrorAction SilentlyContinue
  Remove-Item $Exe, (Join-Path $Dir "web"), (Join-Path $Dir "LICENSE") -Recurse -Force -ErrorAction SilentlyContinue
  Set-UserPath $false
  Say "Done. Your agents and chats are still in $Data (delete it to remove them too)."
  return
}

$arch = if ([Environment]::Is64BitOperatingSystem) { "x64" } else { throw "KochuKunj needs 64-bit Windows." }
if ($env:PROCESSOR_ARCHITECTURE -eq "ARM64") { Say "Windows on ARM: installing the x64 build (it runs under emulation)" }
$Name = "kochukunj-windows-$arch"
$Base = if ($env:KOCHUKUNJ_DOWNLOAD_URL) { $env:KOCHUKUNJ_DOWNLOAD_URL.TrimEnd("/") }
        elseif ($Version -eq "latest") { "https://github.com/$Repo/releases/latest/download" }
        else { "https://github.com/$Repo/releases/download/$Version" }

$Tmp = Join-Path ([IO.Path]::GetTempPath()) ("kochukunj-install-" + [Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Tmp | Out-Null
try {
  Say "Downloading $Name ($Version)"
  $zip = Join-Path $Tmp "$Name.zip"
  try { Invoke-WebRequest "$Base/$Name.zip" -OutFile $zip -UseBasicParsing } catch { throw "Could not download $Base/$Name.zip (is there a release for Windows?): $($_.Exception.Message)" }
  # Saved to a file and read as text: release hosts send it as binary, which Invoke-WebRequest would give as bytes.
  $sumFile = Join-Path $Tmp "sum.txt"
  Invoke-WebRequest "$Base/$Name.zip.sha256" -OutFile $sumFile -UseBasicParsing
  $want = ((Get-Content $sumFile -Raw).Trim() -split "\s+")[0].TrimStart("*").ToLower()
  $got = (Get-FileHash $zip -Algorithm SHA256).Hash.ToLower()
  if ($want -ne $got) { throw "Checksum mismatch: the download is damaged or was changed (expected $want, got $got)." }
  Say "Checksum OK"
  Expand-Archive $zip -DestinationPath $Tmp -Force

  Stop-KochuKunj
  New-Item -ItemType Directory -Path $Dir -Force | Out-Null
  Remove-Item (Join-Path $Dir "web") -Recurse -Force -ErrorAction SilentlyContinue
  Copy-Item (Join-Path $Tmp "$Name\*") $Dir -Recurse -Force # kochukunj.exe with web\ beside it
  Set-UserPath $true
  Say "Installed $Exe"
} finally {
  Remove-Item $Tmp -Recurse -Force -ErrorAction SilentlyContinue
}

if (-not $NoService) {
  # Start at sign-in with no console window (a tiny VBScript in the Startup folder), and start it now.
  Set-Content -Path $Startup -Encoding ASCII -Value "CreateObject(""WScript.Shell"").Run """"""$Exe"""" serve"", 0, False"
  Start-Process -FilePath $Exe -ArgumentList "serve" -WindowStyle Hidden
  $up = $false
  foreach ($i in 1..20) {
    try { Invoke-WebRequest "$Url/api/agents" -UseBasicParsing -TimeoutSec 2 | Out-Null; $up = $true; break } catch { Start-Sleep -Milliseconds 500 }
  }
  if ($up) { Say "Running in the background (and at every sign-in)" } else { Say "KochuKunj is starting; if $Url does not open, run: kochukunj serve" }
}

Write-Host ""
Write-Host "  KochuKunj is installed. Open $Url in your browser."
Write-Host ""
Write-Host "  Next: add a model key (menu -> Providers and keys), or pick 'Ollama (local models)'"
Write-Host "  when you create an agent. Pair your phone from the menu -> Pair phone."
Write-Host "  Update: run this installer again.  Open a new terminal to use the 'kochukunj' command."
