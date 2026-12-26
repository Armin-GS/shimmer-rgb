# Installs the package in dist without its pages, updates it, removes it, and checks that the
# folder and shortcuts chosen are used and kept. For a build runner: it needs administrator rights
# and stops at once where Shimmer RGB is installed already.
# Run after tools\package.ps1 -Msi: powershell -ExecutionPolicy Bypass -File tools\test-installer.ps1
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$key = "HKLM:\SOFTWARE\Shimmer RGB"
if ((Test-Path $key) -or (Test-Path "$env:ProgramFiles\Shimmer RGB")) { throw "Shimmer RGB is installed here; not touching it." }

$first = Get-ChildItem (Join-Path $root "dist") -Filter "*-setup.msi" | Select-Object -First 1 -ExpandProperty FullName
# the same package built again is another product to Windows, as the next version is
$next = Join-Path $env:TEMP "shimmer-next.msi"
Push-Location $root
wix build packaging\shimmer.wxs -arch x64 -ext WixToolset.UI.wixext -d Version=99.0.0 -d "Dist=$root\dist\Shimmer RGB" -o $next
if ($LASTEXITCODE -ne 0) { throw "The second installer build failed." }
Pop-Location

function Invoke-Msi([string]$What, [string[]]$Arguments) {
    $p = Start-Process msiexec.exe -ArgumentList ($Arguments + "/qn", "/norestart") -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "$What ended with $($p.ExitCode)" }
}
function Confirm-That([string]$What, [bool]$Holds) {
    if (-not $Holds) { throw "Not so: $What" }
    Write-Host "ok  $What"
}
$folder = Join-Path $env:SystemDrive "Shimmer test\Shimmer RGB"
$start = Join-Path $env:ProgramData "Microsoft\Windows\Start Menu\Programs\Shimmer RGB.lnk"
$desktop = Join-Path $env:PUBLIC "Desktop\Shimmer RGB.lnk"

Invoke-Msi "The installation" "/i", "`"$first`"", "INSTALLFOLDER=`"$folder`"", "DESKTOPSHORTCUT=1", 'STARTMENUSHORTCUT=""'
Confirm-That "it is in the folder chosen" (Test-Path "$folder\shimmer-ui.exe")
Confirm-That "the app can read the folder" ((Get-ItemProperty $key).InstallFolder -eq "$folder\")
Confirm-That "the desktop shortcut is there" (Test-Path $desktop)
Confirm-That "the Start menu entry is not" (-not (Test-Path $start))

# as the app's own update runs it: no choices given
Invoke-Msi "The update" "/i", "`"$next`""
Confirm-That "the update is in the same folder" (Test-Path "$folder\shimmer-ui.exe")
Confirm-That "and not in Program Files" (-not (Test-Path "$env:ProgramFiles\Shimmer RGB"))
Confirm-That "the desktop shortcut is kept" (Test-Path $desktop)
Confirm-That "the Start menu entry is still not there" (-not (Test-Path $start))

Invoke-Msi "The removal" "/x", "`"$next`""
Confirm-That "nothing is left" (-not ((Test-Path "$folder\shimmer-ui.exe") -or (Test-Path $desktop) -or (Test-Path $key)))

Invoke-Msi "A plain installation" "/i", "`"$first`""
Confirm-That "by itself it goes to Program Files" (Test-Path "$env:ProgramFiles\Shimmer RGB\shimmer-ui.exe")
Confirm-That "with a Start menu entry" (Test-Path $start)
Confirm-That "and none on the desktop" (-not (Test-Path $desktop))
Invoke-Msi "The removal" "/x", "`"$first`""
Remove-Item $next
