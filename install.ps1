# Installs hi.ai from the newest release on GitHub. Paste this into PowerShell:
#   irm https://github.com/thejocorp/hi.ai-releases/releases/latest/download/install.ps1 | iex
# The installer puts hi.ai in your own user folder (no admin needed), adds it to the Start menu and opens it.
# $env:HIAI_VERSION = 'v0.1.1' installs that release instead of the newest. Run the line again to reinstall.
# One script block, so the settings below stay out of the PowerShell window it runs in.
& {
  $ErrorActionPreference = 'Stop'
  # Windows PowerShell 5 downloads many times slower while it draws a progress bar
  $ProgressPreference = 'SilentlyContinue'
  $releases = 'https://github.com/thejocorp/hi.ai-releases/releases'
  $from = if ($env:HIAI_VERSION) { "$releases/download/$env:HIAI_VERSION" } else { "$releases/latest/download" }
  $setup = Join-Path $env:TEMP 'hi.ai-setup.exe'
  Write-Host 'downloading hi.ai'
  Invoke-WebRequest "$from/hi.ai-windows-x86_64-setup.exe" -OutFile $setup -UseBasicParsing
  Write-Host 'installing'
  $run = Start-Process $setup -ArgumentList '/S' -Wait -PassThru
  Remove-Item $setup
  if ($run.ExitCode -ne 0) { throw "The hi.ai installer stopped with code $($run.ExitCode)." }
  $app = Join-Path $env:LOCALAPPDATA 'hi.ai\hi-ai-window.exe'
  if (-not (Test-Path $app)) { throw "The installer ran, but $app is not there." }
  Write-Host "installed $app. It is in the Start menu as hi.ai."
  # the release check installs it on a machine without a person
  if (-not $env:CI) { Start-Process $app }
}
