# Points the current Git Bash shell, and nothing else, at the toolchain in .toolchain/: Rust
# (x86_64-pc-windows-gnullvm) and llvm-mingw. Usage: source <project>/tools/env.sh
_shimmer_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export RUSTUP_HOME="$_shimmer_root/.toolchain/rustup"
export CARGO_HOME="$_shimmer_root/.toolchain/cargo"
for _shimmer_dir in "$_shimmer_root/.toolchain/llvm-mingw/bin" "$CARGO_HOME/bin"; do
  case ":$PATH:" in *":$_shimmer_dir:"*) ;; *) export PATH="$_shimmer_dir:$PATH" ;; esac
done
unset _shimmer_root _shimmer_dir
