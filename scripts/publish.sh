#!/usr/bin/env bash
# Publish the rawbridge workspace to crates.io, one crate at a time, dependencies first.
#
# Default is a dry run: print the plan (which crates are already on crates.io, which would be
# published, where it would pause), then run `cargo publish --dry-run --workspace`, which packages
# every crate into a local overlay registry and builds each one from its .crate file. It first
# removes what an earlier dry run left behind, so it always checks the current code; do not run two
# dry runs at the same time.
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
        -h|--help) sed -n '2,27p' "$0"; exit 0 ;;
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
    rawbridge-cv rawbridge-core rawbridge-thermo rawbridge-shimadzu
    rawbridge-msdata rawbridge-bruker rawbridge-agilent rawbridge-sciex rawbridge-waters
    rawbridge-filters rawbridge-formats
    rawbridge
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

# The HTTP status of a page. No answer (000) is asked again by a new curl, which may get another of
# crates.io's addresses: one of them can be out of reach.
http_status() {
    local code try
    for try in 1 2 3 4 5 6 7 8; do
        code=$(curl -s -o /dev/null -w '%{http_code}' --max-time 15 -A "$UA" "$1") || true
        [[ $code != 000 ]] && break
        sleep 1
    done
    echo "$code"
}

# 200: this version exists. 404 on the version but 200 on the crate: an existing crate (update).
crate_status() {
    local name=$1 version=$2 code
    code=$(http_status "https://crates.io/api/v1/crates/$name/$version")
    if [[ $code == 200 ]]; then echo published; return; fi
    code=$(http_status "https://crates.io/api/v1/crates/$name")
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
    # Cargo unpacks the packaged crates into a cache under $CARGO_HOME/registry/src and reuses a
    # copy with the same name and version, whatever its content; compiled dependencies in the
    # target directory likewise. Without a version bump a dry run would then check old code and
    # could fail or pass wrongly. So remove this version's copies from the local overlay's folder
    # (its name starts with "-"; crates.io's is index.crates.io-*) and build in an empty directory.
    CARGO_CACHE=${CARGO_HOME:-$HOME/.cargo}/registry/src
    for name in "${ORDER[@]}"; do
        for old in "${CARGO_CACHE:?}"/-*/"${name:?}-${VERSION[$name]:?}"; do
            [[ -d $old ]] || continue
            echo "remove   $old (copy of an earlier dry run)"
            rm -rf -- "${old:?}"
        done
    done
    DRY_TARGET=$(jq -er .target_directory <<<"$META")/publish-dry-run
    rm -rf -- "${DRY_TARGET:?}"
    EXCLUDE=(--exclude rawbridge-msc-diff --exclude rawbridge-cli-contract --exclude rawbridge-robustness)
    echo "dry run: cargo publish --dry-run --locked --workspace ${EXCLUDE[*]}"
    CARGO_TARGET_DIR=$DRY_TARGET "$CARGO" publish --dry-run --locked --workspace "${EXCLUDE[@]}"
fi
