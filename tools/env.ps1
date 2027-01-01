# Points the current PowerShell session, and nothing else, at the toolchain in .toolchain/: Rust
# (x86_64-pc-windows-gnullvm) and llvm-mingw. Usage: . <project>/tools/env.ps1
$root = Split-Path -Parent $PSScriptRoot
$env:RUSTUP_HOME = Join-Path $root '.toolchain\rustup'
$env:CARGO_HOME  = Join-Path $root '.toolchain\cargo'
foreach ($dir in @((Join-Path $root '.toolchain\llvm-mingw\bin'), (Join-Path $env:CARGO_HOME 'bin'))) {
    if (-not ($env:PATH -split ';' | Where-Object { $_ -eq $dir })) { $env:PATH = "$dir;$env:PATH" }
}
