#!/usr/bin/env sh
# Source this from the repository root so just inherits the setting.
#   . ./scripts/just-ensure-tmpdir.sh && just ci-supported
#
# Keep an explicit choice. If the runtime directory is unavailable, use
# the system temporary directory, including the caller's TMPDIR override.
if [ -z "${JUST_TEMPDIR:-}" ] && [ -n "${XDG_RUNTIME_DIR:-}" ] &&
   { [ ! -d "$XDG_RUNTIME_DIR" ] || [ ! -w "$XDG_RUNTIME_DIR" ] || [ ! -x "$XDG_RUNTIME_DIR" ]; }; then
    JUST_TEMPDIR="${TMPDIR:-/tmp}"
fi

if [ -n "${JUST_TEMPDIR:-}" ]; then
    export JUST_TEMPDIR
    if [ ! -d "$JUST_TEMPDIR" ]; then
        mkdir -p -- "$JUST_TEMPDIR"
    fi
fi
