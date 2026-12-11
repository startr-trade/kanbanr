#!/usr/bin/env node
//
// Imported history's dates on the monitor (FTR-131 R-6): an item, a move or a release the
// onboarding import recorded shows its original date with the word "imported" and the import day
// beside it; one recorded live shows its date alone.
//   web::imported_dates_are_labelled_with_the_import_day
//   web::an_imported_item_shows_its_original_creation_and_moves
//   web::a_release_from_history_says_so_beside_its_own_date
//   web::the_board_and_overview_mark_imported_history
//   web::a_release_from_history_draws_no_stage_track_and_names_its_source
// The pure labels are checked, then the components that show them, rendered without a daemon.
//
// Usage: npm run check:imported-dates
import { NO_STAGES_RUN, createdLabel, isImported, moveLabel, recordedFrom, shippedLabel } from "../src/importedDates.ts";
import { headerChips, stepperSteps } from "../src/releaseTabs.ts";
import { render, closeRender } from "./lib/render.mjs";

let failed = 0;
function check(name, ok, detail) {
  if (ok) console.log(`ok   ${name}`);
  else {
    failed++;
    console.error(`FAIL ${name}: ${detail}`);
  }
}

const IMPORTED_ON = "2026-12-11T06:30:12Z";
const imported = {
  created_at: "2026-03-02T09:14:00Z",
  recorded_at: IMPORTED_ON,
  history: [
    { at: "2026-03-05T10:00:00Z", from: "Planned", to: "In Progress", recorded_at: IMPORTED_ON },
    { at: "2026-04-20T16:02:00Z", from: "In Progress", to: "Completed", recorded_at: IMPORTED_ON },
  ],
};
const live = { created_at: "2026-12-10T08:00:00Z", history: [{ at: "2026-12-10T09:00:00Z", from: "Planned", to: "In Progress" }] };

const r1 = "web::imported_dates_are_labelled_with_the_import_day";
check(`${r1} (imported item)`, createdLabel(imported) === "Created 2026-03-02, imported 2026-12-11", createdLabel(imported));
check(`${r1} (live item)`, createdLabel(live) === "Created 2026-12-10", createdLabel(live));
check(`${r1} (imported move)`, moveLabel(imported.history[0]) === "2026-03-05 Planned → In Progress, imported 2026-12-11", moveLabel(imported.history[0]));
check(`${r1} (live move)`, moveLabel(live.history[0]) === "2026-12-10 Planned → In Progress", moveLabel(live.history[0]));
check(`${r1} (release from history)`, shippedLabel({ shipped_at: "2026-04-21T08:00:00Z", recorded_at: IMPORTED_ON }) === "shipped 2026-04-21, imported 2026-12-11", "");
check(`${r1} (release shipped on the board)`, shippedLabel({ shipped_at: "2026-12-01T08:00:00Z" }) === "shipped 2026-12-01", "");
check(`${r1} (not shipped)`, shippedLabel({}) === null, "");
check(`${r1} (isImported)`, isImported({ imported: true }) && isImported({ recorded_at: IMPORTED_ON }) && !isImported({ recorded_at: "" }) && !isImported({}) && !isImported(null), "");

const r2 = "web::an_imported_item_shows_its_original_creation_and_moves";
const shown = await render("src/pages/FeaturePage.tsx", "ImportedHistory", { feature: imported });
const text = shown.document.body.textContent;
check(`${r2} (labelled imported)`, shown.document.querySelector(".chip")?.textContent === "imported", shown.html);
check(`${r2} (created, imported)`, text.includes("Created 2026-03-02, imported 2026-12-11"), text);
const moves = [...shown.document.querySelectorAll(".imported-moves li")].map((li) => li.textContent);
check(
  `${r2} (each move on its own date, marked)`,
  moves.length === 2 && moves[0] === "2026-03-05 Planned → In Progress, imported 2026-12-11" && moves[1] === "2026-04-20 In Progress → Completed, imported 2026-12-11",
  JSON.stringify(moves),
);
const none = await render("src/pages/FeaturePage.tsx", "ImportedHistory", { feature: live });
check(`${r2} (nothing for a live item)`, none.html === "", none.html);

const r3 = "web::a_release_from_history_says_so_beside_its_own_date";
const fromHistory = {
  version: "v0.3.0",
  state: "shipped",
  shipped_at: "2026-04-21T08:00:00Z",
  recorded_at: IMPORTED_ON,
  tag: "v0.3.0",
  items: ["FEAT-001"],
  finished: 1,
};
const chips = headerChips(fromHistory, ["candidate", "released"]);
const byKey = Object.fromEntries(chips.map((c) => [c.key, c.text]));
check(`${r3} (shipped on its own day, imported)`, byKey.shipped === "shipped 2026-04-21, imported 2026-12-11", JSON.stringify(byKey));
check(`${r3} (from history)`, byKey.history === "from history", JSON.stringify(byKey));
check(`${r3} (no stage chip: it never passed through the stages)`, !("stage" in byKey), JSON.stringify(byKey));
const onBoard = Object.fromEntries(headerChips({ ...fromHistory, recorded_at: undefined }, ["candidate"]).map((c) => [c.key, c.text]));
check(`${r3} (a release shipped on the board is unchanged)`, onBoard.shipped === "shipped 2026-04-21" && !("history" in onBoard), JSON.stringify(onBoard));

const r5 = "web::a_release_from_history_draws_no_stage_track_and_names_its_source";
const sourced = { ...fromHistory, source: { system: "github", ref: "owner/shop@v0.3.0", url: "https://example.invalid/owner/shop/releases/v0.3.0", imported_at: IMPORTED_ON, key: "github:owner/shop@v0.3.0" } };
check(`${r5} (no stage steps)`, stepperSteps(sourced, ["candidate", "main", "tag"]).length === 0, JSON.stringify(stepperSteps(sourced, ["candidate", "main", "tag"])));
check(`${r5} (a release shipped on the board keeps its steps)`, stepperSteps({ ...sourced, recorded_at: undefined }, ["candidate", "main", "tag"]).length === 3, "");
check(`${r5} (source named)`, recordedFrom(sourced)?.text === "Recorded from owner/shop@v0.3.0 (github)", JSON.stringify(recordedFrom(sourced)));
const ctx = { stages: ["candidate", "main", "tag"], project: "shop", writable: true, gates: [], who: "", busy: null, outcome: {}, prepared: [], shown: {}, onPromote() {}, onShown() {}, onRemove() {}, removable: () => false };
const rowShown = await render("src/pages/releases/ReleaseRow.tsx", "ReleaseRow", { ctx, release: sourced, scope: "past", next: "tag", open: false, onToggle() {} });
const rowText = rowShown.document.body.textContent;
check(`${r5} (says no stages were run)`, rowText.includes(NO_STAGES_RUN) && NO_STAGES_RUN === "Recorded from history: no release stages were run.", rowText);
check(`${r5} (no stage track drawn)`, !/\bdone\b/.test(rowText) && !rowText.includes("candidate"), rowText);
check(`${r5} (no promote control)`, rowShown.document.querySelectorAll("button").length <= 1 && !/Promote/.test(rowText), rowShown.html);
const link = rowShown.document.querySelector(".release-history a");
check(`${r5} (source linked)`, link?.getAttribute("href") === sourced.source.url && link?.textContent === "Recorded from owner/shop@v0.3.0 (github)", rowShown.html);

const r4 = "web::the_board_and_overview_mark_imported_history";
const item = (extra) => ({ code: "FEAT-001", title: "Cart page", status: "Completed", milestone: "MS-001", done: 0, total: 0, created_at: "2026-03-02T09:14:00Z", entered_on: "2026-04-20", ...extra });
const row = (i) => ({ item: i, card: null, next: undefined, known: false, daysIn: 235, blockedBy: null, blockedByStatus: null, agent: null, critical: false, idle: false, changed: false });
const onBoardRow = await render("src/pages/board/BoardRow.tsx", "BoardRow", { project: "shop", b: row(item({ imported: true })), finished: true });
const facts = [...onBoardRow.document.querySelectorAll(".board-row-fact")].map((f) => f.textContent);
check(`${r4} (board row says imported)`, facts.includes("imported"), JSON.stringify(facts));
const liveRow = await render("src/pages/board/BoardRow.tsx", "BoardRow", { project: "shop", b: row(item({})), finished: true });
check(`${r4} (a live row does not)`, ![...liveRow.document.querySelectorAll(".board-row-fact")].some((f) => f.textContent === "imported"), liveRow.html);
check(`${r4} (overview recent row)`, isImported({ at: "2026-04-21T08:00:00Z", kind: "shipped", words: "v0.3.0 shipped as v0.3.0 (imported)", to: "/", imported: true }), "");

await closeRender();
if (failed) {
  console.error(`\n${failed} check(s) failed`);
  process.exit(1);
}
console.log("\nimported dates: all checks passed");
