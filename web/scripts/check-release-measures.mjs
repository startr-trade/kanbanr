#!/usr/bin/env node
//
// The Releases page's Measures section (FTR-127 R-5), rows O2 first, then O1, O3 to O9, as the view orders and judges them:
//   web::release_measures_puts_the_fix_loop_touches_first_and_marks_each_outcome_against_its_target
//   web::release_measures_says_so_when_nothing_is_derived
// The pure rows the page renders are checked, then the section itself, rendered without a daemon.
//
// Usage: npm run check:release-measures
import { measureRows, derivedLine, emptyLine } from "../src/releaseMeasures.ts";
import { render, closeRender } from "./lib/render.mjs";

let failed = 0;
function check(name, ok, detail) {
  if (ok) console.log(`ok   ${name}`);
  else {
    failed++;
    console.error(`FAIL ${name}: ${detail}`);
  }
}

// What the view sends: the rows ordered O2 first, then O1, O3 to O9, and judged by core (measures::outcome_rows).
const row = (key, name, value, target, previous, state) => ({ key, name, value, target, previous, state });
const view = {
  version: "v0.9.0",
  run: {
    version: "v0.9.0",
    derived_at: "2026-12-11T06:16:51.434161784Z",
    records: [
      { kind: "hosted_run", id: "1", sha256: "a".repeat(64) },
      { kind: "touches", id: "touches", sha256: "b".repeat(64) },
    ],
    outcomes: {},
    notes: ["O5: no local gate times (local/gate-*.time), so it is not derived"],
  },
  targets: { o1: 8, o2: 1, o3: 0, o4: 0, o5_hours: 12, o6_minutes: 90 },
  previous: { version: "v0.8.0", derived_at: "2026-11-27T10:00:00Z", outcomes: {} },
  quiet_checks: ["CI: fmt"],
  rows: [
    row("O2", "Person touches per CI failure", "3 (1 overrides)", "1", "9 (2 overrides)", "over target"),
    row("O1", "Person touches per release", "8 (5 recorded, 2 pushes, 1 unrecorded)", "8", "25 (22 recorded, 3 pushes, 0 unrecorded)", "within target"),
    row("O3", "Log transfers through the session", "0", "0", "3", "within target"),
    row("O4", "Red runs on main", "1", "0", "1", "over target"),
    row("O5", "Intent to tag", "not derived", "12 h", "31 h 53 min (machine 9 h 00 min, waiting 3 h 42 min)", "not derived"),
    row("O6", "Fix-loop length", "no loop closed", "90 min", "481 min", "nothing to measure"),
    row("O7", "Compute per release", "22 min (linux 8, windows 14)", "", "", "no target"),
    row("O8", "Builds per key", "1 (tag build 0 min, reruns 0 min)", "", "", "no target"),
    row("O9", "Escaped failures reaching main", "0 (0 of 0 shipped tested)", "", "", "no target"),
  ],
};

const r1 = "web::release_measures_puts_the_fix_loop_touches_first_and_marks_each_outcome_against_its_target";
const rows = measureRows(view);
const by = Object.fromEntries(rows.map((r) => [r.key, r]));
check(`${r1} (nine rows)`, rows.length === 9, rows.length);
check(`${r1} (O2 first, then O1, O3 to O9)`, rows.map((r) => r.key).join(",") === "O2,O1,O3,O4,O5,O6,O7,O8,O9", rows.map((r) => r.key).join(","));
check(`${r1} (over target)`, by.O2.pill === "over target" && by.O2.tone === "warn" && by.O2.target === "1", JSON.stringify(by.O2));
check(`${r1} (within target)`, by.O1.pill === "within target" && by.O1.tone === "ok", JSON.stringify(by.O1));
check(`${r1} (zero target met)`, by.O3.pill === "within target", JSON.stringify(by.O3));
check(`${r1} (red run over zero)`, by.O4.pill === "over target", JSON.stringify(by.O4));
check(`${r1} (not derived, though a target is set)`, by.O5.value === "not derived" && by.O5.pill === "not derived" && by.O5.tone === "neutral" && by.O5.target === "12 h", JSON.stringify(by.O5));
check(`${r1} (nothing to measure is not within target)`, by.O6.pill === "nothing to measure" && by.O6.tone === "neutral" && by.O6.target === "90 min", JSON.stringify(by.O6));
check(`${r1} (no target set)`, by.O8.target === "—" && by.O8.pill === "no target", JSON.stringify(by.O8));
check(`${r1} (previous value)`, by.O2.previous === "9 (2 overrides)" && by.O7.previous === "—", JSON.stringify(by.O2));
check(`${r1} (derived to the minute)`, derivedLine(view) === "Derived 2026-12-11 06:16 UTC from 2 raw records", derivedLine(view));

const shown = await render("src/pages/releases/ReleaseMeasures.tsx", "MeasuresBody", { view });
const doc = shown.document;
const heads = [...doc.querySelectorAll("tbody th")].map((th) => th.textContent);
check(`${r1} (rendered O2 first, then O1)`, heads[0] === "O2 Person touches per CI failure" && heads[1] === "O1 Person touches per release" && heads[8] === "O9 Escaped failures reaching main", JSON.stringify(heads));
const colHeads = [...doc.querySelectorAll("thead th")].map((th) => th.textContent);
check(`${r1} (previous release named)`, colHeads.includes("v0.8.0"), JSON.stringify(colHeads));
const pills = [...doc.querySelectorAll("tbody tr")].map((tr) => tr.lastElementChild?.textContent);
check(`${r1} (pill per row)`, pills.length === 9 && pills.every((p) => /within target|over target|no target|not derived|nothing to measure/.test(p ?? "")), JSON.stringify(pills));
check(`${r1} (notes and quiet checks)`, shown.html.includes("O5: no local gate times") && shown.html.includes("CI: fmt"), "missing");

const r2 = "web::release_measures_says_so_when_nothing_is_derived";
const nothing = { version: "v0.9.0", run: null, targets: { o2: 1 }, previous: null, quiet_checks: [], rows: [] };
check(`${r2} (no rows)`, measureRows(nothing).length === 0, measureRows(nothing).length);
const empty = await render("src/pages/releases/ReleaseMeasures.tsx", "MeasuresBody", { view: nothing });
check(`${r2} (says so)`, empty.document.body.textContent.includes(emptyLine()) && emptyLine() === "No measures derived for this release yet.", empty.html);
check(`${r2} (no table)`, empty.document.querySelector("table") === null, empty.html);

await closeRender();
if (failed) {
  console.error(`${failed} check(s) failed`);
  process.exit(1);
}
console.log("release measures: all checks passed");
