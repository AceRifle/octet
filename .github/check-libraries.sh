#!/usr/bin/env bash
# Checks that a built `octet` needs no library a plain computer lacks.
#
#   .github/check-libraries.sh <program file>
#
# Octet is released as one file that runs on a plain Ubuntu server or a
# plain Windows 10/11. A program can still need shared libraries from the
# computer it runs on; this lists the ones the file names (read from the
# file itself, so it does not matter what the machine running the check has
# installed) and fails, naming them, when any is not on the list below.
# The first build of 1.2.0, which was never published, made a Linux file
# that needed libblas.so.3 (the speech engine had found a BLAS on the
# machine that built it) and did not start without it; this check is there
# so that no published file can need such a library.
#
# Linux (an ELF file): glibc's own libraries, libgcc_s and libstdc++.
# libstdc++ comes with the speech engine (C++); its package (libstdc++6) is
# one apt itself needs, so every Ubuntu and Debian has it. The newest glibc
# and libstdc++ versions the file asks for are printed too: they decide the
# oldest system it runs on.
# Windows (an .exe): parts of Windows itself. Never the Visual C++ runtime
# (vcruntime140, msvcp140, the api-ms-win-crt-* sets, ucrtbase: the C
# runtime is built into the program), OpenMP (vcomp) or a BLAS.
set -euo pipefail

file="${1:?usage: check-libraries.sh <program file>}"
if [ ! -f "$file" ]; then
  echo "::error title=Program not found::$file was not built, so what it needs cannot be checked."
  exit 1
fi

fail() {
  echo "::error title=$file needs libraries a plain computer lacks::$1"
  exit 1
}

case "$file" in
*.exe)
  # dumpbin comes with Visual Studio's C++ tools (on GitHub's Windows
  # machines); vswhere finds it.
  vswhere="/c/Program Files (x86)/Microsoft Visual Studio/Installer/vswhere.exe"
  dumpbin="$("$vswhere" -latest -products '*' \
    -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 \
    -find 'VC/Tools/MSVC/**/bin/Hostx64/x64/dumpbin.exe' | tr -d '\r' | head -n 1)"
  [ -n "$dumpbin" ] || fail "dumpbin was not found (Visual Studio's C++ tools), so the check could not be made."
  dump="$("$dumpbin" -nologo -dependents "$(cygpath -w "$file")" | tr -d '\r')"
  # The DLL names: the indented lines ending in .dll, in the lists of
  # dependencies (also the "delay load" one) before the Summary.
  needed="$(printf '%s\n' "$dump" | sed -n '/dependencies:/,/Summary/p' |
    sed -n 's/^[[:space:]]*\([^[:space:]]*\.[dD][lL][lL]\)[[:space:]]*$/\1/p' |
    tr '[:upper:]' '[:lower:]' | sort -u)"
  [ -n "$needed" ] || fail "dumpbin listed no DLLs at all, which cannot be right; its output was: $dump"
  # Parts of every Windows 10 and 11 (in C:\Windows\System32 of a fresh
  # install). A name that is part of Windows but not here yet may be added.
  allowed=' advapi32.dll bcrypt.dll bcryptprimitives.dll cfgmgr32.dll combase.dll comctl32.dll credui.dll crypt32.dll dbghelp.dll dnsapi.dll dwmapi.dll gdi32.dll imm32.dll iphlpapi.dll kernel32.dll kernelbase.dll mswsock.dll ncrypt.dll netapi32.dll normaliz.dll ntdll.dll ole32.dll oleaut32.dll powrprof.dll propsys.dll psapi.dll rpcrt4.dll sechost.dll secur32.dll setupapi.dll shcore.dll shell32.dll shlwapi.dll user32.dll userenv.dll uxtheme.dll version.dll winhttp.dll winmm.dll wintrust.dll ws2_32.dll wtsapi32.dll '
  bad=""
  for dll in $needed; do
    case "$dll" in
    api-ms-win-crt-*) bad="$bad $dll" ;; # the C runtime as a DLL (not built in)
    api-ms-win-*) ;;                     # Windows' own API sets
    *) case "$allowed" in *" $dll "*) ;; *) bad="$bad $dll" ;; esac ;;
    esac
  done
  echo "$file needs these DLLs:" $needed
  [ -z "$bad" ] || fail "It needs$bad, which a plain Windows does not have (or which are not yet on the list of Windows' own DLLs in .github/check-libraries.sh)."
  ;;
*)
  if [ "$(uname -s 2>/dev/null || true)" = "Darwin" ]; then
    # macOS (Mach-O): only Apple system libraries and frameworks, never
    # Homebrew (/opt/homebrew, /usr/local) or build-machine paths.
    needed="$(otool -L "$file" | tail -n +2 | awk '{ print $1 }' | sort -u)"
    [ -n "$needed" ] || fail "otool listed no libraries at all, which cannot be right for this program."
    bad=""
    for lib in $needed; do
      case "$lib" in
      /usr/lib/* | /System/Library/Frameworks/* | /System/Library/PrivateFrameworks/*) ;;
      *) bad="$bad $lib" ;;
      esac
    done
    echo "$file needs these libraries:" $needed
    [ -z "$bad" ] || fail "It needs$bad, which a plain Mac does not have."
  else
    needed="$(objdump -p "$file" | awk '$1 == "NEEDED" { print $2 }' | sort -u)"
    [ -n "$needed" ] || fail "objdump listed no libraries at all, which cannot be right for this program."
    # glibc's own libraries (package libc6), libgcc_s and libstdc++.
    allowed=' ld-linux-x86-64.so.2 ld-linux-aarch64.so.1 libc.so.6 libdl.so.2 libgcc_s.so.1 libm.so.6 libpthread.so.0 libresolv.so.2 librt.so.1 libstdc++.so.6 libutil.so.1 '
    bad=""
    for lib in $needed; do
      case "$allowed" in *" $lib "*) ;; *) bad="$bad $lib" ;; esac
    done
    echo "$file needs these libraries:" $needed
    newest() { objdump -T "$file" | grep -o "$1_[0-9][0-9.]*" | sort -u -V | tail -n 1; }
    echo "Newest versions it asks for: $(newest GLIBC) $(newest GLIBCXX)"
    [ -z "$bad" ] || fail "It needs$bad, which a plain Ubuntu server may not have."
  fi
  ;;
esac
echo "Nothing outside the allowed list: it runs on a plain system."
