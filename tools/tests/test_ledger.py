"""Collector 1: docs/ledger.json schema v1 validation and graceful degradation."""

from __future__ import annotations

import json
import unittest

import support
from dashboard.context import Context
from dashboard.ledger import load_ledger, validate_ledger


def reference() -> dict:
    return json.loads((support.FIXTURES / "ledger_v1.json").read_text(encoding="utf-8"))


class LedgerTest(unittest.TestCase):
    def setUp(self) -> None:
        self.repo = support.FixtureRepo()
        self.ctx = Context(self.repo.root, support.FIXED_NOW)

    def tearDown(self) -> None:
        self.repo.close()

    def test_reference_fixture_is_valid(self) -> None:
        ledger, problems = validate_ledger(reference())
        self.assertEqual(problems, [])
        self.assertTrue(ledger["valid"])
        self.assertGreaterEqual(len(ledger["specs"]), 19)
        self.assertGreaterEqual(len(ledger["benchmarks"]), 13)
        self.assertEqual(len(ledger["waves"]), 7)

    def test_missing_ledger_reports_error(self) -> None:
        ledger = load_ledger(self.ctx)
        self.assertFalse(ledger["present"])
        self.assertEqual(ledger["specs"], [])
        self.assertTrue(any(e["collector"] == "ledger" and "not found" in e["message"] for e in self.ctx.errors))

    def test_unparsable_ledger_reports_error(self) -> None:
        self.repo.write("docs/ledger.json", "{ not json")
        ledger = load_ledger(self.ctx)
        self.assertTrue(ledger["present"])
        self.assertFalse(ledger["valid"])
        self.assertTrue(any("not valid JSON" in e["message"] for e in self.ctx.errors))

    def test_unsupported_schema_version(self) -> None:
        data = reference()
        data["schema_version"] = 2
        self.repo.write("docs/ledger.json", json.dumps(data))
        ledger = load_ledger(self.ctx)
        self.assertEqual(ledger["specs"], [])
        self.assertTrue(any("schema_version" in e["message"] for e in self.ctx.errors))

    def test_invalid_items_are_dropped_individually(self) -> None:
        data = reference()
        data["specs"][0]["status"] = "shipped"
        data["benchmarks"][0]["unit"] = "parsecs"
        data["open_risks"].append({"id": "R9", "severity": "apocalyptic", "text": "x"})
        data["specs"][3]["rounds"][0]["verdict"] = "MAYBE"
        ledger, problems = validate_ledger(data)
        self.assertEqual(len(problems), 4)
        self.assertEqual(len(ledger["specs"]), len(data["specs"]) - 2)
        self.assertEqual(len(ledger["benchmarks"]), len(data["benchmarks"]) - 1)
        self.assertEqual(len(ledger["open_risks"]), 4)
        self.assertFalse(ledger["valid"])

    def test_root_must_be_object(self) -> None:
        _, problems = validate_ledger([1, 2, 3])
        self.assertEqual(problems, ["ledger root must be a JSON object"])


if __name__ == "__main__":
    unittest.main()
