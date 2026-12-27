"""Print source files as CPython parses them, in the format of `support/ast.rs`.

    python3 -I tests/cpython_ast.py FILE           print the tree
    python3 -I tests/cpython_ast.py --code         read a program from stdin
    python3 -I tests/cpython_ast.py --compare BIN FILE...
        compare each tree with the one that BIN prints. Build BIN with
        `cargo build -p adze-python --example ast --release`.

The files are only parsed, never run. CPython 3.13 or newer is required.
"""

import ast
import bisect
import collections
import io
import subprocess
import sys
import tokenize

SKIPPED_FIELDS = {"ctx", "type_comment", "type_ignores", "simple", "kind"}
STRINGS = (ast.JoinedStr, ast.Constant)
FSTRING_START = {
    getattr(tokenize, name)
    for name in ("FSTRING_START", "TSTRING_START")
    if hasattr(tokenize, name)
}
FSTRING_END = {
    getattr(tokenize, name)
    for name in ("FSTRING_END", "TSTRING_END")
    if hasattr(tokenize, name)
}


class Printer:
    def __init__(self, source):
        # `ast` counts lines by \n, \r\n and \r, as `tokenize` does here.
        self.lines = source.splitlines(keepends=True) if "\x0c" not in source else (
            [line + "\n" for line in source.split("\n")]
        )
        self.starts = [0]
        for line in self.lines:
            self.starts.append(self.starts[-1] + len(line))
        self.source = "".join(self.lines)
        self.tokens = [
            (token.type, self.offset(token.start), self.offset(token.end), token.string)
            for token in tokenize.generate_tokens(io.StringIO(self.source).readline)
            if token.type not in (tokenize.NL, tokenize.COMMENT, tokenize.NEWLINE,
                                  tokenize.INDENT, tokenize.DEDENT)
        ]
        self.token_starts = [token[1] for token in self.tokens]

    def offset(self, position):
        line, column = position
        return self.starts[min(line, len(self.starts)) - 1] + column

    def byte_offset(self, line, column):
        text = self.lines[line - 1].encode()[:column].decode()
        return self.starts[line - 1] + len(text)

    def span(self, node):
        return (
            self.byte_offset(node.lineno, node.col_offset),
            self.byte_offset(node.end_lineno, node.end_col_offset),
        )

    def print(self, value):
        if value is None:
            return "_"
        if isinstance(value, list):
            return "[" + " ".join(map(self.print, value)) + "]"
        if isinstance(value, ast.JoinedStr) or type(value).__name__ == "TemplateStr":
            fields = [v for v in value.values if not isinstance(v, ast.Constant)]
            return f"(JoinedStr {self.texts(value)} [{' '.join(map(self.field, fields))}])"
        if isinstance(value, ast.Constant):
            if isinstance(value.value, (str, bytes)):
                return f"(Constant {self.texts(value)})"
            if value.value in (None, True, False, ...) and not isinstance(
                value.value, (int, float, complex)
            ) or isinstance(value.value, bool):
                return f"(Constant {'...' if value.value is ... else value.value})"
            start, end = self.span(value)
            return f"(Constant {self.source[start:end]})"
        if isinstance(value, ast.MatchSingleton):
            return f"(MatchSingleton {value.value})"
        if isinstance(value, ast.AST):
            names = [name for name in value._fields if name not in SKIPPED_FIELDS]
            parts = [type(value).__name__]
            parts += [self.print(getattr(value, name)) for name in names]
            # Operators such as `Add` have no fields.
            if not names and isinstance(
                value, (ast.operator, ast.unaryop, ast.boolop, ast.cmpop)
            ):
                return parts[0]
            return "(" + " ".join(parts) + ")"
        return str(value)

    def field(self, value):
        conversion = "_" if value.conversion == -1 else chr(value.conversion)
        spec = value.format_spec
        if spec is not None:
            fields = [v for v in spec.values if not isinstance(v, ast.Constant)]
            spec = "[" + " ".join(map(self.field, fields)) + "]"
        return f"(FormattedValue {self.print(value.value)} {conversion} {spec or '_'})"

    def texts(self, node):
        """The source text of every literal piece inside `node`, in order."""
        start, end = self.span(node)
        index = bisect.bisect_left(self.token_starts, start)
        pieces = []
        while index < len(self.tokens) and self.tokens[index][1] < end:
            kind = self.tokens[index][0]
            if kind in FSTRING_START:
                index = self.formatted(index, pieces)
            else:
                if kind == tokenize.STRING:
                    pieces.append(self.tokens[index][3])
                index += 1
        return "[" + " ".join(pieces) + "]"

    def formatted(self, index, pieces):
        """Add the pieces of the f-string at `index`; return what follows it."""
        pieces.append(self.tokens[index][3])
        text_start = self.tokens[index][2]
        # One entry for each open field or bracket: is it a field, and are we
        # in its format specification?
        stack = []
        index += 1
        while True:
            kind, start, end, text = self.tokens[index]
            in_text = not stack or stack[-1] == "spec"
            if in_text and (kind in FSTRING_END or text in ("{", "}")
                            and kind == tokenize.OP):
                if start > text_start:
                    pieces.append(self.source[text_start:start])
            if kind in FSTRING_END and not stack:
                return index + 1
            if kind in FSTRING_START:
                index = self.formatted(index, [])
                continue
            if kind == tokenize.OP:
                if text == "{" and in_text:
                    stack.append("field")
                elif text in "([{":
                    stack.append("bracket")
                elif text in ")]}":
                    stack.pop()
                    if not stack or stack[-1] == "spec":
                        text_start = end
                elif text == ":" and stack[-1] == "field":
                    stack[-1] = "spec"
                    text_start = end
            elif text == "lambda" and stack and stack[-1] == "field":
                raise NotImplementedError("lambda in a field")
            index += 1


def render(source):
    tree = ast.parse(source)
    printer = Printer(source)
    return "\n".join(map(printer.print, tree.body))


def compare(binary, files):
    counts = collections.Counter()
    for start in range(0, len(files), 40):
        batch = files[start:start + 40]
        result = subprocess.run([binary, "--batch", *batch], capture_output=True)
        trees = result.stdout.decode().split("\x00")
        if result.returncode:
            print(f"{binary} failed after {batch[len(trees) - 1]}: "
                  f"{result.stderr.decode()[-300:]}")
        for path, actual in zip(batch, trees):
            try:
                with tokenize.open(path) as file:
                    expected = render(file.read())
            except (SyntaxError, UnicodeDecodeError, ValueError) as error:
                accepted = not actual.startswith("error: ")
                kind = "invalid but accepted" if accepted else "invalid and refused"
                counts[kind] += 1
                if accepted:
                    print(f"{kind}: {path}: {error}")
                continue
            if actual == expected:
                counts["identical"] += 1
            elif actual.startswith("error: "):
                counts["refused"] += 1
                print(f"refused: {path}: {actual}")
            else:
                counts["different"] += 1
                at = next((i for i, (a, b) in enumerate(zip(actual, expected)) if a != b),
                          min(len(actual), len(expected)))
                low = max(0, at - 80)
                print(f"different: {path}\n  adze    {actual[low:at + 80]!r}"
                      f"\n  cpython {expected[low:at + 80]!r}")
    print(dict(counts))
    return counts["refused"] + counts["different"] > 0


if __name__ == "__main__":
    sys.setrecursionlimit(20_000)
    match sys.argv[1:]:
        case ["--compare", binary, *files]:
            sys.exit(compare(binary, files))
        case ["--code"]:
            print(render(sys.stdin.read()))
        case [path]:
            with tokenize.open(path) as file:
                print(render(file.read()))
        case _:
            sys.exit(__doc__)
