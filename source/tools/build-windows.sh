#!/bin/bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Builds the plugin for Windows from a Mac or Linux, with zig as the C compiler (the TLS
# library) and the linker. It builds for Windows on ARM, or with ARCH=x86_64 for Intel and
# AMD, into target/<arch>-pc-windows-gnullvm/release/alpaca-source-librespot.exe. Run
# tools/patch.sh first. `ZIG` names another zig than the one on the PATH.
#
# zig's MinGW links the UCRT, where Rust names msvcrt, and the link misses a few functions:
# sincos and sincosf, which Rust's standard library calls, and on ARM the stack probe
# __chkstk that LLVM calls before a large stack frame. A small file gives them; the probe
# is the one in zig's own compiler_rt.
set -eu
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
zig="${ZIG:-zig}"
if ! $zig version >/dev/null 2>&1; then
    echo "build-windows.sh: zig is not installed" >&2
    exit 1
fi
arch="${ARCH:-aarch64}"
case "$arch" in
    aarch64 | x86_64) ;;
    *)
        echo "build-windows.sh: ARCH is aarch64 or x86_64" >&2
        exit 1
        ;;
esac
target="$arch-pc-windows-gnullvm"
rustup target add "$target" >/dev/null

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cat >"$work/missing.c" <<'C'
#include <math.h>
void sincos(double x, double *s, double *c) { *s = sin(x); *c = cos(x); }
void sincosf(float x, float *s, float *c) { *s = sinf(x); *c = cosf(x); }
#ifdef __aarch64__
/* touches each page of the frame about to be made, x15 * 16 bytes below the stack */
__asm__(".globl __chkstk\n"
        "__chkstk:\n"
        "    lsl x16, x15, #4\n"
        "    mov x17, sp\n"
        "1:  sub x17, x17, 4096\n"
        "    subs x16, x16, 4096\n"
        "    ldr xzr, [x17]\n"
        "    b.gt 1b\n"
        "    ret\n");
#endif
C
$zig cc -target "$arch-windows-gnu" -O2 -c "$work/missing.c" -o "$work/missing.o"

# the compiler and the linker in one: the flags zig does not take are left out, and a link
# (no -c, -E or -S) gets missing.o
cat >"$work/cc" <<SCRIPT
#!/bin/bash
args=(); compile=0
for a in "\$@"; do
    case "\$a" in
        --target=*|-Wl,-Bdynamic|-Wl,-Bstatic|-Wl,-O1|--unwindlib=none|-lmsvcrt) ;;
        -c|-E|-S) compile=1; args+=("\$a") ;;
        *) args+=("\$a") ;;
    esac
done
[ \$compile = 0 ] && args+=("$work/missing.o")
exec $zig cc -target $arch-windows-gnu "\${args[@]}"
SCRIPT
printf '#!/bin/sh\nexec %s ar "$@"\n' "$zig" >"$work/ar"
chmod +x "$work/cc" "$work/ar"

# cargo and the cc crate read the compiler for a target from variables named after it
upper="$(echo "$arch" | tr '[:lower:]' '[:upper:]')"
export "CC_${arch}_pc_windows_gnullvm=$work/cc" "AR_${arch}_pc_windows_gnullvm=$work/ar"
export "CARGO_TARGET_${upper}_PC_WINDOWS_GNULLVM_LINKER=$work/cc"
cargo build --release --target "$target"
echo "$(pwd)/target/$target/release/alpaca-source-librespot.exe"
