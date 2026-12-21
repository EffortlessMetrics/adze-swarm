#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'USAGE'
Usage:
  scripts/cleanup-worktrees.sh list
  scripts/cleanup-worktrees.sh status [PATH]
  scripts/cleanup-worktrees.sh stale
  scripts/cleanup-worktrees.sh cleanup PATH
  scripts/cleanup-worktrees.sh prune-stale

Commands:
  list       Show all registered worktrees for the current repository.
  status     Show current metadata for all worktrees, or classify one PATH.
  stale      List stale worktree registrations (recorded but missing on disk).
  cleanup    Remove only an owned, clean linked worktree with a retained HEAD.
  prune-stale
             Prune stale worktree registrations from git metadata.
USAGE
}

# Keep relative paths rooted at the current checkout. Do not let command
# substitution truncate a path ending in a newline.
if ! repo_root=$(git -C "$PWD" rev-parse --show-toplevel && printf .); then
  echo "Run this command inside a Git working tree." >&2
  exit 1
fi
repo_root=${repo_root%$'\n.'}

resolve_path() {
  local candidate="$1" operation="$2"
  if [[ -z "$candidate" || "$repo_root$candidate" == *$'\n'* || "$repo_root$candidate" == *$'\r'* ]]; then
    echo "Expected a nonempty worktree path without line breaks." >&2
    return 1
  fi
  if [[ "$candidate" != /* && ! "$candidate" =~ ^[A-Za-z]:[/\\] ]]; then
    candidate="$repo_root/$candidate"
  fi

  # Preserve symlinks in the spelling. An alias must not select the
  # registered path it happens to point to.
  if [[ -d "$candidate" ]]; then
    local logical
    logical=$(CDPATH= cd -L -- "$candidate" && pwd -L) || return 1
    [[ "$logical" -ef "$candidate" ]] || return 1
    candidate=$logical
  elif [[ "$operation" == cleanup ]]; then
    echo "Refusing to remove a missing directory." >&2
    return 1
  elif ! command -v cygpath >/dev/null 2>&1; then
    # Status can still look up a missing registration. Normalize the
    # spelling without following symlinks. Never use this for removal.
    local component
    local -a components
    IFS=/ read -r -a components <<< "$candidate"
    candidate=""
    for component in "${components[@]}"; do
      case "$component" in
        ""|.) ;;
        ..) candidate=${candidate%/*} ;;
        *) candidate="$candidate/$component" ;;
      esac
    done
    candidate=${candidate:-/}
  fi
  if command -v cygpath >/dev/null 2>&1; then
    cygpath -am "$candidate"
  else
    printf '%s\n' "$candidate"
  fi
}

worktree_records() {
  git -C "$repo_root" worktree list --porcelain "$@"
}

registration() {
  local target="$1"
  worktree_records -z | (
    local record found=no
    while IFS= read -r -d '' record; do
      if [[ "$record" == "worktree $target" ]]; then
        found=yes
      fi
    done
    printf '%s\n' "$found"
  )
}

git_metadata_state() {
  local path="$1"
  if [[ -f "$path/.git" ]]; then
    if grep -q '^gitdir:' "$path/.git"; then
      printf 'linked-worktree\n'
    else
      printf 'git-file-having-nonstandard-format\n'
    fi
    return 0
  fi
  if [[ -d "$path/.git" ]]; then
    printf 'standalone-repo\n'
    return 0
  fi
  printf 'unknown\n'
}

list_worktrees() {
  echo "Registered worktrees:"
  worktree_records
}

status_all() {
  echo "Registered worktrees:"
  worktree_records
  echo
  echo "Stale registrations:"
  stale_worktrees
}

clean_recommendation() {
  if [[ "$1" -ef "$repo_root" ]]; then
    echo "Keep the current checkout."
  elif [[ "$2" == standalone-repo ]]; then
    echo "Keep this repository and its Git history."
  elif [[ "$2" == linked-worktree && "$3" == yes ]]; then
    echo "Confirm ownership and preserve local changes, ignored files and commits before cleanup."
  else
    echo "Inspect the registration and Git metadata. This path is not a cleanup target."
  fi
}

status_path() {
  local path="$1"
  local state
  state="$(git_metadata_state "$path")"
  local registered
  registered=$(registration "$path")
  local recommendation
  recommendation="$(clean_recommendation "$path" "$state" "$registered")"
  echo "Path: $path"
  if [[ "$registered" == "yes" ]]; then
    echo "  worktree state: registered in current git metadata"
  else
    echo "  worktree state: not registered in current git metadata"
  fi
  echo "  git metadata: $state"
  echo "  cleanup recommendation: $recommendation"
}

stale_worktrees() {
  worktree_records -z | report_stale
}

report_stale() {
  local line worktree_path="" prunable_reason="" found=0
  flush_stale_record() {
    if [[ -z "$worktree_path" ]]; then
      return
    fi
    if [[ -n "$prunable_reason" ]]; then
      echo "  $worktree_path ($prunable_reason)"
      found=1
    elif [[ ! -d "$worktree_path" ]]; then
      echo "  $worktree_path (missing on disk)"
      found=1
    fi
  }

  while IFS= read -r -d '' line; do
    if [[ "$line" == worktree* ]]; then
      flush_stale_record
      worktree_path="${line#worktree }"
      prunable_reason=""
    elif [[ "$line" == prunable* ]]; then
      prunable_reason="${line#prunable }"
    elif [[ -z "$line" ]]; then
      flush_stale_record
      worktree_path=""
      prunable_reason=""
    fi
  done
  flush_stale_record

  if [[ "$found" == 0 ]]; then
    echo "  none"
  fi
}

tracked_blobs() {
  local entry flag mode oid stage file contents
  # H is a normally cached path. Lowercase or S can hide changes.
  while IFS= read -r -d '' entry; do
    read -r flag mode oid stage <<< "${entry%%$'\t'*}"
    file="$1/${entry#*$'\t'}"
    [[ "$flag" == H && "$stage" == 0 && ! -L "$file" ]] || return 1
    case "$mode" in
      100644|100755)
        [[ -f "$file" ]] || return 1
        printf '%s\n' "$oid"
        ;;
      160000)
        # Permit only the absent or empty directories of uninitialized
        # submodules, such as the optional Tree-sitter fixtures.
        if [[ -e "$file" ]]; then
          [[ -d "$file" ]] || return 1
          contents=$(find "$file" -mindepth 1 -print -quit) || return 1
          [[ -z "$contents" ]] || return 1
        fi
        ;;
      *) return 1 ;;
    esac
  done
}

check_conversions() {
  local path attribute value
  while IFS= read -r -d '' path; do
    IFS= read -r -d '' attribute && IFS= read -r -d '' value || return 1
    case "$attribute" in
      filter|ident|working-tree-encoding)
        return 1
        ;;
    esac
  done
}

verify_contents() {
  local path="$1" expected observed raw files
  # Git status can use cached file metadata. Re-read the bytes in index
  # order, allowing Git's normal newline conversion but no custom filters.
  expected=$(git -C "$path" ls-files -v --stage -z | tracked_blobs "$path") || return 1
  git -C "$path" ls-files -z | git -C "$path" check-attr --stdin -z --all | check_conversions || return 1
  # Both commands use Git's C-style quoting for unusual filenames.
  files=$(
    git -C "$path" -c core.quotePath=true ls-files --stage |
      awk -F '\t' '$1 ~ /^100(644|755) / { print $2 }'
  ) || return 1
  if [[ -z "$files" ]]; then
    [[ -z "$expected" ]]
    return
  fi
  # A checkout can mix verbatim CRLF blobs with files converted from LF.
  # hash-object alone can normalize even a blob Git checked out verbatim.
  raw=$(git -C "$path" hash-object --no-filters --stdin-paths <<< "$files") || return 1
  [[ "$expected" != "$raw" ]] || return 0
  observed=$(git -C "$path" hash-object --stdin-paths <<< "$files") || return 1
  paste <(printf '%s\n' "$expected") <(printf '%s\n' "$raw") <(printf '%s\n' "$observed") |
    awk 'NF != 3 || ($1 != $2 && $1 != $3) { exit 1 }'
}

cleanup_path() {
  local path="$1"
  if [[ -n "${GIT_INDEX_FILE:-}${GIT_DIR:-}${GIT_COMMON_DIR:-}${GIT_WORK_TREE:-}" ]]; then
    echo "Refusing cleanup with an overridden Git directory, worktree or index." >&2
    exit 1
  fi
  if [[ ! -d "$path" || "$path" -ef "$repo_root" || "$repo_root" == "$path/"* ]]; then
    echo "Refusing to remove a missing directory or the current checkout." >&2
    exit 1
  fi
  local registered
  registered=$(registration "$path")
  if [[ -L "$path" || -L "$path/.git" || ! -f "$path/.git" || "$registered" != yes ]]; then
    echo "Expected a registered linked worktree. Check git worktree list --porcelain." >&2
    exit 1
  fi

  local common other top changes retained
  common=$(git -C "$repo_root" rev-parse --path-format=absolute --git-common-dir)
  other=$(git -C "$path" rev-parse --path-format=absolute --git-common-dir)
  top=$(git -C "$path" rev-parse --show-toplevel)
  if [[ ! "$path" -ef "$top" || ! "$common" -ef "$other" ]]; then
    echo "Worktree metadata does not match this repository." >&2
    exit 1
  fi

  # A clean index alone does not imply the worktree has finished a merge,
  # rebase, bisect or cherry-pick. Preserve per-worktree operation state.
  local gitdir marker
  gitdir=$(git -C "$path" rev-parse --absolute-git-dir)
  for marker in index.lock HEAD.lock MERGE_HEAD CHERRY_PICK_HEAD REVERT_HEAD BISECT_START \
    rebase-apply rebase-merge sequencer NOTES_MERGE_WORKTREE NOTES_MERGE_PARTIAL; do
    if [[ -e "$gitdir/$marker" ]]; then
      echo "Git operation in progress ($marker). Inspect the worktree before cleanup." >&2
      exit 1
    fi
  done

  # Some private root refs (e.g. SAVED) are readable by rev-parse but
  # invisible even to for-each-ref --include-root-refs. Inspect the files
  # directly. Older Git echoes the unknown flag and supports only files.
  local ref_format private_root private_refs nested
  ref_format=$(git -C "$path" rev-parse --show-ref-format)
  if [[ "$ref_format" != files && "$ref_format" != --show-ref-format ]]; then
    echo "Cannot verify private references with this Git ref storage format." >&2
    exit 1
  fi
  # Worktree-local root names can also start with a hyphen or underscore.
  private_root=$(LC_ALL=C find "$gitdir" -mindepth 1 -maxdepth 1 -name '[-A-Z_]*' \
    ! -name HEAD ! -name ORIG_HEAD ! -name FETCH_HEAD ! -name COMMIT_EDITMSG -print -quit)
  private_refs=$(git -C "$path" for-each-ref --count=1 --format='%(refname)' refs/worktree refs/bisect refs/rewritten)
  if [[ -n "$private_root" || -n "$private_refs" ]]; then
    echo "Private Git references would be lost. Inspect the selected worktree's refs first." >&2
    exit 1
  fi
  # A nested repository may contain only files already tracked by the
  # outer checkout. Its .git directory is invisible to git status.
  if ! nested=$(find "$path" -mindepth 2 -iname .git -print -quit) || [[ -n "$nested" ]]; then
    echo "Cannot rule out nested Git metadata. Inspect the selected worktree." >&2
    exit 1
  fi
  if ! verify_contents "$path"; then
    echo "Cannot verify tracked files. Inspect git ls-files -v, file contents and Git attributes." >&2
    exit 1
  fi
  # Git can warn on stderr and still exit successfully, for example when
  # it cannot traverse a directory. Do not treat that as an empty status.
  if ! changes=$(git --no-optional-locks -C "$path" -c core.fsmonitor=false -c core.untrackedCache=false \
    -c core.ignoreCase=false status --porcelain=v1 --untracked-files=all --ignored=matching --ignore-submodules=none 2>&1) \
    || [[ -n "$changes" ]]; then
    echo "Cannot confirm a clean checkout. Inspect git status --short --ignored in that worktree." >&2
    exit 1
  fi
  retained=$(git -C "$path" for-each-ref --count=1 --contains=HEAD --format='%(refname)' \
    refs/heads refs/remotes refs/tags)
  if [[ -z "$retained" ]]; then
    echo "No branch or tag retains this HEAD. Save the commit before cleanup." >&2
    exit 1
  fi

  # Let Git enforce its own final checks, including locks and submodules.
  # Pruning other registrations is a separate, explicitly selected action.
  git -C "$repo_root" worktree remove "$path"
}

stale_prune() {
  stale_worktrees
  echo "Running git worktree prune..."
  git -C "$repo_root" worktree prune
}

if [[ $# -lt 1 ]]; then
  usage
  exit 1
fi

cmd="$1"
shift

case "$cmd" in
  list)
    list_worktrees
    ;;
  status)
    if [[ $# -eq 0 ]]; then
      status_all
    else
      target=$(resolve_path "$1" status)
      status_path "$target"
    fi
    ;;
  stale)
    stale_worktrees
    ;;
  cleanup)
    if [[ $# -ne 1 ]]; then
      echo "cleanup requires one PATH argument"
      usage
      exit 1
    fi
    target=$(resolve_path "$1" cleanup)
    cleanup_path "$target"
    ;;
  prune-stale)
    stale_prune
    ;;
  *)
    usage
    exit 1
    ;;
esac
