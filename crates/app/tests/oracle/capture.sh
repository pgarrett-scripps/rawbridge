#!/usr/bin/env bash
# Captures msconvert 3.0.26121 (oracle) console behaviour for every case in cases.txt.
# Host usage (run through ajs):
#   ajs submit --cpu 1 --mem 2G -t 20m -T "msc-cli oracle capture" -d "..." -- \
#     crates/cli-msconvert/tests/oracle/capture.sh ~/.cache/msconvert-rs/cli-scratch/result
# then copy <name>.{stdout,stderr,code} (and non-empty .files/.cvparam) into captured/.
# CASES=<file> selects another case table in this directory (default cases.txt);
# HASH_OUTPUTS=1 also writes <name>.md5 of each output without argv-dependent lines.
# Each case runs as: cd /tmp/work (a writable copy of inputs/) && wine msconvert <argv...>
# and writes <name>.stdout, <name>.stderr, <name>.code (exit status) into <result-dir>.
set -euo pipefail
IMAGE=proteowizard/pwiz-skyline-i-agree-to-the-vendor-licenses:3.0.26121-ed8dc8a
HERE=$(cd "$(dirname "$0")" && pwd)
RESULT=$(mkdir -p "$1" && cd "$1" && pwd)
if [[ "${INSIDE:-}" != 1 ]]; then
  exec docker run --rm --cpus 1 -e WINEDEBUG=-all -e INSIDE=1 -e CASES="${CASES:-cases.txt}" -e HASH_OUTPUTS="${HASH_OUTPUTS:-}" \
    -v "$HERE":/oracle:ro -v "$HERE/inputs":/in:ro -v "$RESULT":/result \
    --entrypoint bash "$IMAGE" /oracle/capture.sh /result
fi
cp -r /in /tmp/work
cd /tmp/work
find . | sort > /tmp/baseline
while IFS= read -r line; do
  [[ -z "$line" || "$line" == \#* ]] && continue
  IFS='|' read -r -a parts <<< "$line"
  name=${parts[0]}
  args=("${parts[@]:1}")
  set +e
  wine msconvert "${args[@]}" > "/result/$name.stdout" 2> "/result/$name.stderr" < /dev/null
  echo $? > "/result/$name.code"
  set -e
  for d in /tmp/out*; do
    [[ -d "$d" ]] || continue
    (cd "$d" && find . -type f | sort) > "/result/$name.files"
    if [[ "${HASH_OUTPUTS:-}" == 1 ]]; then
      # MD5 of each output without the MS:1001885 line (it repeats argv) or index offsets
      (cd "$d" && for f in $(find . -type f | sort); do
         printf '%s  %s\n' "$(grep -v -e MS:1001885 -e '<offset' -e '<indexListOffset' -e '<fileChecksum' "$f" | md5sum | cut -d' ' -f1)" "$f"
       done) > "/result/$name.md5"
    fi
    if [[ "$name" == tiny_cmdline_param ]]; then
      grep -h 'MS:1001885' "$d"/* > "/result/$name.cvparam" || true
    fi
    rm -rf "$d"
  done
  # files or directories msconvert left in the working directory (then removed)
  find . | sort | comm -13 /tmp/baseline - > "/result/$name.cwdfiles"
  comm -13 /tmp/baseline <(find . | sort) | sort -r | while IFS= read -r f; do rm -rf "$f"; done
done < "/oracle/${CASES:-cases.txt}"
