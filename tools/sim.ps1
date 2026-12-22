# Builds Shimmer RGB for a simulated PC (docs/simulation.md) and runs its checks:
#   powershell -ExecutionPolicy Bypass -File tools\sim.ps1           every check
#   powershell -ExecutionPolicy Bypass -File tools\sim.ps1 smoke     one check
#   powershell -ExecutionPolicy Bypass -File tools\sim.ps1 play      the window, to try by hand
# It builds the project as it is now into target\sim, apart from the real program's builds.
param([string]$Check = "")
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$local = Test-Path (Join-Path $root ".toolchain")
if ($local) { . (Join-Path $PSScriptRoot "env.ps1") }
Push-Location $root
try {
    $offline = if ($local) { "--offline" } else { $null }
    cargo build --quiet $offline --target-dir target/sim --features sim -p rgbd -p shimmer-ui -p shimmerctl -p shimmer-sim -p shimmer-simconnect
    if ($LASTEXITCODE -ne 0) { throw "The build failed." }
    & (Join-Path $root "target\sim\debug\shimmer-sim.exe") $Check
    exit $LASTEXITCODE
} finally { Pop-Location }
