"""GitHub PR merge detection, ledger merge_commit ancestry, and the BQuant -> SQuant domain alias."""

from __future__ import annotations

import json
import unittest

import support
from dashboard.context import Context
from dashboard.gitlog import approved_specs, merged_specs
from dashboard.legacy import EXPECTED_DOMAIN_TOTALS, scan_commands
from test_build import ci_assertions


class MergedSpecsTest(unittest.TestCase):
    def test_legacy_merge_subject(self) -> None:
        self.assertEqual(merged_specs("feat(core): merge SPEC-0002 core domain schemas [skip ci]"), ["SPEC-0002"])

    def test_pr_merge_of_spec_branch(self) -> None:
        subject = "Merge pull request #3 from DrackFR/feat/spec-0019-progress-dashboard-v2"
        self.assertEqual(merged_specs(subject), ["SPEC-0019"])
        self.assertEqual(approved_specs(subject), [])
        for kind in ("fix", "perf"):
            self.assertEqual(merged_specs(f"Merge pull request #9 from o/{kind}/spec-0042-x"), ["SPEC-0042"])
            self.assertEqual(approved_specs(f"Merge pull request #9 from o/{kind}/spec-0042-x"), [])

    def test_docs_branch_is_approval_not_implementation(self) -> None:
        subject = "Merge pull request #9 from o/docs/spec-0042-x"
        self.assertEqual(merged_specs(subject), [])
        self.assertEqual(approved_specs(subject), ["SPEC-0042"])

    def test_docs_branch_naming_two_specs_approves_both(self) -> None:
        subject = "Merge pull request #6 from DrackFR/docs/spec-0025-0026-rosetta-composition"
        self.assertEqual(merged_specs(subject), [])
        self.assertEqual(approved_specs(subject), ["SPEC-0025", "SPEC-0026"])

    def test_code_branch_naming_two_specs_credits_first_only(self) -> None:
        self.assertEqual(merged_specs("Merge pull request #7 from o/feat/spec-0025-0026-x"), ["SPEC-0025"])

    def test_non_spec_merges_are_ignored(self) -> None:
        for subject in (
            "Merge branch 'main' into feat/spec-0019-progress-dashboard-v2",
            "Merge pull request #1 from DrackFR/t3/sentinel-atomic-specs",
            "Merge pull request #2 from DrackFR/t3/implement-spec-0001-workspace-ci",
            "Merge pull request #8 from o/chore/spec-0001-x",
            "Merge pull request #8 from o/feat/spec-01-x",
        ):
            self.assertEqual(merged_specs(subject), [], subject)
            self.assertEqual(approved_specs(subject), [], subject)


class PrMergeEndToEndTest(unittest.TestCase):
    """A fixture repo whose specs land through GitHub-style PR merge commits."""

    def _run(self, statuses: dict[str, str], extra=None) -> tuple[dict, list[str]]:
        repo = support.make_repo(ledger=None)
        try:
            for sid in ("SPEC-0025", "SPEC-0026"):
                repo.write(f"specs/{sid}-docs.md", support.SPEC_DOC.format(sid=sid, n=sid[-2:], wave=1))
            repo.commit("docs(specs): add SPEC-0025 and SPEC-0026 drafts")
            ledger = support.ledger_for(statuses)
            if extra:
                extra(repo, ledger)
            repo.write("docs/ledger.json", json.dumps(ledger, indent=2))
            repo.commit("docs(ledger): update")
            code, _ = support.run_main(repo, "--local", "--no-network")
            self.assertEqual(code, 0)
            progress, page = support.read_outputs(repo)
            ci_assertions(progress, page)
            messages = [e["message"] for e in progress["collector_errors"] if e["collector"] == "specs"]
            return {s["id"]: s for s in progress["specs"]}, messages
        finally:
            repo.close()

    def test_pr_merges_are_detected(self) -> None:
        def land(repo: support.FixtureRepo, ledger: dict) -> None:
            repo.git("checkout", "-q", "-b", "feat/spec-0002-contracts")
            repo.write("crates/sentinel-core/src/contracts.rs", "pub fn c() {}\n")
            repo.commit("feat(core): contracts")
            repo.git("checkout", "-q", "main")
            repo.merge("feat/spec-0002-contracts", "Merge pull request #3 from DrackFR/feat/spec-0002-contracts\n\nSPEC-0002: contracts")
            repo.git("checkout", "-q", "-b", "feat/spec-0026-composition")
            repo.write("crates/sentinel-core/src/composition.rs", "pub fn k() {}\n")
            repo.commit("feat(core): composition")
            repo.git("checkout", "-q", "main")
            repo.merge("feat/spec-0026-composition", "Merge pull request #7 from DrackFR/feat/spec-0026-composition")

        statuses = {"SPEC-0001": "merged", "SPEC-0002": "merged", "SPEC-0025": "planned", "SPEC-0026": "in_review"}
        specs, messages = self._run(statuses, land)
        for sid in ("SPEC-0001", "SPEC-0002", "SPEC-0026"):
            self.assertEqual(specs[sid]["status"], "merged", sid)
            self.assertIsNotNone(specs[sid]["merge_commit"], sid)
        self.assertEqual(specs["SPEC-0025"]["status"], "planned")
        self.assertFalse(any("ledger says merged" in m for m in messages), messages)
        # SPEC-0026's ledger lags behind git: git wins, and says so.
        self.assertTrue(any("SPEC-0026" in m and "git wins" in m for m in messages), messages)

    def test_docs_merge_leaves_ledger_status(self) -> None:
        approved: dict[str, str] = {}

        def land(repo: support.FixtureRepo, ledger: dict) -> None:
            repo.git("checkout", "-q", "-b", "docs/spec-0025-0026-rosetta-composition")
            repo.write("specs/SPEC-0025-docs.md", support.SPEC_DOC.format(sid="SPEC-0025", n=25, wave=1) + "\nmore\n")
            repo.commit("docs(specs): revise")
            repo.git("checkout", "-q", "main")
            approved["sha"] = repo.merge(
                "docs/spec-0025-0026-rosetta-composition", "Merge pull request #6 from DrackFR/docs/spec-0025-0026-rosetta-composition"
            )

        statuses = {"SPEC-0001": "merged", "SPEC-0002": "merged", "SPEC-0025": "planned", "SPEC-0026": "in_review"}
        specs, messages = self._run(statuses, land)
        self.assertEqual(specs["SPEC-0025"]["status"], "planned")
        self.assertEqual(specs["SPEC-0026"]["status"], "in_review")
        for sid in ("SPEC-0025", "SPEC-0026"):
            self.assertFalse(specs[sid]["merged"], sid)
            self.assertIsNone(specs[sid]["merge_commit"], sid)
            self.assertIsNone(specs[sid]["merged_at"], sid)
            self.assertEqual(specs[sid]["spec_approved_commit"], approved["sha"], sid)
            self.assertTrue(specs[sid]["spec_approved_at"], sid)
            self.assertFalse(any(sid in m and "git wins" in m for m in messages), messages)
        self.assertIsNone(specs["SPEC-0002"]["spec_approved_commit"])

    def test_ledger_merge_commit_ancestor_is_proof(self) -> None:
        def land(repo: support.FixtureRepo, ledger: dict) -> None:
            # A squash merge: a single-parent commit on main, recorded in the ledger.
            repo.write("crates/sentinel-core/src/squashed.rs", "pub fn s() {}\n")
            sha = repo.commit("feat(core): contracts (#4)")
            # A commit on a branch that never reached main is not proof.
            repo.git("checkout", "-q", "-b", "feat/spec-0025-unmerged")
            stray = repo.commit("docs(specs): stray")
            repo.git("checkout", "-q", "main")
            for spec in ledger["specs"]:
                spec["merge_commit"] = {"SPEC-0002": sha, "SPEC-0025": stray, "SPEC-0026": "--not-a-sha"}.get(
                    spec["id"], spec.get("merge_commit")
                )

        statuses = {"SPEC-0001": "merged", "SPEC-0002": "merged", "SPEC-0025": "merged", "SPEC-0026": "merged"}
        specs, messages = self._run(statuses, land)
        self.assertEqual(specs["SPEC-0002"]["status"], "merged")
        self.assertTrue(specs["SPEC-0002"]["merge_commit"])
        self.assertFalse(any("SPEC-0002" in m for m in messages), messages)
        for sid in ("SPEC-0025", "SPEC-0026"):
            self.assertNotEqual(specs[sid]["status"], "merged", sid)
            self.assertTrue(any(sid in m and "ledger says merged" in m for m in messages), messages)


class SQuantDomainAliasTest(unittest.TestCase):
    ATTR = '#[sentinel_cmd(code = "{code}", status = "Stub", domain = "{domain}")]\npub fn {fn}() {{}}\n'

    def setUp(self) -> None:
        self.repo = support.FixtureRepo()

    def tearDown(self) -> None:
        self.repo.close()

    def scan(self, registrations: list[tuple[str, str]]) -> tuple[list[dict], list[str]]:
        source = "".join(
            self.ATTR.format(code=code, domain=domain, fn=f"f_{code.lower()}") for code, domain in registrations
        )
        self.repo.write("crates/sentinel-core/src/registry.rs", source)
        return scan_commands(Context(self.repo.root, support.FIXED_NOW))

    def test_old_and_new_names_are_the_same_domain(self) -> None:
        domains, anomalies = self.scan(
            [
                ("QNT", "BQuantAiCockpit"),
                ("WIDGETS", "SQuantAiCockpit"),
                ("NASK", "BQuant & AI Cockpit"),
                ("MATRIX", "SQuant & AI Cockpit"),
            ]
        )
        self.assertEqual(anomalies, [])
        self.assertEqual([d["total"] for d in domains], EXPECTED_DOMAIN_TOTALS)
        self.assertEqual(sum(d["total"] for d in domains), 219)
        cockpit = domains[6]
        self.assertEqual(cockpit["name"], "SQuant & AI Cockpit")
        self.assertEqual(cockpit["id"], "SQuantAiCockpit")
        self.assertEqual(cockpit["stub"], 4)

    def test_wrong_domain_is_still_flagged(self) -> None:
        _, anomalies = self.scan([("QNT", "CoreNavigation")])
        self.assertEqual(len(anomalies), 1)
        self.assertIn("SQuantAiCockpit", anomalies[0])


if __name__ == "__main__":
    unittest.main()
