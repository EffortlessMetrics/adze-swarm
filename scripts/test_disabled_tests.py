#!/usr/bin/env python3
"""Exercise disabled-file detection and hook formatting in isolated repositories."""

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


class HookRepository(unittest.TestCase):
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


class DisabledTests(HookRepository):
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


class FormattingTests(HookRepository):
    """Run the hooks with real Git and rustfmt. Record the subsequent Cargo call."""

    def setUp(self):
        super().setUp()
        (self.repo / "scripts").mkdir()
        shutil.copy2(CHECK, self.repo / "scripts" / CHECK.name)
        # The temporary checkout is outside the repository's rustup override.
        for config in ("rust-toolchain.toml", "rustfmt.toml"):
            shutil.copy2(CHECK.parents[1] / config, self.repo / config)
        self.git("config", "user.name", "Hook Fixture")
        self.git("config", "user.email", "hook@example.invalid")
        self.env.update(RUN_QUICK_TESTS="0", RUN_FULL_TESTS="0", HOOK_ITERATION="0")
        self.stub("cargo", 'printf "%s\\n" "$@" > cargo-invoked\n[ "$1" = run ]')
        self.calls = self.repo / "cargo-invoked"

    def stage(self, name, source):
        path = self.repo / name
        path.write_text(source, encoding="utf-8")
        self.git("add", "--", name)
        return path

    def hook(self, hook="pre-commit", *, succeeds=False):
        def snapshot():
            index = subprocess.check_output(
                ["git", "ls-files", "--stage", "-z"], cwd=self.repo, env=self.env, timeout=20,
            )
            files = {p.name: p.read_bytes() for p in self.repo.glob("*.rs")}
            return index, files

        before = snapshot()
        result = subprocess.run(
            bash(CHECK.parents[1] / ".githooks" / hook),
            cwd=self.repo, env=self.env, stdin=subprocess.DEVNULL,
            text=True, capture_output=True, timeout=45,
        )
        self.assertEqual(before, snapshot(), result)
        self.assertEqual(result.returncode == 0, succeeds, result)
        return result.stdout + result.stderr

    def test_checking_parent_leaves_unstaged_child_alone(self):
        self.stage("lib.rs", "mod child;\n")
        (self.repo / "child.rs").write_text("pub  fn child(){}\n", encoding="utf-8")
        self.hook(succeeds=True)
        self.assertIn("check-goto-indexing", self.calls.read_text(encoding="utf-8"))

    def test_explicitly_staged_child_is_checked_even_when_parent_is_staged(self):
        self.stage("lib.rs", "mod child;\n")
        self.stage("child.rs", "pub  fn child(){}\n")
        output = self.hook()
        self.assertIn("child.rs", output)
        self.assertIn("rustfmt", output)
        self.assertFalse(self.calls.exists())

    def test_partial_change_is_refused_before_rustfmt(self):
        path = self.stage("partial file.rs", "fn original() {}\n")
        path.write_text("fn  later(){}\n", encoding="utf-8")
        self.stub("rustfmt", "touch formatted; exit 1")
        self.assertIn("artially staged", self.hook())
        self.assertFalse((self.repo / "formatted").exists())
        self.assertFalse(self.calls.exists())

    def test_missing_staged_source_cannot_pass(self):
        self.stage("missing.rs", "fn gone() {}\n").unlink()
        self.assertIn("missing.rs", self.hook())
        self.assertFalse(self.calls.exists())

    def test_literal_staged_paths_and_alternate_index(self):
        self.env["GIT_INDEX_FILE"] = str(self.base / "other index")
        name = "-two [1].rs"
        self.stage(name, "async fn example() {}\n")
        (self.repo / "-two 1.rs").write_text("fn  untracked(){}\n", encoding="utf-8")
        self.hook(succeeds=True)
        self.assertEqual(self.calls.read_text(encoding="utf-8").splitlines()[-3:],
                         ["check-goto-indexing", "--", name])

    def test_goto_receives_the_unmodified_repository_path(self):
        name = "glr-core/src/parse_table.rs"
        (self.repo / name).parent.mkdir(parents=True)
        self.stage(name, "fn valid() {}\n")
        self.hook(succeeds=True)
        self.assertEqual(self.calls.read_text(encoding="utf-8").splitlines()[-3:],
                         ["check-goto-indexing", "--", name])

    def check_hidden_edit(self, flag):
        path = self.stage("hidden.rs", "fn  staged(){}\n")
        self.git("update-index", flag, "--", path.name)
        path.write_text("fn uncommitted() {}\n", encoding="utf-8")
        self.assertIn("hidden.rs", self.hook())
        self.assertFalse(self.calls.exists())

    def test_assume_unchanged_cannot_hide_partial_edits(self):
        self.check_hidden_edit("--assume-unchanged")

    def test_skip_worktree_cannot_hide_partial_edits(self):
        self.check_hidden_edit("--skip-worktree")

    def test_index_symlink_is_not_rust_even_as_a_regular_file(self):
        self.git("config", "core.symlinks", "false")
        path = self.stage("link.rs", "fn example() {}\n")
        blob = subprocess.check_output(
            ["git", "rev-parse", ":link.rs"], cwd=self.repo, env=self.env, timeout=20, text=True,
        ).strip()
        self.git("update-index", "--cacheinfo", "120000", blob, path.name)
        self.assertIn("link.rs", self.hook())
        self.assertFalse(self.calls.exists())

    def test_crlf_checkout_with_lf_index_is_supported(self):
        self.git("config", "core.autocrlf", "true")
        self.stage("line.rs", "fn example() {}\n").write_bytes(b"fn example() {}\r\n")
        self.hook(succeeds=True)
        self.assertTrue(self.calls.exists())

    def test_unreadable_staged_list_stops_before_rustfmt(self):
        self.stage("readable.rs", "fn okay() {}\n")
        git = shutil.which("git")
        self.env["FIXTURE_GIT"] = str(Path(git).resolve())
        self.stub("git", 'if [ "$1" = diff ]; then exit 5; fi\nexec "$FIXTURE_GIT" "$@"')
        self.assertIn("staged", self.hook())
        self.assertFalse(self.calls.exists())

    def test_push_preserves_formatter_failure_and_never_applies_fixes(self):
        self.git("commit", "-qm", "base", "--allow-empty")
        self.git("branch", "fixture-base")
        self.git("branch", "--set-upstream-to=fixture-base")
        self.stage("push.rs", "fn okay() {}\n")
        self.git("commit", "-qm", "proposed")
        self.stub("jq", "exit 0")
        self.stub("cargo", 'echo "$*" >> cargo-invoked\necho "format diagnostic" >&2\nexit 42')
        self.assertIn("format diagnostic", self.hook("pre-push"))
        self.assertEqual(self.calls.read_text(encoding="utf-8").splitlines(), ["fmt --all -- --check"])


if __name__ == "__main__":
    unittest.main()
