"""Network collectors with stubbed fetchers: no real network call is ever made here."""

from __future__ import annotations

import unittest
import urllib.error

import support
from dashboard.context import Context
from dashboard.github import Budget, Unavailable, collect_ci, collect_live, default_fetcher

REPO = "acme/sentinel"


def run(number: int, conclusion: str, started: str, seconds: int, branch: str = "main") -> dict:
    minute, sec = divmod(seconds, 60)
    hour = int(started[11:13])
    return {
        "id": number,
        "run_number": number,
        "name": "ci",
        "event": "push",
        "status": "completed",
        "conclusion": conclusion,
        "head_sha": f"{number:07d}abcdef",
        "head_branch": branch,
        "run_started_at": started,
        "updated_at": f"{started[:11]}{hour:02d}:{minute:02d}:{sec:02d}Z",
        "html_url": f"https://github.com/{REPO}/actions/runs/{number}",
    }


GRAPHQL = {
    "data": {
        "repository": {
            "pullRequests": {
                "nodes": [
                    {
                        "number": 7,
                        "title": "SPEC-0002: contracts",
                        "url": f"https://github.com/{REPO}/pull/7",
                        "body": "",
                        "isDraft": True,
                        "state": "OPEN",
                        "createdAt": "2026-12-07T10:00:00Z",
                        "updatedAt": "2026-12-07T21:00:00Z",
                        "mergedAt": None,
                        "headRefName": "feat/spec-0002-contracts",
                        "baseRefName": "main",
                        "additions": 120,
                        "deletions": 4,
                        "mergeable": "MERGEABLE",
                        "author": {"login": "agent"},
                        "labels": {"nodes": [{"name": "agent:claude"}]},
                        "commits": {"nodes": [{"commit": {"statusCheckRollup": {"state": "SUCCESS"}}}]},
                    },
                    {
                        "number": 3,
                        "title": "old merged",
                        "url": f"https://github.com/{REPO}/pull/3",
                        "body": None,
                        "isDraft": False,
                        "state": "MERGED",
                        "createdAt": "2026-10-01T10:00:00Z",
                        "updatedAt": "2026-10-02T10:00:00Z",
                        "mergedAt": "2026-10-02T10:00:00Z",
                        "headRefName": "feat/old",
                        "baseRefName": "main",
                        "additions": 1,
                        "deletions": 1,
                        "mergeable": "UNKNOWN",
                        "author": None,
                        "labels": {"nodes": []},
                        "commits": {"nodes": []},
                    },
                ]
            },
            "refs": {
                "nodes": [
                    {
                        "name": "feat/spec-0002-contracts",
                        "target": {"abbreviatedOid": "1234567", "committedDate": "2026-12-07T21:00:00Z", "messageHeadline": "wip"},
                        "associatedPullRequests": {"nodes": [{"number": 7, "url": f"https://github.com/{REPO}/pull/7", "state": "OPEN", "isDraft": True}]},
                    },
                    {
                        "name": "main",
                        "target": {"abbreviatedOid": "7654321", "committedDate": "2026-12-07T21:00:00Z", "messageHeadline": "x"},
                        "associatedPullRequests": {"nodes": []},
                    },
                ]
            },
        }
    }
}


class StubFetcher:
    """Records calls; serves GraphQL and workflow-run payloads, or raises a configured error."""

    def __init__(self, error: BaseException | None = None, graphql: dict | None = None) -> None:
        self.error = error
        self.graphql = GRAPHQL if graphql is None else graphql
        self.calls: list[str] = []

    def __call__(self, path: str, body=None):
        self.calls.append(path)
        if self.error is not None:
            raise self.error
        if path == "/graphql":
            return self.graphql
        if "/actions/workflows/" in path:
            return {
                "workflow_runs": [
                    run(12, "success", "2026-12-07T21:00:00Z", 125),
                    run(11, "failure", "2026-12-07T20:00:00Z", 65, branch="feat/x"),
                    run(10, "success", "2026-12-07T19:00:00Z", 95),
                ]
            }
        raise urllib.error.HTTPError(path, 404, "not found", None, None)


class CiCollectorTest(unittest.TestCase):
    def ctx(self, network: bool = True) -> Context:
        return Context(support.REPO, support.FIXED_NOW, network=network, env={})

    def test_no_network_flag(self) -> None:
        ctx = self.ctx(network=False)
        ci = collect_ci(ctx, REPO, StubFetcher())
        self.assertFalse(ci["available"])
        self.assertIn("--no-network", ci["reason"])

    def test_missing_token_and_gh(self) -> None:
        ctx = self.ctx()
        self.assertIsNone(default_fetcher(ctx, which=lambda _name: None))
        ci = collect_ci(ctx, REPO, None)
        self.assertFalse(ci["available"])
        self.assertIn("GITHUB_TOKEN", ci["reason"])

    def test_http_failure_degrades(self) -> None:
        ctx = self.ctx()
        fetch = StubFetcher(error=urllib.error.URLError("boom"))
        ci = collect_ci(ctx, REPO, fetch)
        self.assertFalse(ci["available"])
        self.assertEqual(len([e for e in ctx.errors if e["collector"] == "ci"]), 2)

    def test_health_figures(self) -> None:
        ci = collect_ci(self.ctx(), REPO, StubFetcher())
        self.assertTrue(ci["available"])
        wf = ci["workflows"][0]
        self.assertEqual([r["duration_s"] for r in wf["runs"]], [125, 65, 95])
        self.assertAlmostEqual(wf["success_rate_pct"], 66.7)
        self.assertEqual(wf["median_duration_s"], 95.0)
        self.assertEqual(wf["runs"][1]["branch"], "feat/x")


class BudgetTest(unittest.TestCase):
    def test_call_cap(self) -> None:
        budget = Budget(lambda path: {}, max_calls=2)
        budget("/a")
        budget("/b")
        with self.assertRaises(Unavailable):
            budget("/c")
        self.assertEqual(budget.calls, 2)

    def test_deadline(self) -> None:
        ticks = iter([0.0, 100.0])
        budget = Budget(lambda path: {}, deadline_s=50, clock=lambda: next(ticks))
        with self.assertRaises(Unavailable):
            budget("/a")


class LiveCollectorTest(unittest.TestCase):
    def test_graphql_one_call(self) -> None:
        ctx = Context(support.REPO, support.FIXED_NOW, network=True, env={})
        fetch = Budget(StubFetcher())
        live = collect_live(ctx, REPO, fetch)
        self.assertTrue(live["available"])
        self.assertEqual(live["source"], "graphql")
        self.assertEqual(live["api_calls"], 1)
        self.assertEqual([p["number"] for p in live["prs"]], [7])  # PR 3 merged > 14 days ago
        pr = live["prs"][0]
        self.assertEqual((pr["spec"], pr["checks"], pr["draft"], pr["additions"]), ("SPEC-0002", "success", True, 120))
        self.assertEqual([b["name"] for b in live["branches"]], ["feat/spec-0002-contracts"])

    def test_graphql_error_falls_back_to_rest_then_degrades(self) -> None:
        ctx = Context(support.REPO, support.FIXED_NOW, network=True, env={})
        fetch = StubFetcher(graphql={"errors": [{"message": "denied"}]})
        live = collect_live(ctx, REPO, Budget(fetch))
        self.assertFalse(live["available"])
        self.assertIn("/graphql", fetch.calls)
        self.assertTrue(any("REST fallback failed" in e["message"] for e in ctx.errors))

    def test_disabled_without_network(self) -> None:
        ctx = Context(support.REPO, support.FIXED_NOW, network=False, env={})
        self.assertFalse(collect_live(ctx, REPO, StubFetcher())["available"])


class EndToEndNetworkTest(unittest.TestCase):
    def test_stubbed_build_attaches_prs_and_live_status(self) -> None:
        repo = support.make_repo()
        try:
            fetch = StubFetcher()
            code, stdout = support.run_main(repo, "--include-github-prs", "--repo", REPO, fetcher=fetch)
            progress, page = support.read_outputs(repo)
            self.assertEqual(code, 0)
            self.assertLess(len(fetch.calls), 30)
            specs = {s["id"]: s for s in progress["specs"]}
            self.assertEqual(specs["SPEC-0002"]["status"], "in_progress")  # ledger says planned
            self.assertEqual(specs["SPEC-0002"]["status_label"], "in progress on branch")
            self.assertEqual(specs["SPEC-0002"]["pr"]["number"], 7)
            self.assertTrue(progress["ci"]["available"])
            self.assertEqual(progress["open_prs"]["total"], 1)
            self.assertNotIn("body", progress["github"]["prs"][0])
            self.assertIn(f"https://github.com/{REPO}/pull/7", page)
            self.assertIn("in progress on branch", page)
            self.assertIn("open_prs 1", stdout)
        finally:
            repo.close()

    def test_http_failures_never_fail_the_run(self) -> None:
        repo = support.make_repo()
        try:
            fetch = StubFetcher(error=urllib.error.HTTPError("x", 500, "boom", None, None))
            code, _ = support.run_main(repo, "--include-github-prs", "--repo", REPO, fetcher=fetch)
            progress, page = support.read_outputs(repo)
            self.assertEqual(code, 0)
            self.assertFalse(progress["ci"]["available"])
            self.assertFalse(progress["github"]["available"])
            collectors = {e["collector"] for e in progress["collector_errors"]}
            self.assertLessEqual({"ci", "github"}, collectors)
            self.assertIn("unavailable", page.lower())
        finally:
            repo.close()


if __name__ == "__main__":
    unittest.main()
