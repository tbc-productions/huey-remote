# Installs or updates Huey Remote on Windows, for the current user (no admin needed).
#
#   irm https://raw.githubusercontent.com/tbc-productions/huey-remote/main/install.ps1 | iex
#
# Optional, set before running:
#   $env:HUEY_REMOTE_VERSION = '1.2.0'   a specific release instead of the latest

& {
    $ErrorActionPreference = 'Stop'
    $ProgressPreference = 'SilentlyContinue'   # Invoke-WebRequest is very slow with the progress bar
    [Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

    $api = if ($env:HUEY_REMOTE_API) { $env:HUEY_REMOTE_API.TrimEnd('/') } else { 'https://api.github.com/repos/tbc-productions/huey-remote/releases' }
    $headers = @{ 'User-Agent' = 'huey-remote-install'; Accept = 'application/vnd.github+json' }

    $url = if ($env:HUEY_REMOTE_VERSION) { "$api/tags/v$($env:HUEY_REMOTE_VERSION.TrimStart('v'))" } else { "$api/latest" }
    try {
        $release = Invoke-RestMethod $url -Headers $headers
    } catch {
        Write-Host "Couldn't find a Huey Remote release at $url." -ForegroundColor Red
        Write-Host $_.Exception.Message
        return
    }

    $asset = $release.assets | Where-Object { $_.name -like '*_x64-setup.exe' } | Select-Object -First 1
    if (-not $asset) {
        Write-Host "Release $($release.tag_name) has no Windows installer." -ForegroundColor Red
        return
    }
    $version = $release.tag_name.TrimStart('v')

    Write-Host "Downloading Huey Remote $version..."
    $file = Join-Path ([IO.Path]::GetTempPath()) "huey-remote-$version-setup.exe"
    Invoke-WebRequest $asset.browser_download_url -Headers @{ 'User-Agent' = 'huey-remote-install' } -OutFile $file -UseBasicParsing

    # A running copy would hold its files open.
    Get-Process -Name 'huey-remote', 'Huey Remote' -ErrorAction SilentlyContinue | Stop-Process -Force
    Start-Sleep -Milliseconds 500

    Write-Host 'Installing...'
    $p = Start-Process $file -ArgumentList '/S' -Wait -PassThru
    Remove-Item $file -ErrorAction SilentlyContinue
    if ($p.ExitCode -ne 0) {
        Write-Host "The installer stopped with code $($p.ExitCode)." -ForegroundColor Red
        return
    }

    # Per-user installs go to %LOCALAPPDATA%\Huey Remote.
    $exe = Get-ChildItem (Join-Path $env:LOCALAPPDATA 'Huey Remote') -Filter *.exe -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -notmatch '^uninstall' } | Select-Object -First 1
    if ($exe) { Start-Process $exe.FullName }
    Write-Host "Huey Remote $version is installed. It's in the Start menu and the system tray, and keeps itself up to date." -ForegroundColor Green
}
