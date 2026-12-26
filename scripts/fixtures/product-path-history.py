"""Make an isolated commits-and-trees fixture for the Product Proof detector."""

from __future__ import annotations

import subprocess
from pathlib import Path


def copy_tree_history(repo: Path, dest: Path, env: dict[str, str], *commits: str) -> set[str]:
    """Copy both sides of a diff with no blobs, working tree or remote to fetch from."""
    subprocess.run(
        ["git", "init", "--bare", "--quiet", "--template=", str(dest)],
        cwd=repo, env=env, check=True,
    )
    pack = subprocess.check_output(
        ["git", "pack-objects", "--stdout", "--revs", "--filter=blob:none"],
        input="".join(f"{sha}\n" for sha in commits).encode("ascii"), cwd=repo, env=env,
    )
    subprocess.run(
        ["git", "index-pack", "--stdin"], input=pack, cwd=dest, env=env,
        stdout=subprocess.DEVNULL, check=True,
    )
    types = subprocess.check_output(
        ["git", "cat-file", "--batch-all-objects", "--batch-check=%(objecttype)"],
        cwd=dest, env=env, text=True,
    )
    return set(types.splitlines())
