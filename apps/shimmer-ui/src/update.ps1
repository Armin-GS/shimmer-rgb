# Installs a downloaded Shimmer RGB release once the window and the background program have
# quit: checks the package against its SHA-256, runs the installer (installed copy) or copies the
# zip's files over the program folder (unzipped copy), starts Shimmer RGB again and deletes the
# download. A package that fails the check is not installed; the current version starts again.
param([string]$App, [string]$Package, [string]$Sum)

$download = Split-Path $Package
Set-Location $env:TEMP
try {
    # both programs closed, up to a minute
    for ($i = 0; $i -lt 120; $i++) {
        $left = Get-Process shimmer-ui, rgbd -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -and $_.Path.StartsWith($App, [StringComparison]::OrdinalIgnoreCase) }
        if (-not $left) { break }
        Start-Sleep -Milliseconds 500
    }
    $want = ((Get-Content $Sum -Raw).Trim() -split '\s+')[0]
    if ((Get-FileHash $Package -Algorithm SHA256).Hash -ne $want) { throw "checksum" }
    if ($Package.EndsWith(".msi")) {
        Start-Process msiexec.exe -ArgumentList "/i", "`"$Package`"", "/passive", "/norestart" -Verb RunAs -Wait
    } else {
        Expand-Archive $Package -DestinationPath (Join-Path $download "files") -Force
        Copy-Item (Join-Path $download "files\Shimmer RGB\*") $App -Recurse -Force
    }
} catch {
} finally {
    Start-Process (Join-Path $App "shimmer-ui.exe")
    Remove-Item $download -Recurse -Force -ErrorAction SilentlyContinue
}
