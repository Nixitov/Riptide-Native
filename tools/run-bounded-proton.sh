#!/usr/bin/env bash
# Contributor testing only. See PROCESS.md for the gated run.
set -euo pipefail
set +m
umask 077
ulimit -c 0

fail() { local code=$1; shift; printf 'local Proton: %s\n' "$*" >&2; exit "$code"; }
need() { command -v "$1" >/dev/null || fail 2 "missing dependency: $1"; }
sha() { local sum; sum=$(sha256sum <"$1") && printf '%s\n' "${sum%% *}"; }
win_path() { printf 'Z:%s\n' "${1//\//\\}"; }

usage() {
    cat <<'EOF'
Usage: run-bounded-proton.sh --exe PATH --cache DIR --prefix DIR [options]
  --exe PATH        Linux path to the user-supplied game_scarlett_master.exe
  --cache DIR       New directory outside the checkout for logs and the runner
  --prefix DIR      Dedicated Wine prefix outside the checkout (created if missing)
  --proton DIR      Default: $HOME/.local/share/Steam/steamapps/common/Proton - Experimental
  --lock PATH       Default: $XDG_RUNTIME_DIR/riptide/game.lock, or
                    ${XDG_STATE_HOME:-$HOME/.local/state}/riptide/game.lock
  --timeout SECONDS Positive integer; default: 120
  --real-device     Use the real host D3D12 device
  --gpu-filter NAME Set VKD3D_FILTER_DEVICE_NAME
  --headless        Use xvfb-run
  --no-sandbox      Disable Bubblewrap; hide UDisks from Wine instead
  --help            Show this help

Set CARGO_TARGET_DIR to change the build directory.
Results are local Proton, not the gated run (PROCESS.md).
EOF
}

exe='' cache='' prefix='' gpu_filter=''
proton="$HOME/.local/share/Steam/steamapps/common/Proton - Experimental"
lock="${XDG_RUNTIME_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}}/riptide/game.lock"
seconds=120 real_device=0 headless=0 sandbox=1
while (($#)); do
    case $1 in
        --exe|--cache|--prefix|--proton|--lock|--timeout|--gpu-filter)
            [[ -n ${2-} && $2 != --* ]] || fail 2 "$1 requires a value"
            case $1 in
                --exe) exe=$2 ;;
                --cache) cache=$2 ;;
                --prefix) prefix=$2 ;;
                --proton) proton=$2 ;;
                --lock) lock=$2 ;;
                --timeout) seconds=$2 ;;
                --gpu-filter) gpu_filter=$2 ;;
            esac
            shift ;;
        --real-device) real_device=1 ;;
        --headless) headless=1 ;;
        --no-sandbox) sandbox=0 ;;
        -h|--help) usage; exit 0 ;;
        *) fail 2 "unknown argument: $1 (see --help)" ;;
    esac
    shift
done
[[ -n $exe ]] || fail 2 'missing --exe (see --help)'
[[ -f $exe && -r $exe ]] || fail 2 "title executable not found or unreadable: $exe"
[[ -n $cache ]] || fail 2 'missing --cache (see --help)'
[[ -n $prefix ]] || fail 2 'missing --prefix (see --help)'
[[ $seconds =~ ^[1-9][0-9]*$ ]] || fail 2 '--timeout must be a positive integer'
for cmd in cargo sha256sum realpath timeout setsid pgrep; do need "$cmd"; done
if ((headless)); then
    need xvfb-run
    need Xvfb
    need xauth
fi
if ((sandbox)); then
    command -v bwrap >/dev/null || fail 2 'missing dependency: bwrap (or use --no-sandbox)'
fi

repo=$(realpath -- "$(dirname -- "${BASH_SOURCE[0]}")/..")
exe=$(realpath -- "$exe")
title_dir=$(dirname -- "$exe")
cache=$(realpath -m -- "$cache")
prefix=$(realpath -m -- "$prefix")
proton=$(realpath -m -- "$proton")
lock="$(realpath -m -- "$(dirname -- "$lock")")/$(basename -- "$lock")"
[[ $cache != "$repo" && $cache != "$repo/"* ]] || fail 8 'cache inside repo: refusing to write derived data there'
[[ $prefix != "$repo" && $prefix != "$repo/"* ]] || fail 2 'prefix must be outside the checkout'
[[ $lock != "$repo/"* && $lock != "$cache/"* ]] || fail 2 'lock must be outside the checkout and cache'
[[ $cache != "$prefix" && $cache != "$prefix/"* && $prefix != "$cache/"* ]] ||
    fail 2 'cache and prefix must be separate directories'
[[ ! -e $cache ]] || fail 2 "cache already exists; use a new directory: $cache"
wine=$proton/files/bin/wine
export WINESERVER=$proton/files/bin/wineserver
for bin in "$wine" "$WINESERVER"; do
    [[ -f $bin && -x $bin ]] || fail 2 "missing Proton executable: $bin"
done

no_title() {
    local names rc
    # Match process names only. Linux truncates the title name to 15 characters.
    if names=$(pgrep -a 'game_scarlett_m|^run\.exe$|^runner\.exe$'); then
        fail 5 "title or runner already active: $names"
    else
        rc=$?
        [[ $rc == 1 ]] || fail 5 "process check failed (pgrep exit $rc)"
    fi
}

no_title
printf 'local Proton: not the gated run (PROCESS.md)\n'
target=x86_64-pc-windows-gnu
target_dir=$(realpath -m -- "${CARGO_TARGET_DIR:-${CARGO_BUILD_TARGET_DIR:-$repo/target}}")
(
    cd "$repo"
    cargo build --release -p riptide-loader --example run --target "$target" --target-dir "$target_dir" --locked
) || fail 6 'release runner build failed'
runner=$target_dir/$target/release/examples/run.exe
[[ -f $runner ]] || fail 6 "runner missing after build: $runner"
built=$(sha "$runner") || fail 7 'cannot hash built runner'
[[ $(sha "$runner") == "$built" ]] || fail 7 'runner hash changed before lock'
printf 'local Proton: runner sha256=%s\n' "$built"

lock_fd='' job='' launched=0
stop_job() {
    if [[ -n $job ]]; then
        kill -KILL -- "-$job" 2>/dev/null || kill -KILL "$job" 2>/dev/null || :
        wait "$job" 2>/dev/null || :
        job=
        # Without a PID namespace, the Wine server can leave the process group.
        if ((!sandbox)); then timeout 5 "$WINESERVER" -k9 || :; fi
    fi
}
# The EXIT trap calls this function.
# shellcheck disable=SC2329
cleanup() {
    stop_job
    if ((launched)); then
        # ExitProcess may skip the runner's normal mount cleanup.
        local g=$prefix/dosdevices/g: t=$prefix/dosdevices/t:
        if [[ $(readlink -- "$g") == "$title_dir" ]]; then rm -f -- "$g" || :; fi
        if [[ $(readlink -- "$t") == "$cache/temp" ]]; then rm -f -- "$t" || :; fi
    fi
    if [[ -n $lock_fd ]]; then
        if [[ $lock -ef /proc/$$/fd/$lock_fd ]]; then rm -f -- "$lock" || :; fi
        exec {lock_fd}>&-
    fi
}
trap cleanup EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

mkdir -p -- "$(dirname -- "$lock")"
[[ ! -e $lock && ! -L $lock ]] || fail 5 "lock held: $lock"
set -C
{ exec {lock_fd}>"$lock"; } 2>/dev/null || fail 5 "cannot take lock: $lock"
set +C
printf '%s\n' "$$" >&"$lock_fd"
no_title

free_drives() {
    local link
    for link in g: t: g:: t::; do
        [[ ! -e $WINEPREFIX/dosdevices/$link && ! -L $WINEPREFIX/dosdevices/$link ]] ||
            fail 2 "Wine already uses $link; use a dedicated prefix with G: and T: free"
    done
}

export WINEPREFIX=$prefix
free_drives
mkdir -p -- "$(dirname -- "$cache")" "$prefix"
mkdir -- "$cache" || fail 2 "cannot create new cache: $cache"
cp -- "$runner" "$cache/runner.exe"
printf '%s\n' "$built" >"$cache/runner-sha256.txt"
if [[ -f ${runner%.exe}.pdb ]]; then
    cp -- "${runner%.exe}.pdb" "$cache/runner.pdb"
    sha "$cache/runner.pdb" >"$cache/runner-pdb-sha256.txt"
fi

export TMPDIR=$cache/tmp VKD3D_SHADER_CACHE_PATH=$cache/vkd3d-cache
mkdir -p -- "$TMPDIR" "$VKD3D_SHADER_CACHE_PATH" "$cache/temp"
export NO_COLOR=1 WINEDEBUG=${WINEDEBUG:--all} VKD3D_DEBUG=${VKD3D_DEBUG:-info}
export WINEDLLPATH=$proton/files/lib/vkd3d:$proton/files/lib/wine
export WINEDLLOVERRIDES='d3d11=n;d3d10core=n;d3d9=n;dxgi=n;d3d12=n;d3d12core=n'
# The title needs a contiguous XMemVirtualAlloc placeholder below 4 GiB.
# Wine grows heaps bottom-up by default. Put those reserves at high addresses.
export WINE_HEAP_TOP_DOWN=1
unset RIPTIDE_D3D12_REAL VKD3D_FILTER_DEVICE_NAME
if ((real_device)); then export RIPTIDE_D3D12_REAL=1; fi
if [[ -n $gpu_filter ]]; then export VKD3D_FILTER_DEVICE_NAME=$gpu_filter; fi

# The child Bash calls this function after Wine and Xvfb are isolated.
# shellcheck disable=SC2329
wine_launch() {
    local wine=$1 lib=$2 title_dir=$3 cache=$4 runner=$5 expected=$6 file rc=0
    shift 6
    if [[ ! -f $WINEPREFIX/system.reg ]]; then
        "$wine" wineboot --init || fail 2 'wineboot failed'
        # Direct Wine startup does not install Proton's native graphics DLLs.
        cp --remove-destination -- "$lib"/vkd3d-proton/x86_64-windows/d3d12{,core}.dll \
            "$lib"/dxvk/x86_64-windows/{dxgi,d3d11,d3d10core,d3d9}.dll \
            "$WINEPREFIX/drive_c/windows/system32/" || fail 2 'cannot install Proton graphics DLLs'
    fi
    "$WINESERVER" -p
    "$wine" cmd /c exit || fail 2 'Wine startup failed'
    [[ $WINEPREFIX/dosdevices/z: -ef / ]] || fail 2 'the prefix must map Z: to /'
    free_drives
    # Add Unix lookup paths after mountmgr starts. The runner still defines
    # the NT DOS devices and checks that the paths are readable.
    ln -sT -- "$title_dir" "$WINEPREFIX/dosdevices/g:"
    ln -sT -- "$cache/temp" "$WINEPREFIX/dosdevices/t:"
    for file in "$runner" "$cache/runner.exe"; do
        [[ $(sha "$file") == "$expected" ]] || fail 7 "hash mismatch at launch: $file"
    done
    "$wine" "$cache/runner.exe" "$@" || rc=$?
    printf '%s\n' "$rc" >"$cache/runner-exit.txt"
    return "$rc"
}

launch=()
if ((sandbox)); then
    # Hide host block devices: Wine can otherwise claim G: or T: before the
    # loader can define them. Keep the GPU nodes and isolate Wine's children.
    chmod 1777 -- "$TMPDIR"
    launch=(bwrap --ro-bind / / --dev /dev --unshare-pid --proc /proc --die-with-parent
        --dev-bind-try /dev/dri /dev/dri --dev-bind-try /dev/ntsync /dev/ntsync
        --dev-bind-try /dev/nvidia-caps /dev/nvidia-caps)
    for node in /dev/nvidia[0-9]* /dev/nvidiactl /dev/nvidia-modeset /dev/nvidia-uvm*; do
        if [[ -c $node ]]; then launch+=(--dev-bind "$node" "$node"); fi
    done
    if [[ $title_dir == /tmp || $exe == /tmp/* || $cache == /tmp/* ||
          $prefix == /tmp/* || $proton == /tmp/* || $runner == /tmp/* ]]; then
        # Do not hide caller inputs, or the cache itself, under the private /tmp.
        launch+=(--bind /tmp /tmp)
    else
        launch+=(--bind "$TMPDIR" /tmp)
        if ((headless)); then
            mkdir -m 1777 -- "$TMPDIR/.X11-unix"
        elif [[ -d /tmp/.X11-unix ]]; then
            launch+=(--ro-bind /tmp/.X11-unix /tmp/.X11-unix)
        fi
    fi
    launch+=(--bind "$prefix" "$prefix" --bind "$cache" "$cache")
else
    # Wine's mount manager uses the system bus to find UDisks block devices.
    export DBUS_SYSTEM_BUS_ADDRESS=unix:path=$cache/no-system-bus
    if "$WINESERVER" -k0; then fail 5 'the prefix already has a running Wine server'; fi
fi
if ((headless)); then
    launch+=(xvfb-run -a -e "$cache/xvfb.log" -s '-screen 0 1920x1080x24 -extension GLX -nolisten tcp')
fi
launch+=(bash -euo pipefail -c "$(declare -f fail free_drives sha wine_launch); wine_launch \"\$@\"" bash
    "$wine" "$proton/files/lib/wine" "$title_dir" "$cache" "$runner" "$built"
    --exe "$(win_path "$exe")" --cache "$(win_path "$cache")" --runner-hash "$built")

cd "$cache"
printf 'local Proton: real-device=%s cache=%s\n' "$real_device" "$cache"
launched=1
setsid timeout --foreground --verbose --signal=KILL "${seconds}s" "${launch[@]}" >stdout.log 2>stderr.log &
job=$!
rc=0
wait "$job" || rc=$?
stop_job
timed_out=false
if grep -aq '^timeout: sending signal KILL' stderr.log; then timed_out=true; fi
# Some xvfb-run implementations return the X server's cleanup error instead
# of the command's exit code. Keep the Wine code unless the deadline fired.
if [[ $timed_out == false && -s runner-exit.txt ]]; then
    runner_rc=$(<runner-exit.txt)
    if [[ $runner_rc != "$rc" ]]; then
        printf 'local Proton: wrapper exit=%s; see stderr.log and xvfb.log\n' "$rc" >&2
    fi
    rc=$runner_rc
fi
printf 'local Proton: timeout=%s exit=%s\n' "$timed_out" "$rc" | tee status.txt
printf '%s\n' '--- MISSING-* and BREAKPOINT in order ---'
grep -aiE '^local Proton:|MISSING-|RESOURCE-|DESC-|D3D12-|EXCEPTION|BEHAVIOR|TRACE|BREAKPOINT|TITLE-PATH' stderr.log ||
    [[ $? == 1 ]]
printf '%s\n' '--- ENTRY FAULT ---'
grep -ai 'ENTRY FAULT' stderr.log || [[ $? == 1 ]]
printf '%s\n' '--- loader-report.txt ---'
if [[ -f loader-report.txt ]]; then cat loader-report.txt; fi
exit "$rc"
