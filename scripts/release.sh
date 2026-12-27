#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
RELEASE_GRAPH_ARTIFACT="${RELEASE_GRAPH_ARTIFACT:-${ROOT_DIR}/policy/release-graph.toml}"
RELEASE_CRATE_FILE="${RELEASE_CRATE_FILE:-${SCRIPT_DIR}/release-crates.txt}"
RELEASE_SURFACE_MODE="${RELEASE_SURFACE_MODE:-fixed}"
STRICT_PUBLISH_SURFACE="${STRICT_PUBLISH_SURFACE:-0}"
PACKAGE_BOUNDARY_RELEASE_GATE="${PACKAGE_BOUNDARY_RELEASE_GATE:-1}"

usage() {
  echo "Usage: $0 <version>" >&2
  echo "       $0 --dry-run [version]" >&2
  exit 1
}

# Reject anything unrecognized. A misplaced or misspelled --dry-run must never
# fall through to a live release.
DRY_RUN=false
release_version=""
for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY_RUN=true ;;
    -*)
      echo "Error: unknown option '${arg}'." >&2
      usage
      ;;
    *)
      if [[ -n "$release_version" || -z "$arg" ]]; then
        echo "Error: unexpected argument '${arg}'." >&2
        usage
      fi
      release_version="$arg"
      ;;
  esac
done
cd "$ROOT_DIR"

if [[ -z "$release_version" ]] && $DRY_RUN; then
  release_version="$(cargo metadata --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "adze") | .version')"
fi
if [[ -z "$release_version" ]]; then
  usage
fi

release_version="${release_version#v}"
if [[ -z "$release_version" ]]; then
  echo "Invalid release version." >&2
  exit 1
fi
tag="v${release_version}"
msg="Release ${tag}: Algorithmically correct GLR parser"

surface="$(RELEASE_SURFACE_MODE="$RELEASE_SURFACE_MODE" \
  RELEASE_CRATE_FILE="$RELEASE_CRATE_FILE" "${SCRIPT_DIR}/release-surface.sh")"
mapfile -t CRATES_TO_PUBLISH <<<"$surface"
if [[ -z "$surface" ]]; then
  echo "Error: release crate list is empty." >&2
  exit 1
fi

# The tag must name the version that is actually uploaded.
versions="$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | "\(.name) \(.version)"')"
versions="${versions//$'\r'/}"
for crate in "${CRATES_TO_PUBLISH[@]}"; do
  actual="$(awk -v crate="$crate" '$1 == crate { print $2 }' <<<"$versions")"
  if [[ "$actual" != "$release_version" ]]; then
    echo "Error: ${crate} is at version '${actual}', not ${release_version}." >&2
    exit 1
  fi
done

# docs/reference/PUBLISH_CHECKLIST.md: publish only from public adze.
if ! $DRY_RUN; then
  public='^(https://([^@/]+@)?github\.com/|(ssh://)?git@github\.com[:/])effortlessmetrics/adze(\.git)?/?$'
  # The tag is pushed to the push URLs, which can differ from the fetch URL.
  destinations="$(git remote get-url --all origin && git remote get-url --push --all origin)"
  while IFS= read -r destination; do
    if [[ ! "${destination,,}" =~ $public ]]; then
      echo "Error: publish from EffortlessMetrics/adze, not ${destination}." >&2
      exit 1
    fi
  done <<<"$destinations"
  # Assign first. A failure inside the test would read as a clean checkout.
  changes="$(git status --porcelain)" || {
    echo "Error: could not read the state of the checkout." >&2
    exit 1
  }
  if [[ -n "$changes" ]]; then
    echo "Error: the checkout has uncommitted changes." >&2
    exit 1
  fi
fi

echo "=== Release helper ==="
echo "Tag: ${tag}"
echo "Dry run: ${DRY_RUN}"
echo "Release surface mode: ${RELEASE_SURFACE_MODE}"
echo "Release graph artifact: ${RELEASE_GRAPH_ARTIFACT}"
echo "Derived crate list: ${RELEASE_CRATE_FILE}"
echo "Strict publish surface: ${STRICT_PUBLISH_SURFACE}"
echo "Package-boundary release gate: ${PACKAGE_BOUNDARY_RELEASE_GATE}"
echo

# Run release surface validation before publishing
RELEASE_SURFACE_MODE="$RELEASE_SURFACE_MODE" \
RELEASE_CRATE_FILE="$RELEASE_CRATE_FILE" \
STRICT_PUBLISH_SURFACE="$STRICT_PUBLISH_SURFACE" \
PACKAGE_BOUNDARY_RELEASE_GATE="$PACKAGE_BOUNDARY_RELEASE_GATE" \
"${SCRIPT_DIR}/validate-release-surface.sh"
echo

# Check if tag already exists locally
local_tag="$(git tag --list "$tag")"
if [[ -n "$local_tag" ]]; then
  echo "Tag ${tag} already exists locally. Aborting." >&2
  exit 1
fi

# Check if tag already exists on origin. Git exits with 2 only when it reached
# the remote and found no match, so any other failure is not an absent tag.
status=0
git ls-remote --exit-code --tags origin "refs/tags/${tag}" >/dev/null || status=$?
case "$status" in
  0)
    echo "Tag ${tag} already exists on origin. Aborting." >&2
    exit 1
    ;;
  2) ;;
  *)
    echo "Error: could not read tags from origin." >&2
    exit 1
    ;;
esac

# Allow SLEEP_SECS override
SLEEP_SECS="${SLEEP_SECS:-75}"

# A failed run can stop partway. Skip what it already uploaded, but only if
# those archives came from this commit. Cargo records the commit in each one.
# Check them all before uploading anything, so the tag matches every crate.
#
# Prints "yes", "no" or "yanked". Fails when crates.io gives no definite answer,
# which includes a successful response without valid rows for this crate.
is_published() {
  local crate="$1" body code
  body="$(mktemp)"
  code="$(curl -sSL -o "$body" -w '%{http_code}' \
    "https://index.crates.io/${crate:0:2}/${crate:2:2}/${crate}")" || code="no response"
  case "$code" in
    200)
      jq -rs --arg crate "$crate" --arg version "$release_version" '
        if length == 0 or any(.[]; type != "object" or .name != $crate
          or (.vers | type) != "string" or (.yanked | type) != "boolean")
        then error("invalid index rows") else . end
        | map(select(.vers == $version))
        | if length == 0 then "no" elif any(.[]; .yanked) then "yanked" else "yes" end
      ' "$body" || code="invalid index data"
      ;;
    404) echo "no" ;;
  esac
  rm -f "$body"
  if [[ "$code" != "200" && "$code" != "404" ]]; then
    echo "Error: could not look up ${crate} on crates.io (${code})." >&2
    return 1
  fi
}

declare -A ALREADY_PUBLISHED=()
if ! $DRY_RUN; then
  head="$(git rev-parse HEAD)"
  for crate in "${CRATES_TO_PUBLISH[@]}"; do
    published="$(is_published "$crate")"
    if [[ "$published" == "no" ]]; then
      continue
    fi
    if [[ "$published" == "yanked" ]]; then
      echo "Error: ${crate} ${release_version} was yanked from crates.io. Decide whether to restore it or release a new version." >&2
      exit 1
    fi
    source_commit="$(curl -fsSL "https://static.crates.io/crates/${crate}/${crate}-${release_version}.crate" \
      | tar -xzOf - "${crate}-${release_version}/.cargo_vcs_info.json" \
      | jq -r 'if .git.dirty then "a modified checkout" else .git.sha1 // "" end')" || source_commit=""
    if [[ "$source_commit" != "$head" ]]; then
      echo "Error: ${crate} ${release_version} on crates.io came from ${source_commit:-an unknown commit}, not ${head}." >&2
      echo "Resume from the original commit, or release a new version." >&2
      exit 1
    fi
    ALREADY_PUBLISHED["$crate"]=1
  done

  # A new release starts from the tip of public main. A resumed one stays on
  # its original commit, which the uploaded archives have just confirmed.
  if [[ ${#ALREADY_PUBLISHED[@]} -eq 0 ]]; then
    main="$(git ls-remote --exit-code origin refs/heads/main | cut -f1)"
    if [[ "$main" != "$head" ]]; then
      echo "Error: HEAD is ${head}, but public main is ${main}." >&2
      exit 1
    fi
  fi
fi

publish() {
  crate=$1
  if $DRY_RUN; then
    echo "DRY RUN: cargo publish --locked --registry crates-io -p ${crate}"
  else
    if [[ -n "${ALREADY_PUBLISHED[$crate]+x}" ]]; then
      echo "Skipping ${crate} ${release_version}: already on crates.io"
      return
    fi
    echo "Publishing ${crate} ..."
    cargo publish --locked --registry crates-io -p "${crate}"
    echo "Sleeping ${SLEEP_SECS}s to allow crates.io indexing..."
    sleep "${SLEEP_SECS}"
  fi
}

for crate in "${CRATES_TO_PUBLISH[@]}"; do
  publish "$crate"
done

if $DRY_RUN; then
  echo "DRY RUN: git tag -a ${tag} -m \"${msg}\""
  echo "DRY RUN: git push origin refs/tags/${tag}"
else
  git tag -a "${tag}" -m "${msg}"
  git push origin "refs/tags/${tag}"
  echo "Tag created after successful publish: ${tag}"
fi

echo "Done. If not dry-run: double-check crates.io and run smoke tests."
