# Builds the simulation (docs/simulation.md) into target\sim and runs every check, or the one named
# by -Check; "play" opens the window instead.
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
