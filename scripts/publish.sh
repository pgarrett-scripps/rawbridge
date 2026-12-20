#!/usr/bin/env bash
# Publish the rawbridge workspace to crates.io, one crate at a time, dependencies first.
#
# Default is a dry run: print the plan (which crates are already on crates.io, which would be
# published, where it would pause), then run `cargo publish --dry-run --workspace`, which packages
# every crate into a local overlay registry and builds each one from its .crate file.
#
# A real publish needs BOTH the --for-real flag and RAWBRIDGE_PUBLISH_CONFIRM=yes.
#   RAWBRIDGE_PUBLISH_CONFIRM=yes scripts/publish.sh --for-real
#
# Resumable: a crate whose version is already on crates.io is skipped, so re-running after a
# failure or an interruption continues where it stopped. It stops at the first failure.
#
# Rate limit: crates.io's rate limiter defaults (rust-lang/crates.io src/rate_limiter.rs, read
# 2026-12-19) allow a burst of 5 new crates, then one new crate per 10 minutes; new versions of
# existing crates burst 30, then one per minute. Production can override these, so both numbers
# are options. Only crates new to crates.io count towards the burst.
#
# Options:
#   --for-real          publish (also needs RAWBRIDGE_PUBLISH_CONFIRM=yes)
#   --plan-only         dry run: print the plan, skip the cargo dry run
#   --burst N           new crates to publish before pacing starts (default 5; lower it when
#                       resuming within the same hour)
#   --delay SECONDS     pause between new crates after the burst (default 600)
#   --from NAME         start at this crate in the order (earlier ones must be on crates.io)
set -euo pipefail

cd "$(dirname "$0")/.."

CARGO=${CARGO:-cargo}
UA="rawbridge-publish-script (https://github.com/pgarrett-scripps/rawbridge)"
FOR_REAL=0
PLAN_ONLY=0
BURST=5
DELAY=600
FROM=""

while [[ $# -gt 0 ]]; do
    case "$1" in
        --for-real) FOR_REAL=1 ;;
        --plan-only) PLAN_ONLY=1 ;;
        --burst) BURST=$2; shift ;;
        --delay) DELAY=$2; shift ;;
        --from) FROM=$2; shift ;;
        -h|--help) sed -n '2,26p' "$0"; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
    shift
done

if [[ $FOR_REAL -eq 1 && "${RAWBRIDGE_PUBLISH_CONFIRM:-}" != "yes" ]]; then
    echo "--for-real also needs RAWBRIDGE_PUBLISH_CONFIRM=yes in the environment" >&2
    exit 2
fi

# Dependency order (docs/rawbridge/PUBLISH.md). Each crate's normal dependencies come earlier.
ORDER=(
    rawbridge-msc-cv rawbridge-msc-numcodec rawbridge-core rawbridge-bruker-tdf rawbridge-shimadzu
    rawbridge-thermo
    rawbridge-msc-model rawbridge-agilent rawbridge-bruker-baf rawbridge-sciex rawbridge-waters
    rawbridge-msc-io rawbridge-msc-filters rawbridge-bruker
    rawbridge-msc-cli rawbridge-msc-mzml rawbridge-msc-mgf rawbridge-msc-text rawbridge-msc-mzpeak
    rawbridge-msc-reader-thermo rawbridge-msc-reader-bruker rawbridge-msc-reader-bruker-baf
    rawbridge-msc-reader-waters rawbridge-msc-reader-sciex rawbridge-msc-reader-agilent
    rawbridge-msc-reader-shimadzu
    rawbridge-msc-convert rawbridge-msc-ms12 rawbridge-msc-mzxml rawbridge-msc-hdf5fmt
    rawbridge-msc-report rawbridge
    rawbridge-cli
)

# Check the order against the workspace: every publishable member listed once, and every
# workspace dependency of a crate listed before it.
META=$("$CARGO" metadata --format-version 1 --no-deps --locked)
mapfile -t PUBLISHABLE < <(jq -r '.packages[] | select(.publish != []) | .name' <<<"$META" | sort)
mapfile -t LISTED < <(printf '%s\n' "${ORDER[@]}" | sort)
if [[ "${PUBLISHABLE[*]}" != "${LISTED[*]}" ]]; then
    echo "ORDER does not match the publishable workspace members:" >&2
    diff <(printf '%s\n' "${PUBLISHABLE[@]}") <(printf '%s\n' "${LISTED[@]}") >&2 || true
    exit 1
fi
declare -A POS VERSION
for i in "${!ORDER[@]}"; do POS[${ORDER[$i]}]=$i; done
for name in "${ORDER[@]}"; do
    VERSION[$name]=$(jq -r --arg n "$name" '.packages[] | select(.name == $n) | .version' <<<"$META")
    while read -r dep; do
        [[ -z "$dep" || -z "${POS[$dep]+x}" ]] && continue
        if (( POS[$dep] >= POS[$name] )); then
            echo "order error: $name depends on $dep, which comes later" >&2
            exit 1
        fi
    done < <(jq -r --arg n "$name" '.packages[] | select(.name == $n) | .dependencies[]
                | select(.kind == null and .path != null) | .name' <<<"$META")
done

# 200: this version exists. 404 on the version but 200 on the crate: an existing crate (update).
crate_status() {
    local name=$1 version=$2 code
    code=$(curl -s -o /dev/null -w '%{http_code}' -A "$UA" "https://crates.io/api/v1/crates/$name/$version")
    if [[ $code == 200 ]]; then echo published; return; fi
    code=$(curl -s -o /dev/null -w '%{http_code}' -A "$UA" "https://crates.io/api/v1/crates/$name")
    case $code in
        200) echo update ;;
        404) echo new ;;
        *) echo "crates.io returned HTTP $code for $name" >&2; return 1 ;;
    esac
}

started=0
[[ -z $FROM ]] && started=1
new_count=0
for name in "${ORDER[@]}"; do
    if [[ $started -eq 0 ]]; then
        if [[ $name != "$FROM" ]]; then continue; fi
        started=1
    fi
    version=${VERSION[$name]}
    status=$(crate_status "$name" "$version")
    if [[ $status == published ]]; then
        echo "skip     $name $version (already on crates.io)"
        continue
    fi
    if [[ $status == new ]]; then
        if (( new_count >= BURST )); then
            echo "wait     ${DELAY}s before new crate $name (rate limit)"
            [[ $FOR_REAL -eq 1 ]] && sleep "$DELAY"
        fi
        new_count=$((new_count + 1))
    fi
    if [[ $FOR_REAL -eq 1 ]]; then
        echo "publish  $name $version ($status)"
        if ! "$CARGO" publish --locked -p "$name"; then
            echo "FAILED   $name $version; fix it and re-run (published crates are skipped)" >&2
            exit 1
        fi
    else
        echo "would    publish $name $version ($status)"
    fi
done

if [[ $FOR_REAL -eq 0 && $PLAN_ONLY -eq 0 ]]; then
    echo "dry run: cargo publish --dry-run --locked --workspace --exclude rawbridge-msc-diff"
    "$CARGO" publish --dry-run --locked --workspace --exclude rawbridge-msc-diff
fi
