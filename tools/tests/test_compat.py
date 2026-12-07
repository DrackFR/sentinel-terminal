"""Standard-library-only and Python 3.10 source compatibility of the generator."""

from __future__ import annotations

import ast
import io
import sys
import token
import tokenize
import unittest
from pathlib import Path

import support

SOURCES = sorted((support.TOOLS / "dashboard").glob("*.py")) + [support.TOOLS / "sentinel_progress.py"]
LOCAL_PACKAGES = {"dashboard"}


def fstring_violations(source: str) -> list[str]:
    """PEP 701 constructs (3.12+) that Python 3.10/3.11 reject: a string literal inside an
    f-string replacement field reusing an enclosing quote character, or containing a backslash."""
    problems: list[str] = []
    stack: list[str] = []
    for tok in tokenize.generate_tokens(io.StringIO(source).readline):
        kind = tok.type
        if kind == getattr(token, "FSTRING_START", -1):
            quote = tok.string.lstrip("rRbBfFuU")[0]
            if quote in stack:
                problems.append(f"line {tok.start[0]}: nested f-string reuses enclosing quote {quote}")
            stack.append(quote)
        elif kind == getattr(token, "FSTRING_END", -1):
            stack.pop()
        elif kind == token.STRING and stack:
            quote = tok.string.lstrip("rRbBfFuU")[0]
            if quote in stack:
                problems.append(f"line {tok.start[0]}: string inside f-string reuses enclosing quote {quote}")
            if "\\" in tok.string:
                problems.append(f"line {tok.start[0]}: backslash inside an f-string expression")
    return problems


class StdlibOnlyTest(unittest.TestCase):
    def test_imports_are_stdlib_or_local(self) -> None:
        stdlib = set(sys.stdlib_module_names)
        for path in SOURCES:
            tree = ast.parse(path.read_text(encoding="utf-8"), filename=str(path))
            for node in ast.walk(tree):
                if isinstance(node, ast.Import):
                    names = [alias.name.split(".")[0] for alias in node.names]
                elif isinstance(node, ast.ImportFrom):
                    if node.level:  # relative import inside the package
                        continue
                    names = [(node.module or "").split(".")[0]]
                else:
                    continue
                for name in names:
                    with self.subTest(file=path.name, module=name):
                        self.assertTrue(name in stdlib or name in LOCAL_PACKAGES, f"{path.name} imports non-stdlib {name!r}")

    def test_sources_parse_with_python_310_grammar(self) -> None:
        for path in SOURCES:
            with self.subTest(file=path.name):
                ast.parse(path.read_text(encoding="utf-8"), filename=str(path), feature_version=(3, 10))

    @unittest.skipUnless(hasattr(token, "FSTRING_START"), "needs the Python 3.12 tokenizer")
    def test_no_pep701_fstrings(self) -> None:
        for path in SOURCES:
            with self.subTest(file=path.name):
                self.assertEqual(fstring_violations(path.read_text(encoding="utf-8")), [])

    def test_checker_detects_nested_quotes(self) -> None:
        if not hasattr(token, "FSTRING_START"):
            self.skipTest("needs the Python 3.12 tokenizer")
        self.assertTrue(fstring_violations("x = f'{d['k']}'\n"))
        self.assertTrue(fstring_violations('x = f"{f"{y}"}"\n'))
        self.assertEqual(fstring_violations("x = f'{d[\"k\"]}'\n"), [])


if __name__ == "__main__":
    unittest.main()
