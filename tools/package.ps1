# Release build into dist\Shimmer RGB, plus a zip of that folder. Shimmer RGB must not be running
# from dist.
# -Msi: also a Windows Installer package, its version without a pre-release suffix. Needs the WiX 5
# command `wix` on PATH, with its extension WixToolset.UI.wixext.
# -Identity: rgbd.exe names its package identity (packaging\rgbd.manifest) and the folder gets the
# package logo; tools\identity.ps1 registers it.
param([switch]$Identity, [switch]$Msi)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
# the project-local toolchain and crate cache, when present
$local = Test-Path (Join-Path $root ".toolchain")
if ($local) { . (Join-Path $PSScriptRoot "env.ps1") }

Push-Location $root
try {
    if ($Identity) { $env:SHIMMER_IDENTITY = "1" } else { Remove-Item Env:SHIMMER_IDENTITY -ErrorAction SilentlyContinue }
    $offline = if ($local) { "--offline" } else { $null }
    cargo build --release $offline -p rgbd -p shimmer-ui -p shimmerctl
    if ($LASTEXITCODE -ne 0) { throw "The build failed." }
    $version = (Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
    $out = Join-Path $root "dist\Shimmer RGB"
    # a fresh folder
    if (Test-Path $out) { Remove-Item $out -Recurse -Force }
    New-Item -ItemType Directory -Force $out | Out-Null
    foreach ($exe in "rgbd.exe", "shimmer-ui.exe", "shimmerctl.exe") {
        Copy-Item (Join-Path $root "target\release\$exe") $out -Force
    }
    # the SMBus modules RAM lighting loads into PawnIO, with their licence
    Copy-Item (Join-Path $root "packaging\pawnio\*") $out -Force
    # PawnIO's latest installer, which RAM lighting runs when PawnIO is missing; cached in
    # target\pawnio, and shipped only with a valid signature of PawnIO's publisher
    $cache = Join-Path $root "target\pawnio"
    New-Item -ItemType Directory -Force $cache | Out-Null
    try {
        # the token raises the API rate limit
        $headers = if ($env:GH_TOKEN) { @{ Authorization = "Bearer $env:GH_TOKEN" } } else { @{} }
        $release = Invoke-RestMethod -Headers $headers "https://api.github.com/repos/namazso/PawnIO.Setup/releases/latest"
        $setup = Join-Path $cache "PawnIO_setup-$($release.tag_name).exe"
        if (-not (Test-Path $setup)) {
            $asset = $release.assets | Where-Object name -eq "PawnIO_setup.exe"
            Invoke-WebRequest -UseBasicParsing $asset.browser_download_url -OutFile $setup
        }
    } catch {
        # offline: the newest cached one
        $setup = Get-ChildItem $cache -Filter "PawnIO_setup-*.exe" | Sort-Object LastWriteTime | Select-Object -Last 1 -ExpandProperty FullName
        if (-not $setup) { throw "Could not fetch PawnIO's installer: $_" }
    }
    $signature = Get-AuthenticodeSignature $setup
    if ($signature.Status -ne "Valid" -or $signature.SignerCertificate.Subject -notmatch '(^|, )O=namazso(,|$)') {
        Remove-Item $setup
        throw "PawnIO's installer is not signed by its publisher; it was removed."
    }
    Copy-Item $setup (Join-Path $out "PawnIO_setup.exe")
    Write-Host "PawnIO: $(Split-Path -Leaf $setup)"
    Copy-Item (Join-Path $root "LICENSE") $out -Force
    Copy-Item (Join-Path $root "packaging\Read me first.txt") $out -Force
    if ($Identity) {
        Copy-Item (Join-Path $root "ui\icons\shimmer.png") $out -Force
    } else {
        Remove-Item (Join-Path $out "shimmer.png") -ErrorAction SilentlyContinue
    }
    $zip = Join-Path $root "dist\Shimmer-RGB-$version-portable.zip"
    Compress-Archive -Path $out -DestinationPath $zip -Force
    Write-Host "Ready: $out (start shimmer-ui.exe), and $zip"
    if ($Msi) {
        $msiFile = Join-Path $root "dist\Shimmer-RGB-$version-setup.msi"
        wix build (Join-Path $root "packaging\shimmer.wxs") -arch x64 -ext WixToolset.UI.wixext -d "Version=$($version -replace '-.*')" -d "Dist=$out" -o $msiFile
        if ($LASTEXITCODE -ne 0) { throw "The installer build failed." }
        # the build's debug database
        Remove-Item ([IO.Path]::ChangeExtension($msiFile, ".wixpdb")) -ErrorAction SilentlyContinue
        Write-Host "Ready: $msiFile"
    }
} finally {
    Remove-Item Env:SHIMMER_IDENTITY -ErrorAction SilentlyContinue
    Pop-Location
}
