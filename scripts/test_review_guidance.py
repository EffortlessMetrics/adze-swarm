#!/usr/bin/env python3
"""Offline smoke checks for Adze's active review instructions (#1029)."""
import os
import re
import shlex
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
DIRECTED = ROOT / ".agents/skills/adze-directed-review/SKILL.md"
VERIFY = ROOT / "docs/reference/verification.md"
PROFILES = [
    *ROOT.glob(".agents/skills/*/SKILL.md"),
    ROOT / ".claude/skills/adze-repo-boundaries/SKILL.md",
    ROOT / ".factory/skills/review-guidelines/SKILL.md",
    *ROOT.glob(".github/agents/*.agent.md"),
    *ROOT.glob(".claude/agents/*.md"),
]
ENTRYPOINTS = [
    ROOT / "AGENTS.md",
    VERIFY,
    ROOT / "docs/reference/PUBLISH_CHECKLIST.md",
    ROOT / "CLAUDE.md",
    ROOT / "CONTRIBUTING.md",
    ROOT / "QUICK_REFERENCE.md",
    ROOT / "docs/DEVELOPER_GUIDE.md",
    ROOT / "docs/reference/adze-swarm-operating-model.md",
    ROOT / ".github/copilot-instructions.md",
    ROOT / ".factory/rules/droid-review.md",
    *PROFILES,
]


def conflicts(text):
    """Catch known regressions in live guidance, excluding historical receipts."""
    text = " ".join(text.split())
    if ("Rust Small Result" in text) != ("Product Proof Result" in text):
        yield "only one required context"
    text = text.lower()
    for phrase in (
        "msrv 1.92",
        "no ci available",
        "no ci checks available",
        "ci/actions disabled",
        "no ci/actions",
        "gh pr merge <number>",
        "push early as draft pr",
        "still qualifies non-draft prs",
    ):
        if phrase in text:
            yield phrase


class ReviewGuidance(unittest.TestCase):
    def test_profile_headers(self):
        # Check delimiters and discovery fields. This is not a full YAML parser.
        for path in PROFILES:
            with self.subTest(path=path):
                name = (path.parent.name if path.name == "SKILL.md"
                        else path.stem.removesuffix(".agent"))
                text = path.read_text(encoding="utf-8")
                header = re.match(r"---\n(.*?)\n---\n", text, re.S)
                self.assertIsNotNone(header)
                self.assertIn(f"name: {name}", header[1].splitlines())
                description = re.search(r"(?m)^description: (\S.*)$", header[1])
                self.assertIsNotNone(description)
                if not description[1].startswith(("'", '"')):
                    self.assertNotIn(": ", description[1], "quote descriptions containing ': '")

    def test_review_entrypoints_link_to_shared_questions(self):
        for path in (
            ROOT / "AGENTS.md",
            ROOT / ".github/agents/gatekeeper-merge-or-dispose.agent.md",
            ROOT / ".claude/agents/pr-merger.md",
            ROOT / ".factory/skills/review-guidelines/SKILL.md",
        ):
            with self.subTest(path=path):
                self.assertIn(DIRECTED.relative_to(ROOT).as_posix(), path.read_text(encoding="utf-8"))

    def test_specialists_keep_review_and_reproduction_connected(self):
        for name in ("adze-rust-verification", "adze-release-evidence"):
            skill = DIRECTED.parent.parent / name / "SKILL.md"
            with self.subTest(name=name):
                for entry in (DIRECTED, ROOT / "AGENTS.md"):
                    self.assertIn(f"{name}/SKILL.md", entry.read_text(encoding="utf-8"))
                text = skill.read_text(encoding="utf-8")
                self.assertIn("adze-directed-review/SKILL.md", text)
                self.assertIn("docs/reference/verification.md", text)

    def test_documented_lint_matches_supported_selection(self):
        script = (ROOT / "scripts/ci-supported.sh").read_text(encoding="utf-8")
        packages = re.search(r"(?ms)^supported_crates=\((.*?)^\)", script)
        self.assertIsNotNone(packages)
        prefix = 'cargo clippy "${supported_crates[@]}"'
        command = next(line for line in map(str.strip, script.splitlines()) if line.startswith(prefix))
        expected = ["cargo", "clippy", *shlex.split(packages[1]),
                    *shlex.split(command[len(prefix):])]
        text = VERIFY.read_text(encoding="utf-8").replace("\\\n", " ")
        documented = [shlex.split(line) for line in text.splitlines()
                      if line.startswith("cargo clippy ")]
        self.assertEqual(documented, [expected])
        self.assertIn("--all-targets", expected)

    def test_quick_reference_previews_the_current_release(self):
        # Check the copyable example and its recipe without running release commands.
        manifest = (ROOT / "cli/Cargo.toml").read_text(encoding="utf-8")
        version = re.search(r'(?m)^version = "([^"]+)"$', manifest)
        self.assertIsNotNone(version)
        guide = (ROOT / "QUICK_REFERENCE.md").read_text(encoding="utf-8")
        section = guide.split("## Inspect a release candidate\n", 1)[1].split("\n## ", 1)[0]
        examples = re.findall(r"(?ms)^```(?:sh|bash)\n(.*?)^```[ \t]*$", section)
        self.assertEqual([[
            "just check-release-graph",
            "just print-release-graph",
            f"just verify-local-release-install {version[1]}",
        ]], [block.splitlines() for block in examples])
        recipes = (ROOT / "justfile").read_text(encoding="utf-8")
        preview = re.search(
            r"(?m)^verify-local-release-install version:\n((?:[ \t]+[^\n]+\n)+)", recipes,
        )
        self.assertIsNotNone(preview)
        self.assertEqual(preview[1].split(), [
            "cargo", "run", "-q", "-p", "xtask", "--", "verify-local-release-install",
            "--version", "{{version}}", "--dry-run",
        ])

    def test_local_links(self):
        for path in ENTRYPOINTS:
            for url in re.findall(r"\]\(([^)\s]+)\)", path.read_text(encoding="utf-8")):
                if "://" not in url and not url.startswith("#"):
                    with self.subTest(path=path, link=url):
                        self.assertTrue((path.parent / url.split("#")[0]).exists())

    def test_verification_section_links(self):
        # The guide uses plain, unique headings. The section links should
        # take a reviewer to the actual recipe even after a heading edit.
        guide = VERIFY.read_text(encoding="utf-8")
        anchors = {"-".join(title.lower().split())
                   for title in re.findall(r"(?m)^#{2,3} (.+)$", guide)}
        for path in ENTRYPOINTS:
            links = re.findall(r"\]\(([^)\s]*verification\.md#([^)\s]+))\)",
                               path.read_text(encoding="utf-8"))
            for link, anchor in links:
                if (path.parent / link.split("#")[0]).resolve() == VERIFY:
                    with self.subTest(path=path, link=link):
                        self.assertIn(anchor, anchors)

    @unittest.skipUnless(os.name == "posix" and shutil.which("make"), "needs POSIX sh and make")
    def test_make_and_pre_push_lint_commands(self):
        # Exercise the real recipes in a disposable checkout. Stand-ins avoid
        # recursively starting just check-dev-tools or linting this workspace.
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "temp files").mkdir()
            for name in ("Makefile", "scripts/just-ensure-tmpdir.sh", "hooks/pre-push.sample"):
                (root / name).parent.mkdir(exist_ok=True)
                shutil.copyfile(ROOT / name, root / name)
            for tool in ("just", "cargo"):
                exe = root / tool
                exe.write_text(
                    '#!/bin/sh\n'
                    'echo "$*" > call\n'
                    'echo "$JUST_TEMPDIR" > directory\n'
                    'exit "${RESULT:-0}"\n',
                    encoding="utf-8",
                )
                exe.chmod(0o755)

            def run(*args, **overrides):
                env = {
                    "PATH": os.pathsep.join((str(root), os.defpath)),
                    "HOME": str(root),
                    "XDG_RUNTIME_DIR": str(root / "missing"),
                    "TMPDIR": str(root / "temp files"),
                    **overrides,
                }
                (root / "call").unlink(missing_ok=True)
                return subprocess.run(args, cwd=root, env=env, capture_output=True, text=True,
                                      timeout=20, check=False)

            make = [shutil.which("make"), "SHELL=/bin/sh"]
            lint = run(*make, "lint-fast")
            self.assertEqual(lint.returncode, 0, lint.stderr)
            self.assertEqual((root / "call").read_text(), "xtask lint --fast --changed-only\n")
            for path in (None, root / "explicit dir"):
                options = {"JUST_TEMPDIR": str(path)} if path else {}
                result = run(*make, "just-check-dev-tools", **options)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual((root / "call").read_text(), "check-dev-tools\n")
                selected = path or root / "temp files"
                self.assertTrue(selected.is_dir())
                self.assertEqual((root / "directory").read_text(), f"{selected}\n")
            self.assertNotEqual(run(*make, "just-check-dev-tools", RESULT="23").returncode, 0)
            invalid = run(*make, "just-check-dev-tools", JUST_TEMPDIR=str(root / "Makefile"))
            self.assertNotEqual(invalid.returncode, 0)
            self.assertFalse((root / "call").exists())

            hook = ["/bin/sh", "hooks/pre-push.sample"]
            self.assertEqual(run(*hook).returncode, 0)
            failure = run(*hook, RESULT="17")
            self.assertEqual(failure.returncode, 1)
            self.assertEqual((root / "call").read_text(), "xtask lint --fast --since origin/main\n")
            self.assertIn("cargo xtask lint --fast --fix --since origin/main", failure.stderr)

    def test_contributor_scripts_and_badge_keep_lf_on_checkout(self):
        # On Git for Windows a clean index can still yield a broken shebang
        # or a byte-different badge. Exercise checkout, not just check-attr.
        paths = [
            ".githooks/pre-commit", ".githooks/pre-push", ".githooks/install.sh",
            "hooks/pre-push.sample", "scripts/cleanup-worktrees.sh",
            "scripts/lib/required-test-output.sh", "scripts/ci/pr-plan.py",
            "scripts/prepare-starter-vendor.py", "scripts/process-utils.js",
            "badges/ripr-plus.json",
        ]
        with tempfile.TemporaryDirectory(prefix="adze eol ") as tmp:
            root = Path(tmp)
            env = {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")}
            env.update(GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL=os.devnull)

            def git(*args):
                subprocess.run(
                    ["git", "-c", "core.autocrlf=true", "-c", "core.attributesFile=" + os.devnull,
                     *args], cwd=root, env=env, check=True, capture_output=True, timeout=20,
                )

            git("init", "-q", "--template=")
            shutil.copyfile(ROOT / ".gitattributes", root / ".gitattributes")
            expected = {}
            for name in paths:
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                expected[name] = (ROOT / name).read_bytes().replace(b"\r\n", b"\n")
                self.assertIn(b"\n", expected[name])
                path.write_bytes(expected[name])
            (root / "control.txt").write_bytes(b"one\ntwo\n")
            git("add", "--", ".gitattributes", "control.txt", *paths)
            for name in [*paths, "control.txt"]:
                (root / name).unlink()
            git("checkout-index", "--all")
            self.assertEqual((root / "control.txt").read_bytes(), b"one\r\ntwo\r\n")
            for name in paths:
                with self.subTest(name=name):
                    self.assertEqual((root / name).read_bytes(), expected[name])

    def test_active_guidance(self):
        for path in ENTRYPOINTS:
            with self.subTest(path=path):
                self.assertEqual(list(conflicts(path.read_text(encoding="utf-8"))), [])

    def test_obsolete_guidance_is_detected(self):
        for line in (
            "No CI checks available", "CI/Actions disabled", "MSRV 1.92.0",
            "Merge when Rust Small Result is green", "gh pr merge <number> --squash",
            "Push early as Draft PR", "#1070 still qualifies\nnon-draft PRs",
        ):
            with self.subTest(line=line):
                self.assertTrue(list(conflicts(line)))


if __name__ == "__main__":
    unittest.main()
