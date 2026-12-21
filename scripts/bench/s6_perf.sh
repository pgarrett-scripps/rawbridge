#!/usr/bin/env bash
# S6-perf: time msconvert-rs (candidate) against pwiz msconvert 3.0.26121 (oracle, docker + wine).
#
#   scripts/bench/s6_perf.sh CHUNK [REPEATS]
#
# CHUNK is one of: startup, open, vendor-small, vendor-large, combineims, filters (see cells_for below).
# Run each chunk as an exclusive ajs job (see docs/clone/PERFORMANCE.md). Results are appended as TSV rows to
# $S6_OUT/runs.tsv (default ~/.cache/msconvert-rs/s6-perf); conversion outputs are deleted after each run.
#
# Candidate: $S6_BIN (default target/release/msconvert, built with
# `cargo build --release -p rawbridge-cli --features msconvert-bin,hdf5-c-write,pwiz-zlib-bytes`), run as `msconvert in/<name> -o out <args>` from a
# staging directory whose `in` links to the input's directory, under /usr/bin/time (wall, user, sys, max RSS).
# Oracle: the parity harness's docker command (`docker run --rm --cpus N -e WINEDEBUG=-all -w / -v
# <parent>:/in:ro -v <out>:/out IMAGE sh -c 'wine msconvert "$@"' sh in/<name> -o out <args>`), with --cpus
# $S6_ORACLE_CPUS (default $AJS_CPU or 4). Measured: host wall of `docker run` (raw), wall of the `wine
# msconvert` call inside the container, container cgroup CPU (user+system, includes wineserver), peak VmHWM of
# the msconvert.exe process (polled every 0.2 s) and cgroup memory.peak (includes page cache).
set -euo pipefail

CHUNK=${1:?chunk name}
REPS=${2:-3}
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
BIN=${S6_BIN:-$ROOT/target/release/msconvert}
OUT=${S6_OUT:-$HOME/.cache/msconvert-rs/s6-perf}
PWIZ=${PWIZ:-$HOME/.cache/msconvert-rs/pwiz}
IMAGE=proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a
OCPUS=${S6_ORACLE_CPUS:-${AJS_CPU:-4}}
TSV=$OUT/runs.tsv
TV=$PWIZ/pwiz/data/vendor_readers

case "$OUT" in "$HOME"/Data*|/mnt/data*) echo "refusing to write under ~/Data" >&2; exit 2 ;; esac
mkdir -p "$OUT/work"
[ -f "$TSV" ] || printf 'chunk\tcell\tside\trep\trc\twall_s\tinner_wall_s\tuser_s\tsys_s\tpeak_rss_kb\tcg_peak_kb\tout_bytes\tjob\tstarted\n' >"$TSV"

# label | input path | args (shell words)
cells_for() {
  case "$1" in
  startup) ;;  # oracle no-op only
  open)
    for f in "pwiz-mzml-thermo-ltqvelos|$TV/Thermo/Reader_Thermo_Test.data/090701-LTQVelos-unittest-01.mzML" \
      "pwiz-mzml-bruker-pasef-6frames|$TV/Bruker/Reader_Bruker_Test.data/Hela_QC_PASEF_Slot1-first-6-frames.mzML" \
      "pwiz-mzml-waters-mse-short|$TV/Waters/Reader_Waters_Test.data/MSe_Short.mzML"; do
      echo "${f%%|*}::mzML|${f#*|}|"
      echo "${f%%|*}::mzXML|${f#*|}|--mzXML"
      echo "${f%%|*}::mgf|${f#*|}|--mgf"
    done ;;
  vendor-small)
    echo "local-thermo-velos-dda::default|$HOME/Data/Mario/ChemDigest/raw/20250520_HEK_stdNTCB_3.raw|"
    echo "pwiz-waters-mse-short::default|$TV/Waters/Reader_Waters_Test.data/MSe_Short.raw|"
    echo "pwiz-agilent-tof-dad::default|$TV/Agilent/Reader_Agilent_Test.data/TOFsulfasMS4GHzDualMode+DADSpectra+UVSignal272-NoProfile.d|" ;;
  vendor-large)
    echo "local-thermo-lumos-dia::default|$HOME/Data/Natalie/Histones/raw/argc_p_urea_dia/ArgC_P_Urea_DIA_04.raw|"
    echo "local-bruker-ht-ddapasef::default-first50k|$HOME/Data/dnoise/data/platforms/raw/AD_MS_036_A1_S5-A1_1_3812.d|--filter 'index 0-49999'" ;;
  combineims)
    echo "local-bruker-ht-ddapasef::combineIMS|$HOME/Data/dnoise/data/platforms/raw/AD_MS_036_A1_S5-A1_1_3812.d|--combineIonMobilitySpectra" ;;
  filters)
    echo "pwiz-mzml-thermo-ltqvelos::peakPicking-cwt|$TV/Thermo/Reader_Thermo_Test.data/090701-LTQVelos-unittest-01.mzML|--filter 'peakPicking cwt msLevel=1-'"
    echo "pwiz-mzml-thermo-ltqvelos::scanSumming|$TV/Thermo/Reader_Thermo_Test.data/090701-LTQVelos-unittest-01.mzML|--filter scanSumming"
    echo "pwiz-demux-overlap::demultiplex|$PWIZ/pwiz/analysis/spectrum_processing/SpectrumList_DemuxTest.data/OverlapTest.mzML|--filter demultiplex" ;;
  *) echo "unknown chunk $1" >&2; exit 2 ;;
  esac
}

row() { local IFS=$'\t'; echo "$CHUNK$IFS$*" >>"$TSV"; }
now() { date +%s.%N; }

warm() { # read the input once so every rep (both sides) starts from page cache
  if [ -d "$1" ]; then find "$1" -type f -exec cat {} + >/dev/null; else cat "$1" >/dev/null; fi
}

run_candidate() { # label input rep args...
  local label=$1 input=$2 rep=$3; shift 3
  local st=$OUT/work/cand; rm -rf "$st"; mkdir -p "$st"; ln -s "$(dirname "$input")" "$st/in"
  local started rc tf=$OUT/work/cand.time
  started=$(date -Is)
  set +e
  (cd "$st" && /usr/bin/time -f '%e %U %S %M' -o "$tf" "$BIN" "in/$(basename "$input")" -o out "$@" >/dev/null 2>"$OUT/work/cand.err")
  rc=$?
  set -e
  read -r wall usr sys rss <"$tf" || { wall=NA; usr=NA; sys=NA; rss=NA; }
  # /usr/bin/time prefixes "Command exited with non-zero status N" on failure
  if ! [[ $wall =~ ^[0-9.]+$ ]]; then read -r wall usr sys rss < <(tail -1 "$tf"); fi
  local bytes; bytes=$(du -sb "$st/out" 2>/dev/null | cut -f1 || echo 0)
  row "$label" candidate "$rep" "$rc" "$wall" "$wall" "$usr" "$sys" "$rss" NA "${bytes:-0}" "${AJS_JOB_ID:-}" "$started"
  [ "$rc" = 0 ] || { echo "candidate rc=$rc on $label:"; tail -5 "$OUT/work/cand.err"; }
  rm -rf "$st"
}

# Inside the container: poll msconvert.exe VmHWM, time the wine call, print cgroup CPU and memory.peak.
# The pattern is split ("msconvert""" ".exe") so the poller's own command line never matches.
INNER='
hwm=/tmp/hwm; echo 0 >$hwm
( while :; do for p in /proc/[0-9]*; do c=$( (tr "\0" " " <$p/cmdline) 2>/dev/null) || continue
    case "$c" in *msconvert"".exe*) v=$(awk "/VmHWM/{print \$2}" $p/status 2>/dev/null)
      [ -n "$v" ] && [ "$v" -gt "$(cat $hwm)" ] && echo $v >$hwm;; esac; done; sleep 0.2; done ) &
poll=$!
t0=$(date +%s.%N); wine msconvert "$@" >/dev/null 2>/tmp/err; rc=$?; t1=$(date +%s.%N)
kill $poll 2>/dev/null; wait $poll 2>/dev/null
tail -3 /tmp/err >&2
echo "BENCH $rc $t0 $t1 $(cat $hwm) $(cat /sys/fs/cgroup/memory.peak) $(awk "/^user_usec/{u=\$2} /^system_usec/{s=\$2} END{print u, s}" /sys/fs/cgroup/cpu.stat)"
chown -R '"$(id -u):$(id -g)"' /out 2>/dev/null
exit $rc'

run_oracle() { # label input rep args...  (input "" = no-op `wine msconvert --help`)
  local label=$1 input=$2 rep=$3; shift 3
  local od=$OUT/work/oracle; rm -rf "$od"; mkdir -p "$od"
  local argv=(docker run --rm --cpus "$OCPUS" -e WINEDEBUG=-all -w /)
  local margs
  if [ -n "$input" ]; then
    argv+=(-v "$(dirname "$input"):/in:ro"); margs=("in/$(basename "$input")" -o out "$@")
  else
    margs=(--help)
  fi
  argv+=(-v "$od:/out" "$IMAGE" sh -c "$INNER" sh "${margs[@]}")
  local started t0 t1 rc out
  started=$(date -Is)
  t0=$(now)
  set +e
  out=$("${argv[@]}" 2>"$OUT/work/oracle.err")
  rc=$?
  set -e
  t1=$(now)
  local b; b=$(grep '^BENCH ' <<<"$out" | tail -1)
  local brc bt0 bt1 hwm cgp uu su
  read -r _ brc bt0 bt1 hwm cgp uu su <<<"${b:-BENCH NA 0 0 NA NA NA NA}"
  local wall inner usr sys cgk
  wall=$(awk -v a="$t0" -v b="$t1" 'BEGIN{printf "%.3f", b-a}')
  inner=$(awk -v a="$bt0" -v b="$bt1" 'BEGIN{printf "%.3f", b-a}')
  usr=$(awk -v u="$uu" 'BEGIN{printf "%.3f", u/1e6}')
  sys=$(awk -v s="$su" 'BEGIN{printf "%.3f", s/1e6}')
  cgk=$(awk -v p="$cgp" 'BEGIN{printf "%d", p/1024}')
  local bytes; bytes=$(du -sb "$od" 2>/dev/null | cut -f1 || echo 0)
  row "$label" oracle "$rep" "$rc" "$wall" "$inner" "$usr" "$sys" "$hwm" "$cgk" "${bytes:-0}" "${AJS_JOB_ID:-}" "$started"
  [ "$rc" = 0 ] || { echo "oracle rc=$rc on $label:"; tail -5 "$OUT/work/oracle.err"; }
  rm -rf "$od"
}

echo "chunk $CHUNK reps=$REPS bin=$BIN oracle_cpus=$OCPUS job=${AJS_JOB_ID:-none} cpu=${AJS_CPU:-?}"
[ -x "$BIN" ] || { echo "candidate binary missing: $BIN" >&2; exit 2; }

# Unrecorded warm-up: the first container after a quiet period pays docker/wine cold-start costs.
run_oracle "warmup" "" 0 >/dev/null; sed -i '/\twarmup\t/d' "$TSV"

# Every chunk records the oracle no-op so each job has its own startup baseline.
for rep in $(seq "$REPS"); do run_oracle "oracle-noop::--help" "" "$rep"; done

while IFS='|' read -r label input args; do
  [ -n "$label" ] || continue
  eval "set -- $args"
  [ -e "$input" ] || { echo "missing input $input" >&2; exit 2; }
  warm "$input"
  for rep in $(seq "$REPS"); do
    run_candidate "$label" "$input" "$rep" "$@"
    run_oracle "$label" "$input" "$rep" "$@"
  done
  echo "done $label"
done < <(cells_for "$CHUNK")
rm -rf "$OUT/work"
