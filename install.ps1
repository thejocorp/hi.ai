# Installs hi.ai from the newest release on GitHub. Paste this into PowerShell:
#   irm https://github.com/thejocorp/hi.ai-releases/releases/latest/download/install.ps1 | iex
# The installer puts hi.ai in your own user folder (no admin needed), adds it to the Start menu and opens it.
# $env:HIAI_VERSION = 'v0.1.1' installs that release instead of the newest. Run the line again to reinstall.
# $env:HIAI_FROM = '<folder URL>' downloads every file, SHA256SUMS included, from that folder instead of GitHub; it needs
# HIAI_VERSION too. It is a test and offline hook: the folder is fully trusted (its own SHA256SUMS decides), and the script says so.
# Same contract as install.sh: every download is checked against the release's SHA256SUMS (only v0.1.0, v0.1.1 and v0.1.2,
# from before they existed, install without it, on a 404, with a warning; for any other release a missing, unreadable or empty
# SHA256SUMS, or a file it does not list, stops the install), a failure names the step and the command to run by hand,
# and the last line is "hi.ai vX.Y.Z is installed and verified." once the installed hi-ai answers that version.
# One script block, so the settings below stay out of the PowerShell window it runs in.
& {
  $ErrorActionPreference = 'Stop'
  # Windows PowerShell 5 downloads many times slower while it draws a progress bar
  $ProgressPreference = 'SilentlyContinue'
  $step = 'starting'
  $recover = ''
  $setup = Join-Path $env:TEMP "hi.ai-setup-$([guid]::NewGuid().ToString('N').Substring(0,8)).exe"
  try {
    $releases = 'https://github.com/thejocorp/hi.ai-releases/releases'
    $step = 'finding the release'
    if ($env:HIAI_VERSION) { $tag = $env:HIAI_VERSION }
    elseif ($env:HIAI_FROM) { throw 'HIAI_FROM needs HIAI_VERSION too.' }
    else {
      $page = Invoke-WebRequest "$releases/latest" -UseBasicParsing
      # Windows PowerShell 5 and PowerShell 7 name the final address differently
      $final = if ($page.BaseResponse.ResponseUri) { $page.BaseResponse.ResponseUri.AbsoluteUri } else { $page.BaseResponse.RequestMessage.RequestUri.AbsoluteUri }
      $tag = $final.Split('/')[-1]
    }
    # exactly vN.N.N: the tag goes into a URL
    if ($tag -notmatch '^v\d+\.\d+\.\d+$') { throw 'that is not a release name like v0.1.3.' }
    $from = if ($env:HIAI_FROM) { $env:HIAI_FROM } else { "$releases/download/$tag" }
    Write-Host "installing hi.ai $tag"
    if ($env:HIAI_FROM) { Write-Host "Installing from $($env:HIAI_FROM), not from the official releases." }

    $file = 'hi.ai-windows-x86_64-setup.exe'
    $step = 'downloading SHA256SUMS'
    $recover = "Invoke-WebRequest '$from/SHA256SUMS' -OutFile SHA256SUMS"
    $sums = $null
    try { $sums = (Invoke-WebRequest "$from/SHA256SUMS" -UseBasicParsing).Content }
    catch {
      $status = if ($_.Exception.Response) { [int]$_.Exception.Response.StatusCode } else { 0 }
      if ($status -ne 404 -or @('v0.1.0', 'v0.1.1', 'v0.1.2') -notcontains $tag) { throw "could not fetch SHA256SUMS from $from (HTTP $status); it is needed to check the files. Nothing was installed." }
      Write-Host "warning: $tag has no SHA256SUMS (a release from before they existed), so its files are not checked."
    }

    $step = "downloading $file"
    $recover = "Invoke-WebRequest '$from/$file' -OutFile '$setup'; & '$setup' /S"
    Write-Host "downloading $file"
    Invoke-WebRequest "$from/$file" -OutFile $setup -UseBasicParsing
    if ($null -ne $sums -and $sums.Length -eq 0) { throw "SHA256SUMS from $from is empty, so the files cannot be checked. Nothing was installed." }
    if ($sums) {
      $step = "checking $file against SHA256SUMS"
      if ($sums -is [byte[]]) { $sums = [Text.Encoding]::UTF8.GetString($sums) }
      $line = $sums -split "`n" | Where-Object { $_ -match "^[0-9a-fA-F]{64}\s+\*?$([regex]::Escape($file))\s*$" } | Select-Object -First 1
      $want = if ($line) { ($line.Trim() -split '\s+')[0] } else { '' }
      $have = (Get-FileHash $setup -Algorithm SHA256).Hash.ToLower()
      if (-not $want -or $want.ToLower() -ne $have) { throw "the checksum of $file does not match SHA256SUMS (wanted $want, got $have). Nothing was installed." }
    }

    $step = 'installing'
    Write-Host 'installing'
    $run = Start-Process $setup -ArgumentList '/S' -Wait -PassThru
    if ($run.ExitCode -ne 0) { throw "The hi.ai installer stopped with code $($run.ExitCode)." }
    $app = Join-Path $env:LOCALAPPDATA 'hi.ai\hi-ai-window.exe'
    if (-not (Test-Path $app)) { throw "The installer ran, but $app is not there." }

    $step = "verifying that hi-ai answers $tag"
    $cli = Join-Path $env:LOCALAPPDATA 'hi.ai\hi-ai.exe'
    $recover = "& '$cli' --version"
    $got = (& $cli --version 2>&1 | Out-String).Trim()
    if ($got -ne "hi.ai $($tag.Substring(1))") { throw "$cli says '$got', expected 'hi.ai $($tag.Substring(1))'." }
    # shortcut: Windows has no ldd; a missing DLL shows up as the --version call above failing, add a dependency check if a window DLL goes missing alone
    # shortcut: built from the documented behaviour of PATHEXT and the user PATH, not run on Windows here; a person who runs the installer by hand gets no hi.ai command, move this into the installer when it has hooks
    $step = 'adding the hi.ai command'
    $home_ = Split-Path $cli
    Set-Content -Path (Join-Path $home_ 'hi.ai.cmd') -Value '@"%~dp0hi-ai.exe" %*' -Encoding ASCII
    $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
    if (($userPath -split ';') -notcontains $home_) { [Environment]::SetEnvironmentVariable('Path', ($userPath.TrimEnd(';') + ';' + $home_).TrimStart(';'), 'User'); Write-Host "added $home_ to your PATH. Open a new terminal, then type: hi.ai" }
    Remove-Item $setup -ErrorAction SilentlyContinue
    Write-Host "installed $app. It is in the Start menu as hi.ai."
    # the release check installs it on a machine without a person
    if (-not $env:CI) { Start-Process $app }
    Write-Host "hi.ai $tag is installed and verified."
  } catch {
    Write-Host ''
    Write-Host "install.ps1 stopped at the step: $step."
    Write-Host $_.Exception.Message
    if (Test-Path $setup) { Write-Host "The download is kept at $setup" }
    if ($recover) { Write-Host "To finish by hand, run:"; Write-Host "  $recover" }
    Write-Host 'Or run the install line again; it repairs a half done install.'
    # a script run through iex must not close the person's window, so the error is thrown, not exited
    throw
  }
}
