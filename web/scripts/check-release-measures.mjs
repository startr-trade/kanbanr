#!/usr/bin/env node
//
// The Releases page's Measures section (FTR-127 R-5):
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

const view = {
  version: "v0.9.0",
  run: {
    version: "v0.9.0",
    derived_at: "2026-12-18T10:02:11Z",
    records: [
      { kind: "hosted_run", id: "1", sha256: "a".repeat(64) },
      { kind: "touches", id: "touches", sha256: "b".repeat(64) },
    ],
    outcomes: {
      o1: { recorded: 5, pushes: 2, unrecorded: 1, total: 8 },
      o2: { touches: 3, overrides: 1 },
      o3: 0,
      o4: 1,
      o6: { longest_s: 3000, loops: 1, open: 0 },
    },
    notes: ["O5: no local gate times (local/gate-*.time), so it is not derived"],
  },
  targets: { o1: 8, o2: 1, o3: 0, o4: 0, o6_minutes: 90 },
  previous: { version: "v0.8.0", derived_at: "2026-11-27T10:00:00Z", outcomes: { o2: { touches: 9, overrides: 2 }, o1: { recorded: 22, pushes: 3, unrecorded: 0, total: 25 } } },
  quiet_checks: ["CI: fmt"],
};

const r1 = "web::release_measures_puts_the_fix_loop_touches_first_and_marks_each_outcome_against_its_target";
const rows = measureRows(view);
const by = Object.fromEntries(rows.map((r) => [r.key, r]));
check(`${r1} (nine rows)`, rows.length === 9, rows.length);
check(`${r1} (O2 first)`, rows[0]?.key === "O2" && rows[0].name === "Person touches per CI failure", JSON.stringify(rows[0]));
check(`${r1} (over target)`, by.O2.pill === "over target" && by.O2.tone === "warn" && by.O2.target === "1", JSON.stringify(by.O2));
check(`${r1} (within target)`, by.O1.pill === "within target" && by.O1.tone === "ok", JSON.stringify(by.O1));
check(`${r1} (zero target met)`, by.O3.pill === "within target", JSON.stringify(by.O3));
check(`${r1} (red run over zero)`, by.O4.pill === "over target", JSON.stringify(by.O4));
check(`${r1} (minutes against target)`, by.O6.pill === "within target" && by.O6.value === "0 h 50 min", JSON.stringify(by.O6));
check(`${r1} (absent, no target)`, by.O5.value === "absent" && by.O5.pill === "no target" && by.O5.tone === "neutral", JSON.stringify(by.O5));
check(`${r1} (no target set)`, by.O8.target === "—" && by.O8.pill === "no target", JSON.stringify(by.O8));
check(`${r1} (previous value)`, by.O2.previous === "9 (2 overrides)" && by.O7.previous === "—", JSON.stringify(by.O2));
check(`${r1} (derived line)`, derivedLine(view) === "Derived 2026-12-18T10:02:11Z from 2 raw records", derivedLine(view));

const shown = await render("src/pages/releases/ReleaseMeasures.tsx", "MeasuresBody", { view });
const doc = shown.document;
const heads = [...doc.querySelectorAll("tbody th")].map((th) => th.textContent);
check(`${r1} (rendered O2 first)`, heads[0] === "O2 Person touches per CI failure", JSON.stringify(heads));
const colHeads = [...doc.querySelectorAll("thead th")].map((th) => th.textContent);
check(`${r1} (previous release named)`, colHeads.includes("v0.8.0"), JSON.stringify(colHeads));
const pills = [...doc.querySelectorAll("tbody tr")].map((tr) => tr.lastElementChild?.textContent);
check(`${r1} (pill per row)`, pills.length === 9 && pills.every((p) => /within target|over target|no target/.test(p ?? "")), JSON.stringify(pills));
check(`${r1} (notes and quiet checks)`, shown.html.includes("O5: no local gate times") && shown.html.includes("CI: fmt"), "missing");

const r2 = "web::release_measures_says_so_when_nothing_is_derived";
const nothing = { version: "v0.9.0", run: null, targets: { o2: 1 }, previous: null, quiet_checks: [] };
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
