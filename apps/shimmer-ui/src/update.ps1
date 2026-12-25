# Installs a downloaded Shimmer RGB release once the window and the background program have
# quit: checks the package against its SHA-256, runs the installer (installed copy) or copies the
# zip's files over the program folder (unzipped copy), starts Shimmer RGB again and deletes the
# download. A package that fails the check is not installed: the log says so and the current version
# starts again. The package is held open from before the check until it is installed, so no other
# program can change it in between.
param([string]$App, [string]$Package, [string]$Sum)

$ErrorActionPreference = "Stop"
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
    $held = [IO.File]::Open($Package, "Open", "Read", "Read")
    $want = ((Get-Content $Sum -Raw).Trim() -split '\s+')[0]
    if ((Get-FileHash -InputStream $held -Algorithm SHA256).Hash -ne $want) { throw "its checksum is wrong" }
    if ($Package.EndsWith(".msi")) {
        Start-Process msiexec.exe -ArgumentList "/i", "`"$Package`"", "/passive", "/norestart" -Verb RunAs -Wait
    } else {
        Expand-Archive $Package -DestinationPath (Join-Path $download "files") -Force
        Copy-Item (Join-Path $download "files\Shimmer RGB\*") $App -Recurse -Force
    }
} catch {
    $line = "$(Get-Date -Format "yyyy-MM-dd HH:mm:ss") update: not installed: $($_.Exception.Message)"
    Add-Content (Join-Path $env:APPDATA "Shimmer RGB\log.txt") $line -Encoding UTF8
} finally {
    if ($held) { $held.Dispose() }
    Start-Process (Join-Path $App "shimmer-ui.exe")
    Remove-Item $download -Recurse -Force -ErrorAction SilentlyContinue
}
