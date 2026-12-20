#!/usr/bin/env python3
"""Exercise book navigation with tiny source trees and no external programs."""

from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest

import check_book


class BookSources(unittest.TestCase):
    def setUp(self):
        tmp = TemporaryDirectory(prefix="adze book ")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.src = self.root / "book/src"
        self.src.mkdir(parents=True)
        self.summary = self.src / "SUMMARY.md"
        self.summary.write_text("[Start](intro.md)\n- [API](api.md)\n", encoding="utf-8")
        self.page = self.src / "intro.md"
        (self.src / "api.md").write_text("# Call `parse`\n", encoding="utf-8")
        self.example = self.root / "demo.rs"
        self.example.write_text("// ANCHOR: sample\nfn main() {}\n// ANCHOR_END: sample\n",
                                encoding="utf-8")

    def check(self, text, *errors):
        self.page.write_text(text, encoding="utf-8")
        out, err = StringIO(), StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            result = check_book.main(self.root)
        self.assertEqual(result, int(bool(errors)), err.getvalue())
        if errors:
            self.assertEqual(out.getvalue(), "")
            for message in errors:
                self.assertIn(message, err.getvalue())
        else:
            self.assertEqual(err.getvalue(), "")
            self.assertIn("2 chapters", out.getvalue())
        return out.getvalue()

    def test_chapters_headings_and_source_anchors(self):
        out = self.check(
            "# Démo\n[here](#d%C3%A9mo) [next](api.md#call-parse)\n"
            "```rust\n{{#include ../../demo.rs:sample}}\n```\n"
            f"[source]({check_book.SOURCE}blob/main/demo.rs)\n"
            f"[folder]({check_book.SOURCE}tree/main/book)\n"
        )
        self.assertIn("1 includes, 4 internal links, 2 checkout links", out)

    def test_no_chapters_or_missing_summary_is_an_error(self):
        self.summary.write_text("# Contents\n", encoding="utf-8")
        self.check("", "no chapters found")
        self.summary.unlink()
        self.check("", "book/src/SUMMARY.md")

    def test_missing_chapter_and_unlisted_page(self):
        self.summary.write_text("[Start](intro.md)\n- [Gone](lost.md)\n", encoding="utf-8")
        self.check("[API](api.md)", "lost.md", "chapter missing from book/src/SUMMARY.md")

    def test_links_in_examples_are_not_navigation(self):
        self.check(
            "`[bad](bad.md)` [API](api.md)\n"
            "````md\n```\n[bad](bad.md)\n```\n````\n"
            "~~~md\n[bad](bad.md)\n~~~\n"
            "[remote](https://example.org/unavailable)\n"
        )
        self.check("```\n# Example\n```\n[jump](#example)", "missing heading #example")

    def test_diagnostics_include_each_location(self):
        self.check(
            "[a](api.md#lost)\n"
            f"[b]({check_book.SOURCE}blob/main/absent.rs)\n",
            "intro.md:1: api.md#lost", "intro.md:2:", "missing checkout blob",
        )

    def test_checkout_links_use_the_current_source(self):
        link = f"[API]({check_book.SOURCE}blob/main/book/src/api.md#call-parse)"
        self.check(link)
        (self.src / "api.md").write_text("# New heading", encoding="utf-8")
        self.check(link, "missing heading #call-parse")
        self.check(f"[wrong]({check_book.SOURCE}tree/main/demo.rs)", "missing checkout tree")

    def test_titled_and_angle_bracket_links(self):
        (self.src / "name (1).png").write_bytes(b"image")
        self.check(
            '[start](<api.md#call-parse> "Go") [asset](<name (1).png>)\n'
            "[next](api.md 'Call') [page](api.md (See API))\n"
        )
        self.check('[bad](../../../outside.md "more")', "outside the checkout")
        self.summary.write_text('- [Lost](lost.md "New page")', encoding="utf-8")
        self.check("", "lost.md", "no chapters found")

    def test_summary_is_navigation_only(self):
        self.check("[return](SUMMARY.md)", "chapter missing from book/src/SUMMARY.md")
        self.summary.write_text("[Loop](SUMMARY.md)\n", encoding="utf-8")
        self.check("", "SUMMARY.md", "no chapters found")

    def test_summary_requires_distinct_chapter_files(self):
        for href, error in [("intro.md", "duplicate chapter"), ("./intro.md", "duplicate chapter"),
                            ("api.md#call-parse", "plain chapter path"), ("api.md?v", "plain chapter path")]:
            with self.subTest(href=href):
                self.summary.write_text(f"[Start](intro.md)\n- [API]({href})\n", encoding="utf-8")
                self.check("", error)

    def test_wrapped_link_labels_still_check_the_destination(self):
        self.check("See [more\nhere](api.md#call-parse)")
        self.check("See [more\nhere](lost.md)", "intro.md:2: lost.md")
        self.check("[![badge](missing.png)](absent.md)", "missing.png", "absent.md")

    def test_summary_rejects_malformed_entries_even_without_incoming_links(self):
        for entry in ("- [API](api.md", "- [API]()", "- [API]", "[API](api.md) trailing",
                      "1. [API](api.md) [Again](intro.md)", "- [API](api.md) `note`", "- API"):
            with self.subTest(entry=entry):
                self.summary.write_text(f"[Start](intro.md)\n{entry}\n", encoding="utf-8")
                self.check("", "book/src/SUMMARY.md:2:", "expected a chapter link")
        self.summary.write_text(
            "# Part\n\n[Start](intro.md)\n---\n  1. [Use `#[adze::language]`](api.md) <!-- ok -->\n",
            encoding="utf-8",
        )
        self.check("")

    def test_checkout_names_ignore_case_but_paths_and_branches_do_not(self):
        base = "https://GitHub.com/effortlessmetrics/ADZE-SWARM/"
        out = self.check(f"[demo]({base}blob/main/demo.rs) [folder]({base}tree/main/book)\n"
                         f"[other]({base}blob/Main/gone.rs) [elsewhere](https://elsewhere.org/x)")
        self.assertIn("2 checkout links", out)
        self.check(f"[gone]({base}blob/main/gone.rs)", "missing checkout blob")
        self.check("[port](https://github.com:443/effortlessmetrics/adze-swarm/blob/main/gone.rs)",
                   "missing checkout blob")
        self.check(f"[tree]({base}tree/main/demo.rs)", "missing checkout tree")
        self.check(f"[gone]({check_book.SOURCE.lower()}blob/main/gone.rs)", "missing checkout blob")
        self.check(f"[gone](//github.com/EffortlessMetrics/adze-swarm/blob/main/gone.rs)",
                   "missing checkout blob")

    def test_optional_closing_hashes_in_headings(self):
        self.check("# First Title ###\n[here](#first-title)\n## First Title  #  \n[next](#first-title-1)")
        self.check("## ### Prefix\n[here](#prefix)")
        self.check("# Separator\t#\n[tab](#separator-)\n## C#\n[hash](#c)")
        self.check("# First Title ###\n[missing](#first-title-)", "missing heading #first-title-")
        (self.src / "api.md").write_text("# Call `parse` ##\n", encoding="utf-8")
        self.check(f"[API]({check_book.SOURCE}blob/main/book/src/api.md#call-parse)")

    def test_chapter_entries_are_links_not_images(self):
        self.summary.write_text("[Start](intro.md)\n- ![API](api.md)", encoding="utf-8")
        self.check("[api](api.md)", "expected a chapter link", "chapter missing from book/src/SUMMARY.md")

    def test_encoded_space_in_chapter_path(self):
        (self.src / "api.md").rename(self.src / "more info.md")
        self.summary.write_text("[Start](intro.md)\n- [More](more%20info.md)", encoding="utf-8")
        self.check("[here](more%20info.md#call-parse)")

    def test_comments_cannot_register_chapters_or_headings(self):
        self.check(
            "# Title\n<!-- [broken](lost.md) --> [here](#title)\n"
            "<!--\n# Hidden\n-->\n[hidden](#hidden)", "missing heading #hidden",
        )
        for comment in ("<!-- - [API](api.md) -->", "<!--\n- [API](api.md)\n-->"):
            with self.subTest(comment=comment):
                self.summary.write_text("[Start](intro.md)\n" + comment, encoding="utf-8")
                self.check("[api](api.md)", "chapter missing from book/src/SUMMARY.md")

    def test_comment_boundaries_preserve_real_navigation(self):
        self.check("<!-- hidden --> [bad](lost.md)", "lost.md")
        self.check("<!--\n```\n--> [bad](lost.md)", "lost.md")
        self.check("Use `<!--` to start a comment.\n[bad](lost.md)", "lost.md")

    def test_checkout_and_rendered_page_use_different_headings(self):
        (self.src / "api.md").write_text("{{#include intro-snippet.md}}", encoding="utf-8")
        (self.src / "intro-snippet.md").write_text("# Included\n", encoding="utf-8")
        self.check("[rendered](api.md#included)")
        self.check(f"[raw]({check_book.SOURCE}blob/main/book/src/api.md#included)",
                   "missing heading #included")

    def test_plain_headings_and_explicit_ids(self):
        self.check('# Éxample\n[here](#Éxample)\n<a id="original"></a>\n[link](#original)')
        self.check('Use `id="hidden"` and [link](#hidden)', "missing heading #hidden")
        self.check('<!-- <a id="secret"></a> -->\n[link](#secret)', "missing heading #secret")

    def test_include_syntax_matches_mdbook(self):
        self.check(r"\{{#include no-such-file.rs}}")
        self.check(r"\{{ #include ../../../outside.rs}}", "outside the checkout")
        self.check("{{ #include ../../../outside.rs}}", "outside the checkout")
        self.check("{{ #rustdoc_include ../missing.rs}}", "missing include file")
        self.check("{{#playground ../../../outside.rs editable}}", "outside the checkout")
        self.check("{{#playpen ../../../outside.rs}}", "outside the checkout")
        self.example.write_text("// ANCHOR: bad.name\none\n// ANCHOR_END: bad.name", encoding="utf-8")
        self.check("{{#include ../../demo.rs:bad.name}}", "invalid anchor")

    def test_include_inside_a_fence_still_needs_real_content(self):
        self.check("```rust\n{{#include ../../missing.rs}}\n```", "intro.md:2: include", "missing.rs")
        for source, error in [
            ("// ANCHOR: sample\n", "expected one ANCHOR"),
            ("// ANCHOR: sample\n  \n// ANCHOR_END: sample\n", "empty excerpt"),
            (self.example.read_text(encoding="utf-8") * 2, "expected one ANCHOR"),
        ]:
            with self.subTest(source=source):
                self.example.write_text(source, encoding="utf-8")
                self.check("{{#include ../../demo.rs:sample}}", error)

    def test_images_exist_in_the_book_source_directory(self):
        (self.src / "dot.svg").write_text("<svg/>", encoding="utf-8")
        self.check("![diagram](dot.svg)")
        self.check("![diagram](absent.svg)", "missing file in book/src")
        self.check("[outside](../../demo.rs)", "missing file in book/src")

    def test_nested_includes_and_line_ranges(self):
        (self.src / "inner.md").write_text("{{#include ../../demo.rs:2:3}}", encoding="utf-8")
        out = self.check("{{#include inner.md}}")
        self.assertIn("2 includes", out)
        self.check("{{#include ../../demo.rs:4}}", "invalid line range")
        self.check("{{#include intro.md}}", "recursive include")

    def test_links_in_included_markdown_are_checked_in_context(self):
        (self.src / "section.md").write_text(
            "# Included\n[next](api.md)\n", encoding="utf-8",
        )
        self.check("[here](#included)\n{{#include section.md}}")
        (self.src / "section.md").write_text("[bad](gone.md)", encoding="utf-8")
        self.check("{{#include section.md}}", "intro.md:1 (expanded)", "gone.md")

    def test_paths_must_stay_inside_the_checkout(self):
        self.check("{{#include ../../../outside.rs}}", "outside the checkout")
        self.check("[outside](../../../outside.md)", "outside the checkout")


if __name__ == "__main__":
    unittest.main()
