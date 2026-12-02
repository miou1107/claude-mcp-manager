# One-line installer for Windows 10/11 (run in PowerShell):
#   irm https://miou1107.github.io/claude-mcp-manager/install.ps1 | iex
#
# It downloads the latest release, checks it against the release's SHA256SUMS and runs it once (the
# program then copies itself to %LOCALAPPDATA%\claude-mcp-manager and opens the manager page). It
# also adds "Claude MCP Manager" to the Start menu so the page can be opened again later.
# A file downloaded by PowerShell is not marked as coming from the internet, so Windows runs it
# without the "Windows protected your PC" prompt.
#
# Test-only environment variables:
#   CMM_INSTALL_BASE     release download base (default: GitHub latest release)
#   CMM_INSTALL_NO_OPEN  set to 1 to download and check only, without running the program

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'   # the progress bar makes downloads very slow in PowerShell 5
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $app   = 'Claude MCP Manager'
    $asset = 'claude-mcp-manager-win-x64.exe'
    $base  = if ($env:CMM_INSTALL_BASE) { $env:CMM_INSTALL_BASE } else { 'https://github.com/miou1107/claude-mcp-manager/releases/latest/download' }

    function Fail($msg) { throw "Claude MCP Manager: $msg" }

    try {
        if (-not [Environment]::Is64BitOperatingSystem) { Fail 'only 64-bit Windows is supported.' }

        # The program keeps running from the downloaded file (it serves the manager page), so a file
        # from an earlier run can still be in use. Each run downloads into a folder of its own and
        # clears the earlier folders it can.
        $root = Join-Path $env:TEMP 'claude-mcp-manager-install'
        New-Item -ItemType Directory -Force -Path $root | Out-Null
        Get-ChildItem -Path $root -ErrorAction SilentlyContinue | Remove-Item -Recurse -Force -ErrorAction SilentlyContinue
        $dir = Join-Path $root ([guid]::NewGuid().ToString('N').Substring(0, 8))
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
        $exe  = Join-Path $dir $asset
        $sums = Join-Path $dir 'SHA256SUMS'

        Write-Host "Downloading $app..."
        try {
            Invoke-WebRequest -UseBasicParsing -Uri "$base/$asset" -OutFile $exe
            Invoke-WebRequest -UseBasicParsing -Uri "$base/SHA256SUMS" -OutFile $sums
        } catch { Fail 'download failed. Check the network and try again.' }

        $want = ''
        foreach ($line in Get-Content $sums) {
            $parts = $line -split '\s+'
            if ($parts.Count -ge 2 -and $parts[1].TrimStart('*') -eq $asset) { $want = $parts[0].ToLower() }
        }
        $have = (Get-FileHash -Algorithm SHA256 -Path $exe).Hash.ToLower()
        if (-not $want -or $want -ne $have) {
            Remove-Item -Recurse -Force $dir
            Fail 'the download does not match SHA256SUMS; nothing was installed.'
        }

        if ($env:CMM_INSTALL_NO_OPEN -eq '1') {
            Write-Host "Downloaded and checked: $exe"
            return
        }

        Start-Process -FilePath $exe
        Write-Host "Opening $app. The manager page will open in your browser."

        # Start menu entry pointing at the installed copy, which is the one that updates itself.
        $installed = Join-Path $env:LOCALAPPDATA 'claude-mcp-manager\claude-mcp-manager.exe'
        for ($i = 0; $i -lt 30 -and -not (Test-Path $installed); $i++) { Start-Sleep -Milliseconds 500 }
        if (Test-Path $installed) {
            $lnk = Join-Path ([Environment]::GetFolderPath('Programs')) "$app.lnk"
            $sc = (New-Object -ComObject WScript.Shell).CreateShortcut($lnk)
            $sc.TargetPath = $installed
            $sc.WorkingDirectory = Split-Path $installed
            $sc.IconLocation = "$installed,0"
            $sc.Save()
            Write-Host "Added $app to the Start menu."
        }

        Write-Host ""
        Write-Host "All done. You can close this window."
        Write-Host "To add MCP servers or change settings later, open the Start menu and search for $app."
    } catch {
        # Show the reason without closing the user's PowerShell window (no `exit`).
        Write-Host $_.Exception.Message -ForegroundColor Red
    }
}
