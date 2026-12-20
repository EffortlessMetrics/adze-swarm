#!/usr/bin/env python3
"""Exercise the contributor hook's disabled-file check in isolated repositories."""

import os
import shutil
from pathlib import Path
import subprocess
import tempfile
import unittest


CHECK = Path(__file__).resolve().with_name("check-test-connectivity.sh")


def bash(script):
    if os.name != "nt":
        return ["bash", str(script)]
    # Native Windows paths need Git Bash and its path converter.
    git = Path(shutil.which("git")).resolve()
    for parent in git.parents[:3]:
        shell = parent / "bin/bash.exe"
        if shell.is_file():
            return [str(shell), "-c", 'exec "$BASH" "$(cygpath -u "$1")"', "bash", str(script)]
    raise RuntimeError("Git Bash is required for the hook tests on Windows")


class DisabledTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="adze hook ")
        self.addCleanup(tmp.cleanup)
        self.base = Path(tmp.name).resolve()
        self.repo = self.base / "sample checkout"
        self.repo.mkdir()
        tools = self.base / "tools"
        tools.mkdir()
        self.env = {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")}
        self.env.update(
            GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull,
            GIT_CEILING_DIRECTORIES=str(self.base),
            PATH=str(tools) + os.pathsep + os.environ["PATH"],
        )
        self.git("init", "-q", "--template=")
        self.stub("cargo", 'echo "unexpected build" > cargo-invoked; exit 21')

    def stub(self, name, body):
        path = self.base / "tools" / name
        path.write_text("#!/bin/sh\n" + body + "\n", encoding="utf-8")
        path.chmod(0o755)

    def git(self, *args, **env):
        subprocess.run(
            ["git", "-c", "maintenance.auto=false", "-c", "gc.auto=0", *args],
            cwd=self.repo, env=self.env | env, check=True, capture_output=True, timeout=20,
        )

    def check(self, status, *, cwd=None, **env):
        result = subprocess.run(
            bash(CHECK), cwd=cwd or self.repo, env=self.env | env,
            capture_output=True, text=True, timeout=20,
        )
        self.assertEqual(result.returncode, status, result)
        self.assertFalse((self.repo / "cargo-invoked").exists(), result)
        if status:
            self.assertNotIn("No disabled test files", result.stdout)
            self.assertTrue(result.stderr, result)
            return result.stderr
        self.assertIn("No disabled test files", result.stdout)
        self.assertNotIn("00 tests", result.stdout)
        return result.stdout

    def test_clean_tree_never_runs_cargo_or_infers_counts(self):
        test_dir = self.repo / "runtime" / "tests"
        test_dir.mkdir(parents=True)
        (test_dir / "case.rs").write_text('#[ignore = "slow"]\n#[test]\nfn slow() {}\n')
        (test_dir / "other.disabled").touch()
        self.git("add", "runtime")
        self.check(0)

    def test_working_copy_and_index_can_disagree(self):
        disabled = self.repo / "pending.rs.disabled"
        disabled.touch()
        self.git("add", disabled.name)
        disabled.rename(self.repo / "pending.rs")
        error = self.check(1)
        self.assertIn("Git index", error)
        self.assertIn("pending.rs.disabled", error)
        self.assertNotIn("Working tree:", error)
        self.git("add", "-A")
        self.check(0)

    def test_working_copy_includes_ignored_and_untracked_sources(self):
        (self.repo / ".gitignore").write_text("private/\n")
        (self.repo / "private").mkdir()
        (self.repo / "private" / "ignored.rs.disabled").touch()
        (self.repo / "untracked.rs.disabled").touch()
        error = self.check(1)
        self.assertIn("Working tree:", error)
        for file in ["ignored.rs.disabled", "untracked.rs.disabled"]:
            self.assertIn(file, error)

    def test_paths_with_spaces_and_line_breaks_are_reported_safely(self):
        name = "review path" + ("\n" if os.name == "posix" else " ") + "case.rs.disabled"
        (self.repo / name).touch()
        self.git("add", "--", name)
        error = self.check(1)
        self.assertIn("Git index", error)
        self.assertIn("Working tree:", error)
        self.assertEqual(error.count("case.rs.disabled"), 2)
        self.assertNotIn("\ncase.rs.disabled", error)

    def test_nested_invocation_checks_siblings(self):
        subdir = self.repo / "deeper"
        subdir.mkdir()
        (self.repo / "outside.rs.disabled").touch()
        self.assertIn("outside.rs.disabled", self.check(1, cwd=subdir))

    def test_uses_the_selected_index(self):
        selected = {"GIT_INDEX_FILE": str(self.base / "other index")}
        path = self.repo / "other.rs.disabled"
        path.touch()
        self.git("add", "--", path.name, **selected)
        path.unlink()
        self.check(0)
        self.assertIn("other.rs.disabled", self.check(1, **selected))

    def test_pathspec_mode_cannot_hide_staged_files(self):
        path = self.repo / "staged.rs.disabled"
        path.touch()
        self.git("add", path.name)
        path.unlink()
        for mode in ["LITERAL", "NOGLOB", "GLOB", "ICASE"]:
            with self.subTest(mode=mode):
                error = self.check(1, **{f"GIT_{mode}_PATHSPECS": "1"})
                self.assertIn("staged.rs.disabled", error)

    def test_relative_index_matches_git_from_nested_directory(self):
        subdir = self.repo / "deeper"
        subdir.mkdir()
        path = self.repo / "sibling.rs.disabled"
        path.touch()
        # Let Git resolve the relative index name in both commands.
        self.git("-C", str(subdir), "add", "--", "../sibling.rs.disabled",
                 GIT_INDEX_FILE="test index")
        path.unlink()
        self.check(0, cwd=subdir)
        error = self.check(1, cwd=subdir, GIT_INDEX_FILE="test index")
        self.assertIn("sibling.rs.disabled", error)

    def test_linked_worktree_has_its_own_index(self):
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                 "commit", "--allow-empty", "-qm", "fixture")
        linked = self.base / "linked"
        self.git("worktree", "add", "--detach", "-q", str(linked))
        path = linked / "linked.rs.disabled"
        path.touch()
        self.git("-C", str(linked), "add", path.name)
        path.unlink()
        self.check(0)
        self.assertIn("linked.rs.disabled", self.check(1, cwd=linked))

    def hook_rejects(self, hook, expected):
        path = CHECK.parents[1] / ".githooks" / hook
        result = subprocess.run(
            bash(path), cwd=self.repo, env=self.env, stdin=subprocess.DEVNULL,
            text=True, capture_output=True, timeout=20,
        )
        self.assertNotEqual(result.returncode, 0, result)
        self.assertIn(expected, result.stderr, result)
        self.assertFalse((self.repo / "cargo-invoked").exists(), result)

    def test_hooks_stop_at_staged_file_before_building(self):
        (self.repo / "scripts").mkdir()
        shutil.copy2(CHECK, self.repo / "scripts" / CHECK.name)
        bad = self.repo / "early.rs.disabled"
        bad.touch()
        self.git("add", bad.name)
        bad.unlink()
        for hook in ("pre-commit", "pre-push"):
            with self.subTest(hook=hook):
                self.hook_rejects(hook, "early.rs.disabled")

    def test_similarly_named_sibling_cannot_hide_files(self):
        name = "source\n" if os.name == "posix" else "source folder"
        actual = self.base / name
        self.repo.rename(actual)
        (self.base / "source").mkdir()
        (actual / "sibling.rs.disabled").touch()
        self.assertIn("sibling.rs.disabled", self.check(1, cwd=actual))

    def test_hooks_cannot_skip_a_missing_checker(self):
        for hook in ("pre-commit", "pre-push"):
            with self.subTest(hook=hook):
                self.hook_rejects(hook, CHECK.name)

    def test_cannot_succeed_outside_a_checkout(self):
        # Git stops walking at the ceiling only when it starts below it.
        outside = self.base / "outside"
        outside.mkdir()
        self.assertIn("Git", self.check(2, cwd=outside))

    def test_unreadable_index_is_an_error(self):
        index = self.base / "bad-index"
        index.write_bytes(b"not an index")
        self.assertIn("index", self.check(2, GIT_INDEX_FILE=str(index)))

    def test_failed_walk_is_an_error_even_after_partial_output(self):
        self.stub("find", r"printf 'unreliable.rs.disabled\000'; exit 5")
        self.assertIn("working tree", self.check(2))


if __name__ == "__main__":
    unittest.main()
