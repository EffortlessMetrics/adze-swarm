#!/usr/bin/env python3
"""Check the Adze book's inline links and source includes without a build or network."""

from pathlib import Path
import re
import sys
from urllib.parse import unquote, urlsplit


SOURCE = "https://github.com/EffortlessMetrics/adze-swarm/"
REPOSITORY = urlsplit(SOURCE)
INCLUDE = re.compile(
    r"(?:\{\{\s+|(?<!\\)\{\{)#(include|rustdoc_include|playground|playpen)\s+([^\s}]+)[^}]*\}\}"
)
# Match the destination even if the link text started on the previous line.
# The book's SUMMARY uses a single link per line, optionally in a nested list.
CHAPTER = re.compile(r"\s*(?:(?:[-+*]|\d+[.)])\s+)?\[[^\]]*")
LINK = re.compile(
    r"\]\(\s*(?:<(?P<bracketed>[^<>]+)>|(?P<plain>(?:[^()\s<>]|\([^()]*\))+))"
    r"""(?:\s+(?:"[^"]*"|'[^']*'|\([^()]*\)))?\s*\)"""
)
CODE = re.compile(r"`+[^`]+`+")
COMMENT = re.compile(r"`+[^`]+`+|<!--")
ASCII_LOWER = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ", "abcdefghijklmnopqrstuvwxyz")


def prose(text):
    """Skip fences and HTML comments when looking for links and headings."""
    fence = ""
    comment = False
    for number, line in enumerate(text.splitlines(), 1):
        if fence:
            if not line.startswith((" " * 4, "\t")):
                marker = line.strip()
                if len(marker) >= len(fence) and set(marker) == {fence[0]}:
                    fence = ""
            continue
        if not comment and (match := re.match(r" {0,3}(`{3,}|~{3,})", line)):
            fence = match[1]
            continue
        visible = ""
        while line:
            if comment:
                _, end, line = line.partition("-->")
                comment = not end
            elif match := COMMENT.search(line):
                visible += line[:match.start()]
                comment = match[0] == "<!--"
                if not comment:
                    visible += match[0]
                line = line[match.end():]
            else:
                visible += line
                break
        if visible:
            yield number, visible


def links(text):
    for number, line in prose(text):
        line = CODE.sub("", line)
        for match in LINK.finditer(line):
            yield number, match["bracketed"] or match["plain"]


def headings(text, *, checkout):
    """The plain Markdown headings and explicit IDs used by this book."""
    result = set()
    for _, line in prose(text):
        result.update(re.findall(r'<[^>]*\s(?:id|name)="([^"]+)"', CODE.sub("", line)))
        if match := re.match(r" {0,3}#{1,6}\s+(.+)", line):
            # mdBook 0.4 recognizes closing hashes after spaces, not tabs.
            closing = r"(?:^|[ \t]+)#+[ \t]*$" if checkout else r"(?:^| +)#+ *$"
            title = re.sub(closing, "", match[1])
            title = re.sub(r"\[([^]]+)\]\([^)]+\)", r"\1", title)
            title = re.sub(r"<[^>]+>", "", title).strip()
            # mdBook 0.4 normalizes only ASCII case, unlike GitHub.
            title = title.lower() if checkout else title.lstrip("#").strip().translate(ASCII_LOWER)
            slug = re.sub(r"[^\w\s-]", "", title)
            slug = re.sub(r"\s", "-", slug)
            name = slug
            suffix = 1
            while name in result:
                name = f"{slug}-{suffix}"
                suffix += 1
            result.add(name)
    return result


def excerpt(text, region):
    if not region:
        return text
    lines = text.splitlines()
    if re.fullmatch(r"\d+|\d*:\d*", region):
        left, colon, right = region.partition(":")
        start = int(left or "1")
        end = int(right or len(lines)) if colon else start
        if not 1 <= start <= end <= len(lines):
            raise ValueError(f"invalid line range {region}")
        return "\n".join(lines[start - 1:end])
    if not re.fullmatch(r"[\w-]+", region):
        raise ValueError(f"invalid anchor {region}")
    marker = re.compile(r"\bANCHOR(_END)?:\s*" + re.escape(region) + r"(?=\s|$)")
    hits = [(i, m[1]) for i, line in enumerate(lines) if (m := marker.search(line))]
    if len(hits) != 2 or hits[0][1] or not hits[1][1]:
        raise ValueError(f"expected one ANCHOR and ANCHOR_END pair for {region}")
    return "\n".join(lines[hits[0][0] + 1:hits[1][0]])


class Book:
    def __init__(self, root):
        self.root = root.resolve()
        self.src = self.root / "book/src"
        self.pages = {}
        self.expanded = set()
        self.errors = []
        self.includes = self.local = self.checkout = 0

    def target(self, path):
        resolved = path.resolve()
        if not resolved.is_relative_to(self.root):
            raise ValueError("outside the checkout")
        return resolved

    def expand(self, path, text, stack=()):
        def replace(match):
            kind, raw = match.groups()
            name, region = raw, ""
            if kind in ("include", "rustdoc_include"):
                name, _, region = raw.partition(":")
            try:
                target = self.target(path.parent / name)
                if not target.is_file():
                    raise ValueError("missing include file")
                if target in (*stack, path):
                    raise ValueError("recursive include")
                part = excerpt(target.read_text(encoding="utf-8"), region)
                if not part.strip():
                    raise ValueError("empty excerpt")
                self.includes += 1
                return self.expand(target, part, (*stack, path))
            except (OSError, ValueError, RuntimeError) as error:
                line = text.count("\n", 0, match.start()) + 1
                self.errors.append(f"{path.relative_to(self.root)}:{line}: include {raw}: {error}")
                return ""

        return INCLUDE.sub(replace, text)

    def check_link(self, page, href):
        parts = urlsplit(href)
        # GitHub ignores case in the owner and repository, not the ref or path.
        source = parts.path[len(REPOSITORY.path):]
        checkout = (
            parts.scheme in ("", "http", "https")
            and parts.hostname == REPOSITORY.hostname
            and parts.port in (None, 80 if parts.scheme == "http" else 443)
            and parts.path.lower().startswith(REPOSITORY.path.lower())
            and source.startswith(("blob/main/", "tree/main/"))
        )
        if checkout:
            kind, _, name = source.split("/", 2)
            target = self.target(self.root / unquote(name))
            if kind == "blob" and not target.is_file():
                raise ValueError("missing checkout blob")
            if kind == "tree" and not target.is_dir():
                raise ValueError("missing checkout tree")
            self.checkout += 1
        elif parts.scheme or parts.netloc:
            return
        else:
            target = self.target(page.parent / unquote(parts.path)) if parts.path else page
            if target.suffix == ".md" and target not in self.pages:
                raise ValueError("chapter missing from book/src/SUMMARY.md")
            if not target.is_relative_to(self.src) or not target.is_file():
                raise ValueError("missing file in book/src")
            self.local += 1

        if parts.fragment and target.suffix == ".md":
            text = target.read_text(encoding="utf-8") if checkout else self.pages[target]
            if unquote(parts.fragment) not in headings(text, checkout=checkout):
                raise ValueError(f"missing heading #{parts.fragment}")

    def check(self):
        summary = self.target(self.src / "SUMMARY.md")
        contents = summary.read_text(encoding="utf-8")
        # Inspect the whole entry. A missing closing parenthesis must not
        # silently remove a chapter from the list of pages we check.
        for number, line in prose(contents):
            line = line.strip()
            if not line or re.fullmatch(r"#{1,6}(?:\s.*)?|-{3,}", line):
                continue
            # A Rust attribute in a code span can contain a closing bracket.
            # Keep offsets intact so we still validate the original destination.
            masked = CODE.sub(lambda m: "x" * len(m[0]), line)
            label = CHAPTER.match(masked)
            link = LINK.fullmatch(line, label.end()) if label else None
            if not link:
                self.errors.append(
                    f"book/src/SUMMARY.md:{number}: expected a chapter link on its own line"
                )
                continue
            href = link["bracketed"] or link["plain"]
            try:
                parts = urlsplit(href)
                if parts.scheme or parts.netloc or parts.path != href:
                    raise ValueError("expected a plain chapter path")
                page = self.target(self.src / href.replace("%20", " "))
                if not page.is_relative_to(self.src):
                    raise ValueError("chapter outside book/src")
                if page == summary:
                    raise ValueError("SUMMARY.md cannot be a chapter")
                if page in self.pages:
                    raise ValueError("duplicate chapter")
                if not page.is_file():
                    raise ValueError("missing chapter file")
                raw = page.read_text(encoding="utf-8")
                if INCLUDE.search(raw):
                    self.expanded.add(page)
                self.pages[page] = self.expand(page, raw)
            except (OSError, ValueError, RuntimeError) as error:
                self.errors.append(f"book/src/SUMMARY.md:{number}: {href}: {error}")

        if not self.pages:
            self.errors.append("book/src/SUMMARY.md: no chapters found")
        for page, text in [(summary, contents), *self.pages.items()]:
            for number, href in links(text):
                try:
                    self.check_link(page, href)
                except (OSError, ValueError, RuntimeError) as error:
                    where = f"{page.relative_to(self.root)}:{number}"
                    if page in self.expanded:
                        where += " (expanded)"
                    self.errors.append(f"{where}: {href}: {error}")


def main(root):
    book = Book(root)
    try:
        book.check()
    except (OSError, ValueError, RuntimeError) as error:
        print(f"book/src/SUMMARY.md: {error}", file=sys.stderr)
        return 1
    for message in book.errors:
        print(message, file=sys.stderr)
    if book.errors:
        return 1
    print(f"Book sources: {len(book.pages)} chapters, {book.includes} includes, "
          f"{book.local} internal links, {book.checkout} checkout links")
    return 0


if __name__ == "__main__":
    sys.exit(main(Path(__file__).resolve().parents[1]))
