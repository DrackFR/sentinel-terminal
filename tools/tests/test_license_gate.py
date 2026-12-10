"""tools/license_gate.py (SPEC-0028 §4.10): SPDX evaluation, npm lockfile and Python
dist-info checks, exceptions and the deny.toml superset rule. Inline data only."""

from __future__ import annotations

import io
import unittest
from contextlib import redirect_stdout

import support  # noqa: F401  (puts tools/ on sys.path)

import license_gate as lg

POLICY = """
allow = ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Unicode-3.0", "Zlib", "BSL-1.0", "CC0-1.0",
         "BlueOak-1.0.0", "0BSD", "PSF-2.0", "MIT-0"]
"""

EXCEPTION = """
[[exception]]
ecosystem = "npm"
package = "odd"
version = "1.2.3"
licence = "GPL-3.0"
reason = "test"
approved_on = 2026-12-07
"""

DENY = """
[licenses]
allow = ["MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "Unicode-3.0", "Zlib", "BSL-1.0", "CC0-1.0"]
"""


def lock(packages: dict, version: int = 3) -> dict:
    return {"lockfileVersion": version, "packages": {"": {"name": "desktop"}, **packages}}


def npm(licence, name="pkg", version="1.0.0", policy=POLICY):
    entry = {"version": version}
    if licence is not None:
        entry["license"] = licence
    return lg.npm_problems(lg.Policy(policy), lock({f"node_modules/{name}": entry}))


METADATA_MIT = "Metadata-Version: 2.4\nName: demo\nVersion: 1.0\nLicense-Expression: MIT\n"


class SpdxTests(unittest.TestCase):
    def test_mit_package_passes(self):
        self.assertEqual(npm("MIT"), (1, []))

    def test_or_passes_when_one_branch_passes(self):
        self.assertEqual(npm("(MIT OR GPL-3.0)")[1], [])

    def test_and_needs_all_branches(self):
        self.assertEqual(len(npm("MIT AND GPL-3.0")[1]), 1)

    def test_gpl_fails(self):
        problems = npm("GPL-3.0")[1]
        self.assertEqual(len(problems), 1)
        self.assertIn("pkg@1.0.0", problems[0])

    def test_with_needs_the_exact_pair(self):
        self.assertEqual(len(npm("Apache-2.0 WITH LLVM-exception")[1]), 1)
        allowed = POLICY.replace('"MIT-0"]', '"MIT-0", "Apache-2.0 WITH LLVM-exception"]')
        self.assertEqual(npm("Apache-2.0 WITH LLVM-exception", policy=allowed)[1], [])

    def test_nested_parentheses(self):
        self.assertTrue(lg.spdx_passes("(MIT AND (ISC OR GPL-2.0)) OR GPL-3.0", {"MIT", "ISC"}))
        self.assertFalse(lg.spdx_passes("MIT AND (GPL-2.0 OR GPL-3.0)", {"MIT", "ISC"}))

    def test_missing_or_non_spdx_licence_fails(self):
        for licence in (None, "", "SEE LICENSE IN LICENSE.md", "UNLICENSED", "MIT OR", "(MIT"):
            with self.subTest(licence=licence):
                self.assertEqual(len(npm(licence)[1]), 1)


class ExceptionTests(unittest.TestCase):
    def test_exception_matches_package_at_version(self):
        self.assertEqual(npm("GPL-3.0", name="odd", version="1.2.3", policy=POLICY + EXCEPTION)[1], [])

    def test_exception_version_mismatch_fails(self):
        self.assertEqual(len(npm("GPL-3.0", name="odd", version="1.2.4", policy=POLICY + EXCEPTION)[1]), 1)

    def test_scoped_package_name(self):
        policy = POLICY + EXCEPTION.replace('"odd"', '"@scope/odd"')
        self.assertEqual(npm("GPL-3.0", name="@scope/odd", version="1.2.3", policy=policy)[1], [])


class LockfileTests(unittest.TestCase):
    def test_lockfile_version_2_fails(self):
        count, problems = lg.npm_problems(lg.Policy(POLICY), lock({}, version=2))
        self.assertEqual(count, 0)
        self.assertEqual(len(problems), 1)
        self.assertIn("lockfileVersion", problems[0])


class PythonTests(unittest.TestCase):
    def test_licence_expression_is_used(self):
        self.assertEqual(lg.metadata_licence(METADATA_MIT), "MIT")

    def test_classifier_mapping(self):
        meta = (
            "Metadata-Version: 2.1\nName: demo\nVersion: 1.0\nLicense: UNKNOWN LICENSE TEXT\n"
            "Classifier: Programming Language :: Python\n"
            "Classifier: License :: OSI Approved :: BSD License\n"
        )
        self.assertEqual(lg.metadata_licence(meta), "BSD-3-Clause")
        self.assertIsNone(lg.dist_info_problem(lg.Policy(POLICY), meta, ["licenses/LICENSE"]))

    def test_spdx_license_field(self):
        meta = "Metadata-Version: 2.1\nName: demo\nVersion: 1.0\nLicense: Apache-2.0\n"
        self.assertEqual(lg.metadata_licence(meta), "Apache-2.0")

    def test_metadata_without_licence_file_fails(self):
        problem = lg.dist_info_problem(lg.Policy(POLICY), METADATA_MIT, ["METADATA", "RECORD"])
        self.assertIn("no licence file", problem)
        self.assertIsNone(lg.dist_info_problem(lg.Policy(POLICY), METADATA_MIT, ["METADATA", "LICENSE.txt"]))

    def test_gpl_metadata_fails(self):
        meta = METADATA_MIT.replace("License-Expression: MIT", "License-Expression: GPL-3.0-only")
        self.assertIn("not allowed", lg.dist_info_problem(lg.Policy(POLICY), meta, ["licenses/COPYING"]))


class DenySupersetTests(unittest.TestCase):
    def test_policy_superset_passes(self):
        self.assertEqual(lg.deny_superset_problems(lg.Policy(POLICY), DENY), [])

    def test_removing_cc0_fails_the_superset_check(self):
        problems = lg.deny_superset_problems(lg.Policy(POLICY.replace('"CC0-1.0",', "")), DENY)
        self.assertEqual(problems, ["policy: allow is missing deny.toml licence CC0-1.0"])


class RepositoryTests(unittest.TestCase):
    def test_repository_passes_and_prints_one_ok_line(self):
        out = io.StringIO()
        with redirect_stdout(out):
            code = lg.main(support.REPO)
        lines = out.getvalue().splitlines()
        self.assertEqual(code, 0, lines)
        ok = [line for line in lines if line.startswith("LICENSE_GATE_OK")]
        self.assertEqual(len(ok), 1)
        self.assertRegex(ok[0], r"^LICENSE_GATE_OK npm=[0-9]+ python=skipped$")


if __name__ == "__main__":
    unittest.main()
