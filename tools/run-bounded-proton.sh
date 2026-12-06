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
  --selftest        Run the offline pack- and dump-location self-test
  --help            Show this help

Set CARGO_TARGET_DIR to change the build directory.
Results are local Proton, not the gated run (PROCESS.md).
EOF
}

exe='' cache='' prefix='' gpu_filter=''
proton="$HOME/.local/share/Steam/steamapps/common/Proton - Experimental"
lock="${XDG_RUNTIME_DIR:-${XDG_STATE_HOME:-$HOME/.local/state}}/riptide/game.lock"
seconds=120 real_device=0 headless=0 sandbox=1 selftest=0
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
        --selftest) selftest=1 ;;
        -h|--help) usage; exit 0 ;;
        *) fail 2 "unknown argument: $1 (see --help)" ;;
    esac
    shift
done

need realpath
repo=$(realpath -- "$(dirname -- "${BASH_SOURCE[0]}")/..")

# The native pack holds game-derived shaders. Refuse a path inside the checkout
# before the lock. Accept the Linux path a caller sees, a repo-relative path,
# and the Z: form the Wine runner sees for the same file.
guard_pack_path() {
    local pack=${RIPTIDE_NATIVE_PACK-}
    [[ -n $pack ]] || return 0
    # A non-Z: Windows drive maps into the dedicated prefix, and a UNC path
    # names a network share; both are outside the checkout. Preserve them.
    if [[ $pack == [A-Za-z]:* && $pack != [Zz]:* ]] || [[ ${pack:0:2} == '\\' ]]; then
        export RIPTIDE_NATIVE_PACK
        return 0
    fi
    pack=${pack//\\//}
    if [[ $pack == [Zz]:* ]]; then
        pack=${pack:2}
        pack=${pack#/}
        pack=/$pack
    fi
    [[ $pack == /* ]] || pack=$repo/$pack
    pack=$(realpath -m -- "$pack")
    [[ $pack != "$repo" && $pack != "$repo/"* ]] ||
        fail 8 'RIPTIDE_NATIVE_PACK inside repo: choose a path outside the checkout; packs are game-derived'
    # The runner starts from $cache, so pass the resolved Z: path instead of
    # letting the loader resolve the caller's relative path against that cwd.
    RIPTIDE_NATIVE_PACK=$(win_path "$pack")
    export RIPTIDE_NATIVE_PACK
}

# Dumped shader containers are game-derived. Refuse a path inside the checkout
# before the lock, while leaving an outside path or unset variable unchanged.
guard_shader_dump_path() {
    local dump=${RIPTIDE_SHADER_DUMP-}
    [[ -n $dump ]] || return 0
    if [[ $dump == [A-Za-z]:* && $dump != [Zz]:* ]] || [[ ${dump:0:2} == '\\' ]]; then
        return 0
    fi
    dump=${dump//\\//}
    if [[ $dump == [Zz]:* ]]; then
        dump=${dump:2}
        dump=${dump#/}
        dump=/$dump
    fi
    [[ $dump == /* ]] || dump=$repo/$dump
    dump=$(realpath -m -- "$dump")
    [[ $dump != "$repo" && $dump != "$repo/"* ]] ||
        fail 8 'RIPTIDE_SHADER_DUMP inside repo: choose a path outside the checkout; dumped containers are game-derived'
}

# shellcheck disable=SC2329
pack_selftest() {
    local tmp out lock rc outside prefix_sibling zwindows
    tmp=$(mktemp -d)
    selftest_tmp=$tmp
    trap 'rm -rf -- "$selftest_tmp"' EXIT
    out=$tmp/output
    lock=$tmp/game.lock
    outside=$tmp/pack.hsh
    prefix_sibling=$repo-outside/pack.hsh
    zwindows="Z:\\${repo#/}"
    zwindows=${zwindows//\//\\}

    selftest_fail() {
        printf 'selftest: %s\n' "$*" >&2
        exit 1
    }

    run_guard() {
        (
            if [[ -n ${1+x} ]]; then
                RIPTIDE_NATIVE_PACK=$1
            else
                unset RIPTIDE_NATIVE_PACK
            fi
            : >"$tmp/pack-after"
            guard_pack_path || exit $?
            printf '%s\n' "${RIPTIDE_NATIVE_PACK-}" >"$tmp/pack-after"
            : >"$lock"
        ) >"$out" 2>&1
    }

    expect_refused() {
        local path=$1 label=$2
        if run_guard "$path"; then
            selftest_fail "$label: expected exit 8, got 0: $(<"$out")"
        else
            rc=$?
        fi
        [[ $rc == 8 ]] || selftest_fail "$label: expected exit 8, got $rc: $(<"$out")"
        grep -q 'RIPTIDE_NATIVE_PACK inside repo' "$out" ||
            selftest_fail "$label: refusal did not name RIPTIDE_NATIVE_PACK: $(<"$out")"
        [[ ! -e $lock ]] || selftest_fail "$label: refusal took the lock"
        rm -f -- "$lock"
    }

    expect_accepted() {
        local path=$1 label=$2 expected
        rc=0
        run_guard "$path" || rc=$?
        [[ $rc == 0 ]] || selftest_fail "$label: expected acceptance, got exit $rc: $(<"$out")"
        [[ -e $lock ]] || selftest_fail "$label: accepted path did not reach the lock"
        expected=$(win_path "$(realpath -m -- "$path")")
        [[ $(<"$tmp/pack-after") == "$expected" ]] ||
            selftest_fail "$label: launch pack is not the resolved absolute path: $(<"$tmp/pack-after") != $expected"
        rm -f -- "$lock"
    }

    expect_accepted_preserved() {
        local path=$1 label=$2
        rc=0
        run_guard "$path" || rc=$?
        [[ $rc == 0 ]] || selftest_fail "$label: expected acceptance, got exit $rc: $(<"$out")"
        [[ -e $lock ]] || selftest_fail "$label: accepted path did not reach the lock"
        [[ $(<"$tmp/pack-after") == "$path" ]] ||
            selftest_fail "$label: Windows path was rewritten: $(<"$tmp/pack-after") != $path"
        rm -f -- "$lock"
    }

    expect_accepted_missing() {
        local label=$1
        rc=0
        run_guard || rc=$?
        [[ $rc == 0 ]] || selftest_fail "$label: expected acceptance, got exit $rc: $(<"$out")"
        [[ -e $lock ]] || selftest_fail "$label: missing pack did not reach the lock"
        [[ -z $(<"$tmp/pack-after") ]] || selftest_fail "$label: missing pack became $(<"$tmp/pack-after")"
        rm -f -- "$lock"
    }

    expect_refused "$repo/target/selftest-pack.hsh" 'absolute in-repo pack'
    expect_refused 'target/selftest-pack.hsh' 'relative in-repo pack'
    expect_refused "$repo" 'repository root as pack'
    expect_refused "$zwindows" 'Z: in-repo pack'
    expect_accepted "$outside" 'outside pack'
    expect_accepted "$prefix_sibling" 'sibling with the repository prefix'
    expect_accepted_preserved 'C:\packs\outside.hsh' 'non-Z drive pack'
    expect_accepted_preserved '\\server\share\pack.hsh' 'UNC pack'
    expect_accepted_missing 'missing pack'

    run_dump_guard() {
        (
            if [[ -n ${1+x} ]]; then
                RIPTIDE_SHADER_DUMP=$1
            else
                unset RIPTIDE_SHADER_DUMP
            fi
            : >"$tmp/dump-after"
            guard_shader_dump_path || exit $?
            if [[ -n ${RIPTIDE_SHADER_DUMP+x} ]]; then
                printf 'SET:%s\n' "$RIPTIDE_SHADER_DUMP" >"$tmp/dump-after"
            else
                printf 'UNSET\n' >"$tmp/dump-after"
            fi
            : >"$lock"
        ) >"$out" 2>&1
    }

    expect_dump_refused() {
        local path=$1 label=$2
        if run_dump_guard "$path"; then
            selftest_fail "$label: expected exit 8, got 0: $(<"$out")"
        else
            rc=$?
        fi
        [[ $rc == 8 ]] || selftest_fail "$label: expected exit 8, got $rc: $(<"$out")"
        grep -q 'RIPTIDE_SHADER_DUMP inside repo' "$out" ||
            selftest_fail "$label: refusal did not name RIPTIDE_SHADER_DUMP: $(<"$out")"
        [[ ! -e $lock ]] || selftest_fail "$label: refusal took the lock"
        rm -f -- "$lock"
    }

    expect_dump_accepted() {
        local path=$1 label=$2
        rc=0
        run_dump_guard "$path" || rc=$?
        [[ $rc == 0 ]] || selftest_fail "$label: expected acceptance, got exit $rc: $(<"$out")"
        [[ -e $lock ]] || selftest_fail "$label: accepted path did not reach the lock"
        [[ $(<"$tmp/dump-after") == "SET:$path" ]] ||
            selftest_fail "$label: dump path was changed: $(<"$tmp/dump-after") != SET:$path"
        rm -f -- "$lock"
    }

    expect_dump_unset() {
        local label=$1
        rc=0
        run_dump_guard || rc=$?
        [[ $rc == 0 ]] || selftest_fail "$label: expected acceptance, got exit $rc: $(<"$out")"
        [[ -e $lock ]] || selftest_fail "$label: unset dump did not reach the lock"
        [[ $(<"$tmp/dump-after") == 'UNSET' ]] ||
            selftest_fail "$label: unset dump became $(<"$tmp/dump-after")"
        rm -f -- "$lock"
    }

    expect_dump_refused "$repo/target/selftest-dump" 'absolute in-repo dump'
    expect_dump_refused 'target/selftest-dump' 'relative in-repo dump'
    expect_dump_refused "$repo" 'repository root as dump'
    expect_dump_refused "$zwindows" 'Z: in-repo dump'
    expect_dump_accepted "$tmp/dump" 'outside dump'
    expect_dump_accepted "$repo-outside/dump" 'sibling dump with repository prefix'
    expect_dump_accepted 'C:\dumps\outside' 'non-Z drive dump'
    expect_dump_accepted '\\server\share\dump' 'UNC dump'
    expect_dump_unset 'unset dump'
    printf 'PASS run-bounded-proton self-test\n'
}

if ((selftest)); then
    for cmd in mktemp grep rm; do need "$cmd"; done
    pack_selftest
    exit 0
fi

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

exe=$(realpath -- "$exe")
title_dir=$(dirname -- "$exe")
cache=$(realpath -m -- "$cache")
prefix=$(realpath -m -- "$prefix")
proton=$(realpath -m -- "$proton")
lock="$(realpath -m -- "$(dirname -- "$lock")")/$(basename -- "$lock")"
[[ $cache != "$repo" && $cache != "$repo/"* ]] || fail 8 'cache inside repo: refusing to write derived data there'
[[ $prefix != "$repo" && $prefix != "$repo/"* ]] || fail 2 'prefix must be outside the checkout'
guard_pack_path
guard_shader_dump_path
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
