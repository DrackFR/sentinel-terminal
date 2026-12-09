"""Unit tests for the repository collectors: providers rule, specs, code metrics, git, history."""

from __future__ import annotations

import json
import unittest

import support
from dashboard.code import count_c_like, count_loc, count_rust_tests, count_ts_tests, parse_cargo_lock
from dashboard.context import Context, _fallback_toml
from dashboard.gitlog import model_family, parse_conventional
from dashboard.history import merge_history, read_history, update_history
from dashboard.legacy import scan_providers
from dashboard.render import render_history
from dashboard.specs import enrich_benchmarks, parse_spec_doc, review_stats


class ProvidersVerifiedRuleTest(unittest.TestCase):
    """SPEC-0019 4.2.8: verified = manifest parses AND a matching *_contract.rs test exists."""

    def setUp(self) -> None:
        self.repo = support.FixtureRepo()
        for pid in support.PROVIDER_IDS:
            support.copy_fixture(
                f"providers/{pid}.toml", self.repo.root / f"crates/sentinel-providers/src/official/{pid}/provider.toml"
            )
            self.repo.write(f"crates/sentinel-providers/tests/{pid}_contract.rs", "#[test]\nfn contract() {}\n")

    def tearDown(self) -> None:
        self.repo.close()

    def verified(self) -> int:
        providers = scan_providers(Context(self.repo.root, support.FIXED_NOW))
        self.assertEqual(len(providers), 5)
        return sum(1 for p in providers if p["verified"])

    def test_five_manifests_five_contract_tests(self) -> None:
        self.assertEqual(self.verified(), 5)

    def test_removing_one_contract_test(self) -> None:
        self.repo.remove("crates/sentinel-providers/tests/bcb_contract.rs")
        self.assertEqual(self.verified(), 4)

    def test_unparsable_manifest_is_not_verified(self) -> None:
        self.repo.write("crates/sentinel-providers/src/official/ibge/provider.toml", "id = = broken\n[")
        self.assertEqual(self.verified(), 4)

    def test_id_must_be_a_whole_token(self) -> None:
        # "b3_cotahist" must not be satisfied by a test for "b3" alone, nor "bcb" by "bcbx".
        self.repo.remove("crates/sentinel-providers/tests/bcb_contract.rs")
        self.repo.write("crates/sentinel-providers/tests/bcbx_contract.rs", "")
        self.assertEqual(self.verified(), 4)


class SpecParsingTest(unittest.TestCase):
    def test_sample_spec(self) -> None:
        text = (support.FIXTURES / "spec_sample.md").read_text(encoding="utf-8")
        doc = parse_spec_doc(text, "SPEC-0042-sample.md", len(text))
        self.assertEqual(doc["id"], "SPEC-0042")
        self.assertEqual(doc["short_title"], "Sample Widget Engine")
        self.assertEqual(doc["doc_status"], "Draft")
        self.assertEqual(doc["doc_wave"], 3)
        self.assertEqual(doc["amendments"], 2)
        self.assertEqual(doc["amendment_last"], "2026-12-05")
        self.assertEqual((doc["criteria_total"], doc["criteria_done"]), (4, 2))
        self.assertEqual(doc["subsystems"], ["crates/sentinel-core", "apps/desktop/src/widgets"])

    def test_out_of_band_wave_is_none(self) -> None:
        text = "# SPEC-0099: Tool\n\n- **Execution Wave:** `Out-of-band tooling (parallel with Wave 2 close-out)`\n"
        self.assertIsNone(parse_spec_doc(text, "SPEC-0099-tool.md", len(text))["doc_wave"])

    def test_review_stats(self) -> None:
        specs = [
            {"id": "A", "status": "merged", "reviewer_models": ["r"], "rounds": [
                {"round": 0, "verdict": "REQUEST_CHANGES", "blocking": 11},
                {"round": 1, "verdict": "REQUEST_CHANGES", "blocking": 6, "note": "blocked; human decision"},
                {"round": 2, "verdict": "APPROVE", "blocking": 0}]},
            {"id": "B", "status": "merged", "reviewer_models": ["r"], "rounds": [{"round": 0, "verdict": "APPROVE", "blocking": 0}]},
            {"id": "C", "status": "planned", "reviewer_models": [], "rounds": []},
        ]
        stats = review_stats(specs)
        self.assertEqual(stats["first_pass_rate_pct"], 50.0)
        self.assertEqual(stats["mean_rounds_to_approval"], 2.0)
        self.assertEqual(stats["blocking_total"], 17)
        self.assertEqual(stats["rescued_specs"], ["A"])

    def test_benchmark_headroom(self) -> None:
        rows = enrich_benchmarks([
            {"name": "a", "stat": "p95", "value": 9, "unit": "ms", "budget": 10, "scope": "main"},
            {"name": "b", "stat": "p95", "value": 11, "unit": "ms", "budget": 10, "scope": "branch", "proxy": True},
        ])
        self.assertTrue(rows[0]["within_budget"] and rows[0]["near_budget"])
        self.assertEqual(rows[0]["headroom_pct"], 10.0)
        self.assertFalse(rows[1]["within_budget"])


class CodeMetricsTest(unittest.TestCase):
    def test_c_like_loc_excludes_comments_and_blanks(self) -> None:
        text = "// c\n\nfn a() {} // t\n/* x\n y */ let z = 1;\n/* only */\n"
        self.assertEqual(count_c_like(text), 2)
        self.assertEqual(count_loc("Python", "# c\n\nx = 1\n"), 1)
        self.assertEqual(count_loc("Markdown", "# T\n\ntext\n"), 2)

    def test_rust_tests_and_doctests(self) -> None:
        attrs, docs = count_rust_tests(support.LIB_RS + "\n// #[test] commented out\n/// ```text\n/// no\n/// ```\n")
        self.assertEqual((attrs, docs), (2, 1))

    def test_ts_tests(self) -> None:
        self.assertEqual(count_ts_tests("it('a', () => {});\ntest.each([1])('b', () => {});\n// it('c')\nsplit('x')\n"), 2)

    def test_cargo_lock(self) -> None:
        lock = '[[package]]\nname = "a"\n\n[[package]]\nname = "b"\nsource = "registry+x"\n'
        self.assertEqual(parse_cargo_lock(lock), {"packages": 2, "external": 1, "workspace": 1})

    def test_toml_fallback_parser(self) -> None:
        data = _fallback_toml('id = "x" # c\nlist = [\n  "a",\n  "b",\n]\n[rate_limit]\nrequests = 11\nflag = true\n')
        self.assertEqual(data, {"id": "x", "list": ["a", "b"], "rate_limit": {"requests": 11, "flag": True}})


class GitParsingTest(unittest.TestCase):
    def test_model_family(self) -> None:
        self.assertEqual(model_family("Claude Opus 5.5"), "Claude Opus")
        self.assertEqual(model_family("GPT-6.2 (codex)"), "GPT-6.2")

    def test_conventional(self) -> None:
        conv = parse_conventional("feat(providers)!: add brapi [skip ci]")
        self.assertEqual((conv["type"], conv["scope"], conv["breaking"], conv["summary"]), ("feat", "providers", True, "add brapi"))
        self.assertEqual(parse_conventional("Merge branch 'main'")["type"], "merge")


class HistoryCompatTest(unittest.TestCase):
    def setUp(self) -> None:
        self.repo = support.FixtureRepo()

    def tearDown(self) -> None:
        self.repo.close()

    def test_v1_only_lines_render_the_chart(self) -> None:
        points = read_history(support.FIXTURES / "history_v1.jsonl")
        self.assertEqual(len(points), 5)
        html = render_history(points)
        self.assertIn('id="history-svg"', html)
        self.assertIn('data-series="commands"', html)
        self.assertIn("<polyline", html)
        self.assertIn("5 points", html)

    def test_merge_history_dedupes_by_sha_and_day(self) -> None:
        local = self.repo.root / "history.jsonl"
        published = self.repo.root / "prev.jsonl"
        support.copy_fixture("history_v1.jsonl", published)
        lines = published.read_text(encoding="utf-8").splitlines()
        local.write_text(lines[0] + "\n", encoding="utf-8")  # same point on both sides
        new = dict(json.loads(lines[-1]), generated_at_utc="2026-12-07T23:59:00Z", specs_merged=5, specs_total=19)
        merged = update_history(local, new, published)
        self.assertEqual(len(merged), 5)  # new point replaces the same (sha, day) entry
        self.assertEqual(merged[-1]["specs_merged"], 5)
        self.assertEqual(read_history(local), merged)
        newer = dict(new, git_sha="fffffff")
        self.assertEqual(len(merge_history(merged, newer)), 6)

    def test_malformed_lines_are_dropped(self) -> None:
        path = self.repo.root / "h.jsonl"
        path.write_text('{"generated_at_utc":"2026-12-07T00:00:00Z","git_sha":"a"}\nnot json\n{"no_ts":1}\n', encoding="utf-8")
        self.assertEqual(len(read_history(path)), 1)


class WorkflowContractTest(unittest.TestCase):
    """pages.yml / ci.yml invariants from SPEC-0019 (text checks: no YAML parser in stdlib)."""

    def setUp(self) -> None:
        self.pages = (support.REPO / ".github/workflows/pages.yml").read_text(encoding="utf-8")
        self.ci = (support.REPO / ".github/workflows/ci.yml").read_text(encoding="utf-8")

    def test_pages_triggers_and_gating(self) -> None:
        # Owner decision 2026-12-09: GitHub-hosted runners are unavailable, so pages.yml runs
        # only on demand (workflow_dispatch) on the owner's self-hosted WSL runner, dispatched
        # by the Tech Lead after merges and by a local scheduled task.
        for snippet in (
            "workflow_dispatch:",
            "runs-on: [self-hosted, sentinel-wsl]",
            "fetch-depth: 0",
            "vars.SENTINEL_PAGES_ENABLED == 'true'",
            "github.ref == 'refs/heads/main'",
            "group: pages\n",
            "cancel-in-progress: true",
            "screenshots",
        ):
            self.assertIn(snippet, self.pages)
        for absent in ("ubuntu-latest", "schedule:", "pull_request:", "push:"):
            self.assertNotIn(absent, self.pages)

    def test_pages_permissions_are_minimal(self) -> None:
        allowed = {
            "contents: read",
            "pages: write",
            "id-token: write",
            "actions: read",
            "pull-requests: read",
            "checks: read",
            "statuses: read",
        }
        lines = self.pages.splitlines()
        for i, line in enumerate(lines):
            if line.strip() == "permissions:":
                indent = len(line) - len(line.lstrip())
                for perm in lines[i + 1 :]:
                    if not perm.strip() or len(perm) - len(perm.lstrip()) <= indent:
                        break
                    self.assertIn(perm.strip(), allowed)
        self.assertNotIn("actions: write", self.pages)

    def test_ci_progress_step_runs_unit_tests_and_keeps_assertions(self) -> None:
        self.assertIn("python3 -m unittest discover -s tools/tests", self.ci)
        self.assertIn("CATALOG_OK", self.ci)
        self.assertIn("HTML_SELF_CONTAINED_OK", self.ci)


if __name__ == "__main__":
    unittest.main()
