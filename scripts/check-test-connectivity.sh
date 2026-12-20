#!/usr/bin/env bash
# Shared by pre-commit and pre-push. Scan names only. Cargo's --no-run
# output cannot tell us which tests are connected or executed.
set -euo pipefail

# Preserve a root ending in a newline across command substitution.
if ! root=$(git rev-parse --show-toplevel && printf x); then
    echo "Cannot check disabled test files outside a Git working tree." >&2
    exit 2
fi
root=${root%$'\nx'}

# Both producers use NUL delimiters. Quote each path before storing the
# printable list in a shell variable, including names with newlines.
print_paths() {
    local path
    while IFS= read -r -d '' path; do
        printf '  %q\n' "${path#./}"
    done
}

# Respect the calling hook's index, including partial commits. A path can
# still be staged after the author renames or deletes the working copy.
# Keep Git in the caller's directory so relative GIT_INDEX_FILE paths
# retain their meaning. Use a root-anchored glob even for literal callers.
if ! staged=$(
    unset GIT_LITERAL_PATHSPECS GIT_GLOB_PATHSPECS GIT_NOGLOB_PATHSPECS GIT_ICASE_PATHSPECS
    git ls-files --cached --full-name -z -- ':(top,glob)**/*.rs.disabled' | print_paths
); then
    echo "Could not read the Git index. Check the repository and retry." >&2
    exit 2
fi

# Include ignored and untracked sources. Skip Git metadata, and do not
# follow links to other directories. A failed traversal is not a clean scan.
if ! present=$(cd "$root" && find . -name .git -prune -o \
    -name '*.rs.disabled' \( -type f -o -type l \) -print0 | print_paths); then
    echo "Could not finish scanning the working tree. Check the paths above." >&2
    exit 2
fi

if [[ -n $staged || -n $present ]]; then
    {
        echo "Found disabled Rust test files:"
        if [[ -n $staged ]]; then
            printf 'Git index:\n%s\n' "$staged"
        fi
        if [[ -n $present ]]; then
            printf 'Working tree:\n%s\n' "$present"
        fi
        echo 'Restore the .rs name and stage the rename. For a temporary exclusion,'
        echo 'keep the test discoverable with #[ignore = "reason"] and document why.'
    } >&2
    exit 1
fi

echo "No disabled test files in the Git index or working tree. No tests were run."
