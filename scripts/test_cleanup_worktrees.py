#!/usr/bin/env python3
"""Check worktree inspection and removal in disposable repositories."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().with_name("cleanup-worktrees.sh")


def shell():
    if os.name == "nt":
        for parent in Path(shutil.which("git")).resolve().parents[:3]:
            bash = parent / "bin/bash.exe"
            if bash.is_file():
                return str(bash)
        raise RuntimeError("Git Bash is required on Windows")
    return "bash"


class WorktreeCleanup(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="adze cleanup ")
        self.addCleanup(temporary.cleanup)
        self.base = Path(temporary.name).resolve()
        self.repo = self.base / "main repo"
        self.repo.mkdir()
        self.child = self.base / "linked café"
        self.env = {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")}
        self.env.update(
            GIT_CEILING_DIRECTORIES=str(self.base), GIT_CONFIG_NOSYSTEM="1",
            GIT_CONFIG_GLOBAL=os.devnull, GIT_TERMINAL_PROMPT="0",
        )
        self.git("init", "-q", "--template=")
        self.git("config", "user.name", "Worktree Test")
        self.git("config", "user.email", "worktree@example.invalid")
        self.git("config", "maintenance.auto", "false")
        self.git("config", "gc.auto", "0")
        self.git("config", "core.autocrlf", "false")
        shutil.copyfile(SCRIPT, self.repo / SCRIPT.name)
        (self.repo / "tracked").write_bytes(b"original\n")
        (self.repo / ".gitignore").write_bytes(b"artifacts/\n")
        self.git("add", "--", ".gitignore", "tracked", SCRIPT.name)
        self.git("commit", "-qm", "base")
        self.git("worktree", "add", "-q", "--detach", self.child)

    def git(self, *args, cwd=None):
        # Git writes the raw non-ASCII paths in -z output as UTF-8, even
        # when Python defaults to a Windows code page.
        return subprocess.check_output(
            ["git", *args], cwd=cwd or self.repo, env=self.env, stderr=subprocess.PIPE,
            encoding="utf-8", timeout=20,
        )

    def helper(self, command, target, *, cwd=None, success=False, **env):
        result = subprocess.run(
            [shell(), SCRIPT.name, command, str(target)], cwd=cwd or self.repo,
            env=self.env | env, encoding="utf-8", capture_output=True, timeout=20,
        )
        self.assertEqual(result.returncode == 0, success, result)
        self.assertNotIn("rm -rf", result.stdout + result.stderr)
        return result.stdout + result.stderr

    def assert_preserved(self, path, **env):
        expected = path.read_bytes()
        before = self.git("ls-files", "--stage", "-v", cwd=self.child)
        self.helper("cleanup", self.child, **env)
        self.assertEqual(path.read_bytes(), expected)
        self.assertEqual(self.git("ls-files", "--stage", "-v", cwd=self.child), before)
        self.assertIn(self.child.name, self.git("worktree", "list", "--porcelain", "-z"))

    def test_main_clone_from_linked_checkout(self):
        self.helper("status", self.repo, cwd=self.child, success=True)
        self.helper("cleanup", self.repo, cwd=self.child)
        self.assertTrue((self.repo / ".git").is_dir())

    def test_standalone_checkout(self):
        standalone = self.base / "independent"
        standalone.mkdir()
        self.git("init", "-q", "--template=", cwd=standalone)
        self.helper("status", standalone, success=True)
        self.helper("cleanup", standalone)
        self.assertTrue((standalone / ".git").is_dir())

    def test_running_worktree(self):
        self.helper("cleanup", ".", cwd=self.child)
        self.assertTrue((self.child / "tracked").is_file())

    def test_unstaged_edit(self):
        path = self.child / "tracked"
        path.write_bytes(b"new work\n")
        self.assert_preserved(path)

    def test_staged_edit(self):
        path = self.child / "tracked"
        path.write_bytes(b"staged work\n")
        self.git("add", "--", path.name, cwd=self.child)
        self.assert_preserved(path)

    def test_untracked_file_even_if_status_hides_it(self):
        self.git("config", "status.showUntrackedFiles", "no")
        path = self.child / "draft.txt"
        path.write_bytes(b"notes\n")
        self.assert_preserved(path)

    def test_case_folded_draft_on_case_sensitive_volume(self):
        path = self.child / "TRACKED"
        if path.exists():
            self.skipTest("case-insensitive worktree")
        self.git("config", "core.ignoreCase", "true")
        path.write_bytes(b"local draft\n")
        self.assert_preserved(path)
        path.unlink()
        self.helper("cleanup", self.child, success=True)

    def test_mixed_and_crlf_blobs_on_autocrlf_checkout(self):
        (self.repo / "crlf").write_bytes(b"one\r\ntwo\r\n")
        (self.repo / "mixed").write_bytes(b"one\r\ntwo\n")
        self.git("add", "--", "crlf", "mixed")
        self.git("commit", "-qm", "existing line endings")
        self.git("config", "core.autocrlf", "true")
        child = self.base / "windows checkout"
        self.git("worktree", "add", "-q", "--detach", child)
        self.assertEqual((child / "tracked").read_bytes(), b"original\r\n")
        self.assertEqual((child / "mixed").read_bytes(), b"one\r\ntwo\n")
        self.helper("cleanup", child, success=True)
        self.assertFalse(child.exists())

    def test_ignored_artifact(self):
        path = self.child / "artifacts" / "receipt.json"
        path.parent.mkdir()
        path.write_bytes(b"evidence\n")
        self.assert_preserved(path)

    def test_hidden_local_changes(self):
        path = self.child / "tracked"
        for flag in ("--assume-unchanged", "--skip-worktree"):
            self.git("update-index", flag, "--", path.name, cwd=self.child)
            path.write_bytes(b"hidden work\n")
            self.assert_preserved(path)
            path.write_bytes(b"original\n")
            self.git("update-index", "--no-" + flag[2:], "--", path.name, cwd=self.child)

    def test_clean_filter_cannot_hide_distinct_source(self):
        path = self.child / "tracked"
        self.git("config", "filter.normalize.clean", "sed 's/privateX/original/'")
        attributes = self.repo / ".git/info/attributes"
        attributes.parent.mkdir(exist_ok=True)
        attributes.write_bytes(b"tracked filter=normalize\n")
        path.write_bytes(b"privateX\n")
        self.assertEqual(self.git("status", "--porcelain", cwd=self.child), "")
        self.assert_preserved(path)

    def test_unchanged_stat_cannot_hide_modified_bytes(self):
        self.git("config", "core.trustctime", "false")
        path = self.child / "tracked"
        old_time = 1_700_000_000
        os.utime(path, (old_time, old_time))
        self.git("update-index", "--refresh", cwd=self.child)
        path.write_bytes(b"privateX\n")
        os.utime(path, (old_time, old_time))
        self.assert_preserved(path)

    def test_failed_inventory_does_not_report_clean_or_missing(self):
        tools = self.base / "tools"
        tools.mkdir()
        self.env["ACTUAL_GIT"] = Path(shutil.which("git")).resolve().as_posix()
        shim = tools / "git"
        shim.write_bytes(
            b'#!/bin/sh\ncase "$*" in\n'
            b'  *"worktree list"*) "$ACTUAL_GIT" "$@"; echo inventory-failure >&2; exit 7;;\n'
            b'esac\nexec "$ACTUAL_GIT" "$@"\n'
        )
        shim.chmod(0o755)
        env = {"PATH": str(tools) + os.pathsep + self.env["PATH"]}
        result = self.helper("status", self.child, **env)
        self.assertIn("inventory-failure", result)
        self.assertNotIn("not registered", result)
        self.assert_preserved(self.child / "tracked", **env)

    def test_foreign_index(self):
        path = self.child / "tracked"
        path.write_bytes(b"work in the real index\n")
        self.git("add", "--", path.name, cwd=self.child)
        path.write_bytes(b"original\n")
        self.assert_preserved(path, GIT_INDEX_FILE=str(self.repo / ".git" / "index"))

    def test_clean_cherry_pick_still_in_progress(self):
        head = self.git("rev-parse", "HEAD", cwd=self.child).strip()
        self.git("update-ref", "CHERRY_PICK_HEAD", head, cwd=self.child)
        self.assert_preserved(self.child / "tracked")
        self.assertEqual(self.git("rev-parse", "CHERRY_PICK_HEAD", cwd=self.child).strip(), head)

    def test_path_ending_in_a_newline_cannot_select_its_prefix(self):
        self.helper("cleanup", str(self.child) + "\n")
        self.assertTrue((self.child / "tracked").is_file())

    def test_clean_linked_branch_retains_its_commit(self):
        self.git("switch", "-qc", "saved", cwd=self.child)
        self.git("commit", "--allow-empty", "-qm", "saved work", cwd=self.child)
        commit = self.git("rev-parse", "HEAD", cwd=self.child)
        self.helper("cleanup", self.child, success=True)
        self.assertFalse(self.child.exists())
        self.assertEqual(self.git("rev-parse", "refs/heads/saved"), commit)

    def test_nested_repository_hidden_by_tracked_files(self):
        nested = self.child / "src"
        nested.mkdir()
        (nested / "lib.rs").write_bytes(b"pub fn hello() {}\n")
        self.git("add", "--", "src/lib.rs", cwd=self.child)
        self.git("switch", "-qc", "contains-source", cwd=self.child)
        self.git("commit", "-qm", "source", cwd=self.child)
        self.git("init", "-q", "--template=", cwd=nested)
        self.git("add", "--", "lib.rs", cwd=nested)
        self.git("-c", "user.name=Nested", "-c", "user.email=nested@example.invalid",
                 "commit", "-qm", "nested history", cwd=nested)
        before = self.git("rev-parse", "HEAD", cwd=nested)
        self.assert_preserved(nested / "lib.rs")
        self.assertEqual(self.git("rev-parse", "HEAD", cwd=nested), before)

    def assert_private_ref_preserved(self, ref):
        self.git("commit", "--allow-empty", "-qm", "only private ref", cwd=self.child)
        before = self.git("rev-parse", "HEAD", cwd=self.child)
        self.git("update-ref", "--", ref, "HEAD", cwd=self.child)
        self.git("switch", "-q", "--detach", "HEAD^", cwd=self.child)
        self.assert_preserved(self.child / "tracked")
        saved = self.git("rev-parse", "--verify", "--end-of-options", ref, cwd=self.child)
        self.assertEqual(saved, before)

    def test_private_worktree_ref(self):
        self.assert_private_ref_preserved("refs/worktree/keep")

    def test_private_root_ref(self):
        self.assert_private_ref_preserved("SAVE_HEAD")

    def test_private_root_ref_without_head_suffix(self):
        self.assert_private_ref_preserved("SAVED")

    def test_private_root_ref_starting_with_underscore(self):
        self.assert_private_ref_preserved("_SAVED")

    def test_private_root_ref_starting_with_hyphen(self):
        self.assert_private_ref_preserved("-SAVED")

    def test_reftable_cannot_enumerate_all_private_refs(self):
        if "--ref-format" not in subprocess.run(
            ["git", "init", "-h"], cwd=self.repo, env=self.env,
            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=20,
        ).stdout:
            self.skipTest("Git predates reftable support")
        repo = self.base / "table"
        child = self.base / "linked table"
        self.git("init", "-q", "--template=", "--ref-format=reftable", repo)
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                 "commit", "--allow-empty", "-qm", "base", cwd=repo)
        self.git("worktree", "add", "-q", "--detach", child, cwd=repo)
        self.git("update-ref", "SAVED", "HEAD", cwd=child)
        shutil.copyfile(SCRIPT, repo / SCRIPT.name)
        self.assertIn("ref storage", self.helper("cleanup", child, cwd=repo))
        self.assertEqual(self.git("rev-parse", "SAVED", cwd=child),
                         self.git("rev-parse", "HEAD", cwd=repo))

    def gitdir(self):
        return Path(self.git("rev-parse", "--absolute-git-dir", cwd=self.child).strip())

    def test_notes_merge_in_progress(self):
        notes = self.gitdir() / "NOTES_MERGE_WORKTREE"
        notes.mkdir()
        (notes / "note").write_bytes(b"manual resolution")
        self.assert_preserved(notes / "note")

    def add_gitlink(self):
        # Adze has three optional Tree-sitter fixture submodules. Reproduce
        # their uninitialized layout without contacting another repository.
        gitlink = self.child / "fixtures" / "tree-sitter"
        gitlink.mkdir(parents=True)
        (self.child / ".gitmodules").write_text(
            '[submodule "demo"]\n\tpath = fixtures/tree-sitter\n\turl = ../unused\n',
            encoding="utf-8",
        )
        self.git("switch", "-qc", "has-fixtures", cwd=self.child)
        self.git("add", "--", ".gitmodules", cwd=self.child)
        commit = self.git("rev-parse", "HEAD", cwd=self.child).strip()
        self.git("update-index", "--add", "--cacheinfo", "160000", commit, "fixtures/tree-sitter",
                 cwd=self.child)
        self.git("commit", "-qm", "optional fixtures", cwd=self.child)
        return gitlink

    def test_clean_uninitialized_submodule(self):
        self.add_gitlink()
        self.helper("cleanup", self.child, success=True)
        self.assertFalse(self.child.exists())

    def test_local_files_inside_uninitialized_submodule(self):
        data = self.add_gitlink() / "notes"
        data.write_bytes(b"preserve\n")
        self.assert_preserved(data)

    def test_head_locked(self):
        lock = self.gitdir() / "HEAD.lock"
        lock.write_bytes(b"pending")
        self.assert_preserved(lock)

    def test_locked_worktree(self):
        self.git("worktree", "lock", self.child)
        self.assert_preserved(self.child / "tracked")

    def test_unreferenced_detached_head(self):
        self.git("commit", "--allow-empty", "-qm", "unpublished work", cwd=self.child)
        self.assert_preserved(self.child / "tracked")

    def test_symlink_does_not_select_another_checkout(self):
        if os.name == "nt":
            # A path below the requested worktree must not select its root.
            alias = self.child / "subdirectory"
            alias.mkdir()
        else:
            alias = self.base / "alias"
            alias.symlink_to(self.child, target_is_directory=True)
        self.helper("cleanup", alias)
        self.assertTrue((self.child / "tracked").is_file())

    def test_status_recognizes_relative_path_to_missing_worktree(self):
        moved = self.base / "unmounted"
        self.child.rename(moved)
        relative = ".././" + self.child.name
        status = self.helper("status", relative, success=True)
        self.assertIn("worktree state: registered in current git metadata", status)
        self.helper("cleanup", relative)
        self.assertIn(self.child.name, self.git("worktree", "list", "--porcelain", "-z"))
        self.assertTrue((moved / "tracked").is_file())

    def test_missing_component_does_not_select_registered_worktree(self):
        self.helper("cleanup", "../missing/../" + self.child.name)
        self.assertTrue((self.child / "tracked").is_file())

    def test_only_selected_clean_linked_worktree_is_removed(self):
        # A different entry is prunable immediately, but this operation must
        # leave its registration for the owner to inspect or repair.
        offline = self.base / "temporarily offline"
        self.git("worktree", "add", "-q", "--detach", offline)
        offline.rename(self.base / "not mounted")
        self.git("config", "gc.worktreePruneExpire", "now")
        self.helper("cleanup", "../" + self.child.name, success=True)
        self.assertFalse(self.child.exists())
        records = self.git("worktree", "list", "--porcelain", "-z")
        self.assertNotIn(self.child.name, records)
        self.assertIn(offline.name, records)
        self.assertTrue((self.repo / "tracked").is_file())


if __name__ == "__main__":
    unittest.main()
