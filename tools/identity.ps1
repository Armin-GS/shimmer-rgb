# Registers the package identity of rgbd.exe (packaging\AppxManifest.xml) over dist\Shimmer RGB, so
# Windows lists Shimmer RGB under Background light control. -Remove undoes it.
# Needs a build by tools\package.ps1 -Identity, administrator rights (the certificate goes in the
# machine's Trusted People), and makeappx.exe and signtool.exe from the Windows SDK. The signing
# certificate is self-signed, for this PC only; its subject is the Publisher in the manifest.
param([switch]$Remove)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$subject = "CN=Shimmer RGB"
$name = "ShimmerRGB"
$out = Join-Path $root "dist\Shimmer RGB"
$msix = Join-Path $root "dist\ShimmerRGB.msix"

$installed = Get-AppxPackage -Name $name
if ($installed) {
    Remove-AppxPackage -Package $installed.PackageFullName
    Write-Host "Removed the registered identity $($installed.PackageFullName)."
}
$certs = @(Get-ChildItem Cert:\CurrentUser\My, Cert:\LocalMachine\TrustedPeople | Where-Object { $_.Subject -eq $subject -and $_.FriendlyName -eq "Shimmer RGB identity" })
if ($Remove) {
    $certs | Remove-Item
    Remove-Item $msix -ErrorAction SilentlyContinue
    Write-Host "Removed $($certs.Count) Shimmer RGB identity certificate(s). Rebuild without -Identity to drop the manifest from rgbd.exe."
    exit 0
}

$bin = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
if (-not $bin) { throw "makeappx.exe was not found: install the Windows SDK (its MSIX packaging and signing tools)." }
$makeappx = $bin.FullName
$signtool = Join-Path $bin.DirectoryName "signtool.exe"
if (-not (Test-Path (Join-Path $out "shimmer.png"))) { throw "dist\Shimmer RGB was not built with -Identity: run tools\package.ps1 -Identity first." }

# the package holds only the manifest, its logo and the public folder Dynamic Lighting reads
$stage = Join-Path $env:TEMP "ShimmerRGB-identity"
Remove-Item $stage -Recurse -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force (Join-Path $stage "public") | Out-Null
Copy-Item (Join-Path $root "packaging\AppxManifest.xml") $stage
Copy-Item (Join-Path $root "ui\icons\shimmer.png") $stage
Set-Content -Path (Join-Path $stage "public\shimmer.txt") -Value "Shimmer RGB" -Encoding utf8
& $makeappx pack /d $stage /p $msix /nv /o
if ($LASTEXITCODE -ne 0) { throw "makeappx failed." }

$cert = $certs | Where-Object { $_.PSParentPath -like "*CurrentUser\My" } | Select-Object -First 1
if (-not $cert) {
    $cert = New-SelfSignedCertificate -Type Custom -Subject $subject -FriendlyName "Shimmer RGB identity" -KeyUsage DigitalSignature `
        -CertStoreLocation Cert:\CurrentUser\My -TextExtension @("2.5.29.37={text}1.3.6.1.5.5.7.3.3", "2.5.29.19={text}")
    $cer = Join-Path $stage "ShimmerRGB.cer"
    Export-Certificate -Cert $cert -FilePath $cer | Out-Null
    Import-Certificate -FilePath $cer -CertStoreLocation Cert:\LocalMachine\TrustedPeople | ForEach-Object { $_.FriendlyName = "Shimmer RGB identity" }
}
& $signtool sign /fd SHA256 /sha1 $cert.Thumbprint $msix
if ($LASTEXITCODE -ne 0) { throw "signtool failed." }

Add-AppxPackage -Path $msix -ExternalLocation $out
Remove-Item $stage -Recurse -ErrorAction SilentlyContinue
Write-Host "Registered. Quit Shimmer RGB from its tray icon, start shimmer-ui.exe again, then choose Shimmer RGB under Background light control in Settings, Personalization, Dynamic Lighting."
