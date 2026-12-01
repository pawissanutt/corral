#!/usr/bin/env python3
"""Small behavioral regressions for gate cost policy; only disposable Git/process fixtures."""
import contextlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

import gate_lanes
import gate_timer
import gate_case
import gate_ratchet
import test_cost
import gate_pi
import tomllib

ROOT = Path(__file__).resolve().parent.parent


class PolicyTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="corral-gate-policy-")
        self.addCleanup(temp.cleanup)
        previous = Path.cwd()
        os.chdir(temp.name)
        self.addCleanup(os.chdir, previous)
        Path(".config").mkdir()
        for file in ("gate.toml", "nextest.toml"):
            shutil.copy2(ROOT / ".config" / file, Path(".config") / file)
        self.git("init", "-q")
        self.write("src.rs", "#[cfg(target_os = \"macos\")]\nfn platform() {}\n")
        self.commit()
        self.base = self.git("rev-parse", "HEAD").strip()

    def git(self, *args):
        return subprocess.run(["git", "-c", "user.name=Fixture", "-c",
                               "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false",
                               *args], stdin=subprocess.DEVNULL, capture_output=True,
                              text=True, check=True).stdout

    def write(self, path, text):
        Path(path).parent.mkdir(parents=True, exist_ok=True)
        Path(path).write_text(text)

    def commit(self):
        self.git("add", ".")
        self.git("commit", "-qm", "fixture")

    def test_optional_lanes_and_plan_verify_are_conservative(self):
        self.assertTrue(gate_lanes.pi_touched(["packages/corral-pi/assets/worker-contract.md"]))
        self.assertTrue(gate_lanes.pi_touched(["crates/corral-protocol/src/lib.rs"]))
        self.assertFalse(gate_lanes.pi_touched(["docs/guide/a.md"]))
        self.write("src.rs", "fn platform() {}\n")  # Removed cfg must still trigger Darwin.
        self.commit()
        context = {"schema_version": 1, "plan_verify": False,
                   "integration_base": self.base, "changed_paths": ["src.rs"]}
        self.assertTrue(gate_lanes.darwin_touched(context))
        context["changed_paths"] = ["docs/a.md"]
        self.assertFalse(gate_lanes.darwin_touched(context))
        for value in (True, None):
            if value is None:
                context.pop("plan_verify")  # Older contexts must not silently skip lanes.
            else:
                context["plan_verify"] = value
            self.write("context.json", json.dumps(context))
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                gate_lanes.plan("context.json")
            self.assertIn("pi_touched=1", out.getvalue())
            self.assertIn("pi_slow=1", out.getvalue())
            self.assertIn("darwin_touched=1", out.getvalue())
            self.assertIn("landing_filter='all()'", out.getvalue())

    def test_retired_rust_catalog_keeps_all_landing_tests(self):
        for path in ("docs/a.md", "crates/corral-engine/src/lib.rs", "Cargo.lock"):
            self.assertEqual(gate_lanes.landing_filter([path]), "all()")

    def test_bun_slow_catalog_is_restored_by_owners(self):
        # The Bun slow catalog follows the same rule: only its owners restore it on a landing.
        self.assertTrue(gate_lanes.pi_slow(["packages/corral-pi/src/extensions/browser/chrome.ts"]))
        self.assertTrue(gate_lanes.pi_slow(["packages/corral-pi/test/browser.test.ts"]))
        # Helper-only changes to its exit oracle or request wait restore it too.
        self.assertTrue(gate_lanes.pi_slow(["packages/corral-pi/test/support/exits.ts"]))
        self.assertTrue(gate_lanes.pi_slow(["packages/corral-pi/test/support/wait.ts"]))
        self.assertFalse(gate_lanes.pi_slow(["packages/corral-pi/test/support/fake-browser.ts"]))
        self.assertTrue(gate_lanes.pi_slow(["packages/corral-pi/src/host/session.ts", "docs/a.md"]))
        self.assertTrue(gate_lanes.pi_slow(["packages/corral-pi/src/extensions/lsp/client.ts"]))
        self.assertFalse(gate_lanes.pi_slow(["docs/a.md"]))
        for prefix in gate_lanes.PI_SLOW_OWNERS:
            self.assertTrue((ROOT / prefix).exists(), prefix)
        for path, name, reason in gate_lanes.PI_SLOW:
            with self.subTest(pi_slow=name):
                source = (ROOT / "packages/corral-pi" / path).read_text()
                self.assertIn(f'test.skipIf(process.env.CORRAL_PI_SLOW === "0")("{name}"', source)
                self.assertTrue(reason.startswith("T-"), reason)

    def test_time_budget_reports_and_preserves_actual_failure(self):
        # Waiting is not load generation. Crossing a time threshold cannot change status.
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(gate_timer.run([sys.executable, "-c", "import time; time.sleep(.1)"], 0.05), 0)
            self.assertEqual(gate_timer.run([sys.executable, "-c", "raise SystemExit(7)"], 1), 7)

    def test_pi_quick_selection_follows_transitive_consumers_and_contract_roles(self):
        self.write("packages/corral-pi/src/value.ts", "export const value = 1;\n")
        self.write("packages/corral-pi/src/use.ts", 'import {value} from "./value.ts";\n')
        self.write("packages/corral-pi/test/value.test.ts", 'import "../src/use.ts";\n')
        self.write("packages/corral-pi/src/roles/worker/worker.test.ts", "// contract consumer\n")
        self.assertEqual(gate_pi.selection(["packages/corral-pi/src/value.ts"]), ["./test/value.test.ts"])
        self.assertEqual(gate_pi.selection(["packages/corral-pi/assets/worker-contract.md"]),
                         ["./src/roles/worker/worker.test.ts"])
        self.assertEqual(gate_pi.selection(["packages/corral-pi/bun.lock"]), [])
        self.assertEqual(gate_pi.selection(["crates/corral-protocol/src/lib.rs",
                                            "packages/corral-pi/src/value.ts"]), [])

    def test_nextest_candidate_existing_and_exception_times_are_report_only(self):
        config = tomllib.loads(Path(".config/nextest.toml").read_text())
        self.assertEqual(config["profile"]["default"]["slow-timeout"], "10s")
        self.write("Cargo.toml", '[package]\nname="cap-fixture"\nversion="0.0.0"\nedition="2024"\n[workspace]\n[lib]\npath="src.rs"\n')
        existing = "#[test] fn existing() { std::thread::sleep(std::time::Duration::from_millis(200)); }\n"
        self.write("src.rs", existing)
        self.commit()
        baseline = self.git("rev-parse", "HEAD").strip()
        self.write("src.rs", existing + "#[test] fn ordinary() { std::thread::sleep(std::time::Duration::from_millis(200)); }\n"
                   "#[test] fn exception() { std::thread::sleep(std::time::Duration::from_millis(200)); }\n")
        self.write(".config/nextest.toml", '[profile.default]\nslow-timeout="50ms"\n'
                   '[profile.default.junit]\npath="junit.xml"\n'
                   '[[profile.default.overrides]]\nfilter="test(=exception)"\nslow-timeout="30s"\n')
        self.write(".config/gate.toml", "[tests]\nordinary_seconds=0.05\n")
        env = {**os.environ, "RUSTC_WRAPPER": ""}
        def cargo(*args):
            return subprocess.run(["cargo", *args], stdin=subprocess.DEVNULL, capture_output=True,
                                  text=True, env=env, check=False, timeout=60)
        for file, args in (("cargo.json", ("metadata", "--format-version", "1")),
                           ("binaries.json", ("nextest", "list", "--lib", "--list-type", "binaries-only", "--message-format", "json"))):
            result = cargo(*args)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.write(file, result.stdout)
        with patch.dict(os.environ, {"CORRAL_INTEGRATION_BASE": baseline}):
            gate_case.prepare(Path("case.json"), Path("cargo.json"), Path("binaries.json"))
        config = json.loads(Path("case.json").read_text())
        run = {"RUSTC_WRAPPER": "", "CORRAL_TEST_BUDGET_STATE": str(Path("budget.json").resolve()),
               "CORRAL_GATE_BINARIES_METADATA": str(Path("binaries.json").resolve())}
        for quiet in (True, False):
            # Mock the recorded load, never generate host load or add a production test
            # hook. Both cases use actual nextest and the report it writes.
            self.write(config["samples"], json.dumps({"at": 0, "quiet": quiet,
                                                      "load_per_core": 0.5 if quiet else 2.0}) + "\n")
            with patch.dict(os.environ, run):
                code, report = gate_case.observed("default", [
                    "cargo", "nextest", "run", "--cargo-metadata", "cargo.json",
                    "--binaries-metadata", "binaries.json"])
            self.assertEqual(code, 0)
            self.assertEqual(sorted((case["test"][1], case["passed"]) for case in gate_case.cases(report)),
                             [("exception", True), ("existing", True), ("ordinary", True)])
        rows = [json.loads(line) for line in Path(config["metrics"]).read_text().splitlines()]
        existing_rows = [row for row in rows if row["test"][1] == "existing"]
        self.assertEqual([row["busy_exempt"] for row in existing_rows], [False, True])
        self.assertTrue(all(row["classification"] == "existing-report" and row["status"] == "passed"
                            and row["budget_exceeded"] and row["report_only"] for row in existing_rows))
        candidate_rows = [row for row in rows if row["test"][1] == "ordinary"]
        self.assertEqual(len(candidate_rows), 2)
        self.assertTrue(all(row["status"] == "passed" and row["budget_exceeded"] and row["report_only"]
                            for row in candidate_rows))
        with patch.dict(os.environ, {"CORRAL_GATE_ATTEMPT": "ratchet-fixture"}), contextlib.redirect_stdout(io.StringIO()):
            gate_timer.cost_audit(config, rows)
        self.assertIn("cap-fixture existing", Path(".evidence/ratchet-fixture-existing-test-costs.md").read_text())

    def test_under_limit_candidate_is_reported_but_not_gardening_overrun(self):
        metrics = Path('case-metrics.jsonl')
        self.write('junit.xml', '<testsuites><testsuite name="fixture">'
                   '<testcase name="candidate" time="0.1"/><testcase name="existing" time="0.1"/>'
                   '</testsuite></testsuites>')
        self.write('case.json', json.dumps({
            'ratchet_base': 'fixture', 'seconds': 10, 'exemptions': [],
            'enforce': [['fixture', 'candidate']], 'metrics': str(metrics.resolve()),
            'samples': str(Path('load-samples.jsonl').resolve())}))
        gate_case.harvest(Path('case.json'), Path('junit.xml'))
        rows = [json.loads(line) for line in metrics.read_text().splitlines()]
        self.assertEqual([row['test'] for row in rows], [['fixture', 'candidate']])
        self.write('budget.json', json.dumps({'tier': 'quick', 'measured': 1, 'budgeted': 1,
                                              'compile': 0, 'limit': 180}))
        with tempfile.TemporaryFile(mode='w+') as output, patch.dict(os.environ, {'CORRAL_GATE_ATTEMPT': 'fixture'}):
            with contextlib.redirect_stdout(output):
                gate_timer.report(Path('budget.json'))
            output.seek(0)
            self.assertIn('"test": ["fixture", "candidate"]', output.read())
        audit = Path('.evidence/fixture-existing-test-costs.md').read_text()
        self.assertNotIn('fixture candidate', audit)
        self.assertNotIn('fixture existing', audit)

    def test_prebuilt_nextest_runs_without_compiler_or_source(self):
        self.write("Cargo.toml", '[package]\nname="reuse-fixture"\nversion="0.0.0"\nedition="2024"\n[workspace]\n[lib]\npath="src.rs"\n')
        self.write("src.rs", "#[test] fn cached() {}\n")
        self.write(".config/nextest.toml", "[profile.default]\ntest-threads=1\n")
        env = {**os.environ, "RUSTC_WRAPPER": "", "CARGO_TARGET_DIR": str(Path("target").resolve())}
        def run(*args):
            result = subprocess.run(["cargo", *args], stdin=subprocess.DEVNULL, capture_output=True,
                                    text=True, env=env, check=False, timeout=60)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            return result
        self.write("cargo.json", run("metadata", "--format-version", "1").stdout)
        self.write("binaries.json", run("nextest", "list", "--lib", "--list-type", "binaries-only",
                                        "--message-format", "json").stdout)
        Path("src.rs").unlink()
        result = run("nextest", "run", "--cargo-metadata", "cargo.json",
                     "--binaries-metadata", "binaries.json")
        self.assertIn("1 passed", result.stderr)
        self.assertNotIn("Compiling", result.stderr)

    def test_prebuilt_junit_handoff_uses_workspace_store_for_both_targets(self):
        for target in (None, "custom-target"):
            with self.subTest(target=target), tempfile.TemporaryDirectory(dir=".") as workspace, \
                    contextlib.chdir(workspace):
                self.write("Cargo.toml", '[package]\nname="junit-fixture"\nversion="0.0.0"\nedition="2024"\n')
                self.write("src/lib.rs", '#[test] fn passing() {}\n'
                           '#[test] fn broken() { panic!("ordinary failure"); }\n'
                           '#[test] fn flaky() { panic!("quarantined failure"); }\n')
                self.write(".config/nextest.toml", '[profile.default.junit]\npath="junit.xml"\n')
                Path("scripts").symlink_to(ROOT / "scripts", target_is_directory=True)
                env = {k: v for k, v in os.environ.items()
                       if k not in {"CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_BUILD_DIR",
                                    "NEXTEST_PROFILE", "CORRAL_ALLOW_EMPTY_ORDINARY"}}
                if target:
                    env["CARGO_TARGET_DIR"] = str(Path(target).resolve())
                env.update(CARGO_HOME=str(Path("cargo-home").resolve()), RUSTC_WRAPPER="",
                           NEXTEST_USER_CONFIG_FILE="none",
                           CORRAL_TEST_BUDGET_STATE=str(Path("budget.json").resolve()),
                           CORRAL_GATE_BINARIES_METADATA=str(Path("binaries.json").resolve()),
                           CORRAL_GATE_REPAIR="1")

                def run(*args):
                    return subprocess.run(args, stdin=subprocess.DEVNULL, capture_output=True,
                                          text=True, env=env, check=False, timeout=60)

                for file, args in (("cargo.json", ("metadata", "--format-version", "1")),
                                   ("binaries.json", ("nextest", "list", "--list-type", "binaries-only",
                                                      "--message-format", "json"))):
                    result = run("cargo", *args)
                    self.assertEqual(result.returncode, 0, result.stderr)
                    self.write(file, result.stdout)
                binary_target = Path(json.loads(Path("binaries.json").read_text())
                                     ["rust-build-meta"]["target-directory"])
                self.assertEqual(binary_target, Path(target or "target").resolve())
                # Seed both locations with newer, misleading reports. Only nextest's store
                # may be cleared; the report relative to a custom binary target is unrelated.
                report = Path("target/nextest/default/junit.xml")
                decoy = binary_target / "nextest/default/junit.xml"
                stale = ('<testsuites><testsuite name="junit-fixture">'
                         '<testcase name="missing" time="99"/><testcase name="stale"><failure/></testcase>'
                         '</testsuite></testsuites>')
                for path in (report, decoy):
                    self.write(path, stale)
                self.write("case.json", json.dumps({
                    "seconds": 10, "exemptions": [], "metrics": "metrics.jsonl", "samples": "samples.jsonl",
                    "enforce": [["junit-fixture", name] for name in ("broken", "flaky", "passing")],
                }))

                prebuilt = ("cargo", "nextest", "run", "--profile", "default",
                            "--cargo-metadata", "cargo.json", "--binaries-metadata", "binaries.json")
                result = run(sys.executable, str(ROOT / "scripts/gate_case.py"), "run", "default", "--",
                             *prebuilt, "--no-tests", "pass", "-E", "none()")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertFalse(report.exists() and gate_case.cases(report))
                self.assertFalse(Path("metrics.jsonl").exists())

                def quarantine(selection, *names):
                    self.write(".config/gate-quarantine.toml", "tests = [" + ",".join(
                        f'{{binary="junit-fixture",test="{name}",fix="T-1"}}' for name in names) + "]\n")
                    return run(sys.executable, str(ROOT / "scripts/gate_quarantine.py"), selection, *prebuilt)

                result = quarantine("test(=broken)", "flaky")
                self.assertEqual(result.returncode, 100, result.stderr)
                # The last run overwrites the ordinary report, so repair must have read it first.
                self.assertEqual([(c["test"][1], c["passed"]) for c in gate_case.cases(report)],
                                 [("flaky", False)])
                self.assertIn("QUARANTINED FAIL junit-fixture flaky", result.stdout)
                self.assertIn("test(=broken)", result.stderr)
                self.assertNotIn("test(=stale)", result.stderr)
                self.assertNotIn("test(=flaky)", result.stderr)
                rows = [json.loads(line) for line in Path("metrics.jsonl").read_text().splitlines()]
                self.assertEqual([(row["test"][1], row["status"]) for row in rows],
                                 [("broken", "failed"), ("flaky", "failed")])
                result = quarantine("test(=passing)", "flaky", "missing")
                self.assertEqual(result.returncode, 1, result.stderr)
                self.assertIn("QUARANTINED FAIL junit-fixture flaky", result.stdout)
                self.assertIn("QUARANTINED ERROR junit-fixture missing", result.stdout)
                if target:
                    self.assertEqual(decoy.read_text(), stale)

    def test_budget_excludes_compilation_and_busy_host_runtime(self):
        state = Path("budget.json")
        quiet = {"quiet": True, "load_per_core": 0.5, "load1": 1.0, "cores": 2}
        busy = {"quiet": False, "load_per_core": 2.0, "load1": 4.0, "cores": 2}
        with patch.object(gate_timer, "load_snapshot", return_value=quiet), \
             contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            gate_timer.initialize(state, "quick")
            data = json.loads(state.read_text())
            data["limit"] = 0.05
            state.write_text(json.dumps(data))
            self.assertEqual(gate_timer.phase(state, "cold-compile",
                             [sys.executable, "-c", "import time; time.sleep(.1)"], compile_only=True), 0)
            self.assertEqual(json.loads(state.read_text())["budgeted"], 0)
            self.assertEqual(gate_timer.phase(state, "quiet-tests",
                             [sys.executable, "-c", "import time; time.sleep(.1)"]), 0)
            ended = json.loads(state.read_text())["phases"][-1]
            self.assertFalse(ended["busy_exempt"])
            self.assertTrue(ended["budget_exceeded"])
            self.assertTrue(ended["report_only"])
            self.assertIsNone(ended["enforcement_load"])
        with patch.object(gate_timer, "load_snapshot", return_value=busy), contextlib.redirect_stdout(io.StringIO()):
            before = json.loads(state.read_text())["budgeted"]
            self.assertEqual(gate_timer.phase(state, "busy-tests",
                             [sys.executable, "-c", "import time; time.sleep(.1)"]), 0)
            data = json.loads(state.read_text())
            self.assertEqual(data["budgeted"], before)
            self.assertTrue(data["phases"][-1]["busy_exempt"])
        with patch.object(gate_timer.os, "getloadavg", side_effect=OSError("unavailable")):
            self.assertFalse(gate_timer.load_snapshot()["quiet"])

    def test_ratchet_distinguishes_modified_and_added_tests_from_existing_and_other_targets(self):
        before = '''mod tests {
#[test] fn same() { let _ = r#"} #[test] fn phantom() {}"#; let _ = '{'; }
#[test] fn changed() { assert_eq!(1, 1); }
}
fn helper() {}
'''
        self.write("src.rs", before)
        self.write("other.rs", before)
        self.commit()
        base = self.git("rev-parse", "HEAD").strip()
        self.write("src.rs", before.replace("assert_eq!(1, 1)", "assert_eq!(2, 1)")
                   + "#[test] fn added() {}\n")
        cargo = {"packages": [{"id": "pkg", "targets": [
            {"name": name, "kind": [kind], "src_path": str(Path(file).resolve())}
            for name, kind, file in (("unit", "lib", "src.rs"), ("other", "test", "other.rs"))]}]}
        binaries = {"rust-binaries": {binary: {"package-id": "pkg", "kind": kind, "binary-name": name}
                    for binary, kind, name in (("pkg", "lib", "unit"), ("pkg::other", "test", "other"))}}
        suites = {binary: {"testcases": {name: {} for name in ("tests::same", "tests::changed", "added")}}
                  for binary in binaries["rust-binaries"]}
        with patch.dict(os.environ, {"CORRAL_INTEGRATION_BASE": base}):
            enforce, observed = gate_ratchet.candidate_tests(cargo, binaries, suites)
        self.assertEqual(observed, base)
        self.assertEqual(enforce, [["pkg", "added"], ["pkg", "tests::changed"]])

    def test_added_suite_cost_reports_missing_justification_without_failing(self):
        self.write("src.rs", "#[test]\nfn catches_named_defect() {}\n")
        self.commit()
        self.assertEqual(test_cost.added_tests(self.base), {"catches_named_defect"})
        self.write("attempt.log", "        PASS [ 35.000s] (1/1) pkg module::catches_named_defect\n")
        env = {"CORRAL_INTEGRATION_BASE": self.base, "CORRAL_GATE_CONTEXT": str(Path("attempt.context.json").resolve())}
        with patch.dict(os.environ, env), contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(test_cost.report("default"), 0)
            self.write("report.md", "Test-cost justification: named defect requires a process boundary.\n")
            self.commit()
            self.assertEqual(test_cost.report("default"), 0)


if __name__ == "__main__":
    unittest.main()
