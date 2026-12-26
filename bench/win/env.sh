# Source this: lets cargo build for Windows on Linux with llvm-mingw (unpacked in ~/.cache/hayai-dev/llvm-mingw).
D=${HAYAI_DEV:-$HOME/.cache/hayai-dev}
export PATH="$PATH:$D/llvm-mingw/bin"
# Rust's gnu target asks for GCC's helper libraries; clang's runtime already has what is in them.
mkdir -p "$D/win-shim"
for n in gcc gcc_eh; do [ -f "$D/win-shim/lib$n.a" ] || cp "$D/llvm-mingw/x86_64-w64-mingw32/lib/libunwind.a" "$D/win-shim/lib$n.a"; done
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-clang
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-Lnative=$D/win-shim -Clink-arg=-static"
