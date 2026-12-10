"""End-to-end generator runs on a fixture repository: outputs, degradation, determinism."""

from __future__ import annotations

import json
import re
import unittest

import support
from dashboard.render import SECTIONS

V1_SUMMARY_KEYS = {
    "functions_implemented",
    "functions_backend_only",
    "functions_stub",
    "functions_blocked_by_key",
    "functions_planned",
    "functions_total",
    "providers_verified",
    "providers_total",
    "todo_sites_total",
}
V1_TOP_KEYS = {
    "generated_at_utc",
    "git_sha",
    "summary",
    "domains",
    "providers",
    "todo_sites_by_crate",
    "performance_latest",
    "performance_source",
    "open_prs",
    "registry_anomalies",
}
V2_TOP_KEYS = {
    "specs",
    "waves",
    "review",
    "benchmarks",
    "code",
    "tests",
    "deps",
    "git",
    "ci",
    "github",
    "gallery",
    "decisions",
    "open_risks",
    "collector_errors",
    "generated_at",
    "git_sha",
}


def ci_assertions(progress: dict, page: str) -> None:
    """The literal CATALOG_OK / HTML_SELF_CONTAINED_OK assertions from ci.yml."""
    assert progress["summary"]["functions_total"] == 219
    assert sum(x["total"] for x in progress["domains"]) == 219
    assert [x["total"] for x in progress["domains"]] == [23, 44, 34, 50, 29, 20, 19]
    low = page.lower()
    assert "cdn." not in low and "<script src=" not in low and '<link rel="stylesheet" href="http' not in low
    assert len(page.encode("utf-8")) < 250 * 1024


class EndToEndTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.repo = support.make_repo()
        cls.code, cls.stdout = support.run_main(cls.repo, "--local", "--no-network", "--repo", "acme/sentinel")
        cls.progress, cls.page = support.read_outputs(cls.repo)

    @classmethod
    def tearDownClass(cls) -> None:
        cls.repo.close()

    def test_exit_code_and_summary_line(self) -> None:
        self.assertEqual(self.code, 0)
        last = self.stdout.strip().splitlines()[-1]
        self.assertTrue(last.startswith("PROGRESS_OK commands 0/219 implemented"), last)
        for field in ("| specs ", "| tests ", "| loc ", "| bench "):
            self.assertIn(field, last)

    def test_ci_assertions_pass(self) -> None:
        ci_assertions(self.progress, self.page)

    def test_v1_and_v2_keys(self) -> None:
        self.assertLessEqual(V1_TOP_KEYS | V2_TOP_KEYS, set(self.progress))
        self.assertLessEqual(V1_SUMMARY_KEYS, set(self.progress["summary"]))
        self.assertEqual(len(self.progress["specs"]), 2)
        self.assertEqual(len(self.progress["benchmarks"]), 2)
        self.assertGreater(self.progress["tests"]["total_static"], 0)
        self.assertGreater(self.progress["code"]["loc_total"], 0)
        self.assertGreater(self.progress["git"]["commits_total"], 0)

    def test_git_merge_wins_and_matches_ledger(self) -> None:
        spec = {s["id"]: s for s in self.progress["specs"]}
        self.assertTrue(spec["SPEC-0001"]["merged"])
        self.assertIsNotNone(spec["SPEC-0001"]["merge_commit"])
        self.assertEqual(spec["SPEC-0002"]["status"], "planned")
        self.assertEqual(self.progress["collector_errors"], [])

    def test_providers_verified_counts_contract_tests(self) -> None:
        self.assertEqual(self.progress["summary"]["providers_total"], 5)
        self.assertEqual(self.progress["summary"]["providers_verified"], 5)

    def test_static_test_inventory(self) -> None:
        kinds = self.progress["tests"]["by_kind"]
        self.assertEqual(kinds["rust"], 2 + 5)  # #[test] + #[tokio::test] in lib.rs, 5 contract tests
        self.assertEqual(kinds["rust_doctests"], 1)
        self.assertEqual(kinds["typescript"], 2)
        self.assertEqual(kinds["python"], 1)
        self.assertEqual(self.progress["tests"]["last_verified"]["tests_passed"], 42)

    def test_attribution_and_types(self) -> None:
        families = {f["family"]: f["commits"] for f in self.progress["git"]["attribution"]["families"]}
        self.assertEqual(families, {"Claude Opus": 1, "Claude Sonnet": 1})
        self.assertEqual(self.progress["git"]["merges_per_spec"].get("SPEC-0001"), 1)
        self.assertTrue(self.progress["git"]["recent"][0]["skip_ci"])

    def test_sections_in_order_with_stable_ids(self) -> None:
        ids = [sid for sid, _ in SECTIONS]
        self.assertEqual(len(ids), 16)
        self.assertEqual(ids[:3], ["hero", "overview", "gallery"])
        positions = [self.page.find(f'id="{sid}"') for sid in ids]
        self.assertNotIn(-1, positions, dict(zip(ids, positions)))
        self.assertEqual(positions, sorted(positions))
        for number, sid in enumerate(ids, start=1):
            self.assertIn(f"<span>{number:02d}</span> — ", self.page)

    def test_visual_tokens_and_system_fonts(self) -> None:
        for token in (
            "--bg:#000000",
            "--surface:#0a0a0b",
            "--hairline:rgba(237,237,238,0.12)",
            "--text-primary:#ffffff",
            "--text-body:#ededee",
            "--text-muted:rgba(237,237,238,0.62)",
            "--text-tertiary:rgba(237,237,238,0.40)",
            "--accent:#78aaff",
            "--accent-glow:0 0 5px rgba(120,170,255,0.38)",
            '"Inter Tight",Inter,"Helvetica Neue",Arial,sans-serif',
            "font-variant-numeric:tabular-nums",
            "--radius:2px",
        ):
            self.assertIn(token, self.page)
        self.assertNotIn("@font-face", self.page)
        self.assertNotIn("@import", self.page)

    def test_no_external_urls_except_github(self) -> None:
        urls = re.findall(r"""(?:href|src)\s*=\s*["']([^"']+)""", self.page)
        external = [u for u in urls if re.match(r"^[a-z]+:", u, re.IGNORECASE)]
        self.assertTrue(external)  # github links exist (spec files, commits)
        for url in external:
            self.assertTrue(url.startswith("https://github.com/"), url)
        self.assertIsNone(re.search(r"url\(\s*['\"]?https?:", self.page))

    def test_inline_js_budget_and_reduced_motion(self) -> None:
        scripts = re.findall(r"<script>(.*?)</script>", self.page, re.DOTALL)
        self.assertEqual(len(scripts), 1)
        self.assertLessEqual(len(scripts[0].encode("utf-8")), 12 * 1024)
        self.assertIn("prefers-reduced-motion", self.page)
        self.assertIn('<meta http-equiv="refresh" content="300">', self.page)

    def test_readable_without_js(self) -> None:
        static = re.sub(r"<script\b.*?</script>", "", self.page, flags=re.DOTALL)
        s = self.progress["summary"]
        for figure in (
            f'{s["specs_merged"]}<small>/{s["specs_total"]}</small>',
            f'{s["functions_implemented"]}<small>/{s["functions_total"]}</small>',
            f'{s["providers_verified"]}<small>/{s["providers_total"]}</small>',
            f'{s["bench_within_budget"]}<small>/{s["bench_total"]}</small>',
            f'{s["tests_static"]:,}',
            f'{s["commits_total"]:,}',
        ):
            self.assertIn(figure, static)
        self.assertIn('class="fresh"', static)
        self.assertIn("generated 2026-12-07 22:00 UTC", static)

    def test_gallery_empty_state(self) -> None:
        self.assertIn("No screenshots yet", self.page)
        self.assertEqual(self.progress["gallery"]["total"], 0)

    def test_local_mode_marks_network_unavailable(self) -> None:
        self.assertFalse(self.progress["ci"]["available"])
        self.assertFalse(self.progress["github"]["available"])
        self.assertEqual(self.progress["open_prs"]["total"], 0)


class DeterminismTest(unittest.TestCase):
    def test_byte_identical_under_source_date_epoch(self) -> None:
        repo = support.make_repo()
        try:
            env = {"SOURCE_DATE_EPOCH": "1796767200"}
            outputs = []
            for _ in range(2):
                (repo.root / "docs" / "history.jsonl").unlink(missing_ok=True)
                code, _ = support.run_main(repo, "--local", "--no-network", "--repo", "acme/sentinel", now=None, env=env)
                self.assertEqual(code, 0)
                outputs.append(
                    ((repo.root / "docs/progress.html").read_bytes(), (repo.root / "docs/progress.json").read_bytes())
                )
            self.assertEqual(outputs[0], outputs[1])
            self.assertIn(b'"generated_at": "2026-12-08T22:00:00Z"', outputs[0][1])
        finally:
            repo.close()


class LedgerDegradationTest(unittest.TestCase):
    def _run(self, ledger) -> tuple[int, dict, str]:
        repo = support.make_repo(ledger=ledger)
        try:
            code, _ = support.run_main(repo, "--local", "--no-network")
            progress, page = support.read_outputs(repo)
            return code, progress, page
        finally:
            repo.close()

    def assert_rendered(self, code: int, progress: dict, page: str) -> None:
        self.assertEqual(code, 0)
        ci_assertions(progress, page)
        self.assertIn('id="footer"', page)

    def test_missing_ledger(self) -> None:
        code, progress, page = self._run(None)
        self.assert_rendered(code, progress, page)
        self.assertTrue(any(e["collector"] == "ledger" and "not found" in e["message"] for e in progress["collector_errors"]))
        self.assertEqual(len(progress["specs"]), 2)  # still discovered from specs/

    def test_invalid_ledger(self) -> None:
        code, progress, page = self._run("{ this is not json")
        self.assert_rendered(code, progress, page)
        self.assertTrue(any("not valid JSON" in e["message"] for e in progress["collector_errors"]))
        self.assertIn("ledger: ", page)  # surfaced in the footer

    def test_decision_log_shows_the_newest_entries_only(self) -> None:
        from dashboard.render import DECISIONS_SHOWN

        ledger = support.ledger_for({"SPEC-0001": "merged", "SPEC-0002": "in_review"})
        total = DECISIONS_SHOWN + 7
        ledger["decisions"] = [
            {"date": f"2026-12-{1 + i // 10:02d}", "by": "human", "text": f"decision number {i:03d}"} for i in range(total)
        ]
        code, progress, page = self._run(ledger)
        self.assert_rendered(code, progress, page)
        self.assertEqual(len(progress["decisions"]), total)  # progress.json keeps the full log
        self.assertIn(f"decision number {total - 1:03d}", page)  # newest, also within its date
        self.assertNotIn("decision number 000", page)  # oldest dropped from the page
        self.assertEqual(sum(page.count(f"decision number {i:03d}") for i in range(total)), DECISIONS_SHOWN)
        self.assertIn("7 older decisions are in docs/ledger.json.", page)

    def test_ledger_status_conflicts_with_git(self) -> None:
        code, progress, page = self._run(support.ledger_for({"SPEC-0001": "in_review", "SPEC-0002": "merged"}))
        self.assert_rendered(code, progress, page)
        specs = {s["id"]: s for s in progress["specs"]}
        self.assertEqual(specs["SPEC-0001"]["status"], "merged")  # git wins for "merged"
        self.assertNotEqual(specs["SPEC-0002"]["status"], "merged")  # no merge commit on the branch
        messages = [e["message"] for e in progress["collector_errors"] if e["collector"] == "specs"]
        self.assertTrue(any("SPEC-0001" in m and "git wins" in m for m in messages), messages)
        self.assertTrue(any("SPEC-0002" in m for m in messages), messages)


class ShallowCloneTest(unittest.TestCase):
    def test_shallow_clone_shows_notice(self) -> None:
        source = support.make_repo()
        clone = support.FixtureRepo()
        try:
            clone.close()
            import subprocess

            subprocess.run(
                ["git", "clone", "-q", "--depth", "1", source.root.as_uri(), str(clone.root)],
                check=True,
                capture_output=True,
            )
            code, _ = support.run_main(clone, "--local", "--no-network")
            progress, page = support.read_outputs(clone)
            self.assertEqual(code, 0)
            self.assertTrue(progress["git"]["shallow"])
            self.assertIn("Shallow clone", page)
            self.assertTrue(any("shallow clone" in e["message"] for e in progress["collector_errors"]))
        finally:
            source.close()
            import shutil

            shutil.rmtree(clone.root, ignore_errors=True)


class GalleryTest(unittest.TestCase):
    def test_screenshots_referenced_by_relative_url(self) -> None:
        import struct
        import zlib

        def png(width: int, height: int) -> bytes:
            def chunk(kind: bytes, data: bytes) -> bytes:
                return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

            raw = b"".join(b"\x00" + b"\x00\x00\x00" * width for _ in range(height))
            ihdr = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
            return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(raw)) + chunk(b"IEND", b"")

        repo = support.make_repo()
        try:
            shots = repo.root / "docs" / "screenshots"
            shots.mkdir(parents=True)
            (shots / "2026-12-01-shell.png").write_bytes(png(16, 10))
            (shots / "command-bar.png").write_bytes(png(32, 20))
            (shots / "index.json").write_text(
                json.dumps([{"file": "command-bar.png", "caption": "Command bar", "spec": "SPEC-0005", "date": "2026-12-07"}]),
                encoding="utf-8",
            )
            code, _ = support.run_main(repo, "--local", "--no-network")
            progress, page = support.read_outputs(repo)
            self.assertEqual(code, 0)
            items = progress["gallery"]["items"]
            self.assertEqual([i["file"] for i in items], ["command-bar.png", "2026-12-01-shell.png"])
            self.assertEqual((items[0]["width"], items[0]["height"]), (32, 20))
            self.assertEqual(items[1]["caption"], "Shell")
            self.assertIn('src="screenshots/command-bar.png"', page)
            self.assertNotIn("data:image", page)
            self.assertNotIn("No screenshots yet", page)
        finally:
            repo.close()


if __name__ == "__main__":
    unittest.main()
