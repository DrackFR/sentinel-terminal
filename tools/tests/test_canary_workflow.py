""".github/workflows/canary.yml (SPEC-0028 §4.9.4), read as text with the standard
library only: schedule + manual triggers, least permissions, never on push / PR."""

from __future__ import annotations

import re
import unittest

import support

WORKFLOW = support.REPO / ".github" / "workflows" / "canary.yml"


def block(text: str, key: str) -> list[str]:
    """The indented lines under a top-level `key:` (comments and blanks dropped)."""
    lines = text.splitlines()
    start = lines.index(f"{key}:")
    out = []
    for line in lines[start + 1:]:
        if line and not line.startswith((" ", "#")):
            break
        if line.strip() and not line.strip().startswith("#"):
            out.append(line.strip())
    return out


class CanaryWorkflowTests(unittest.TestCase):
    def setUp(self):
        self.text = WORKFLOW.read_text(encoding="utf-8")

    def test_triggers_are_schedule_and_dispatch_only(self):
        on = block(self.text, "on")
        self.assertEqual(on, ["schedule:", '- cron: "17 9 * * *" # 06:17 BRT', "workflow_dispatch:"])

    def test_never_on_push_or_pull_request(self):
        self.assertIsNone(re.search(r"^\s*push:", self.text, re.M))
        self.assertIsNone(re.search(r"^\s*pull_request(_target)?:", self.text, re.M))

    def test_permissions_are_exactly_contents_read_and_issues_write(self):
        self.assertEqual(block(self.text, "permissions"), ["contents: read", "issues: write"])
        # No job widens them.
        self.assertEqual(self.text.count("permissions:"), 1)

    def test_runs_the_ignored_live_tests_armed(self):
        self.assertIn('SENTINEL_CANARY: "1"', self.text)
        self.assertIn("--test canary_live -- --ignored --test-threads=1", self.text)
        self.assertIn("secrets.SENTINEL_CANARY_FRED_API_KEY", self.text)
        self.assertIn("secrets.SENTINEL_CANARY_SEC_UA", self.text)
        self.assertIn('title="Canary: provider drift/failure"', self.text)


if __name__ == "__main__":
    unittest.main()
