#!/usr/bin/env node
//
// The monitor's browser titles (DEF-131):
//   web::page_title_puts_the_context_first_then_project_then_product (R-1)
//   web::page_title_drops_empty_parts_and_cuts_long_names (R-3)
//   web::every_routed_page_sets_its_title (R-4): each component a route in main.tsx renders, from
//   web/src/pages/, calls usePageTitle(.
//
// Usage: npm run check:page-title
import { existsSync, readFileSync } from "node:fs";
import { MAX_PART, docTitle, pageTitle } from "../src/pageTitle.ts";

let failed = 0;
function check(name, ok, detail) {
  if (ok) console.log(`ok   ${name}`);
  else {
    failed++;
    console.error(`FAIL ${name}: ${detail}`);
  }
}
function eq(name, got, want) {
  check(name, got === want, `got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
}

// R-1: context first, then the project, then the product.
const r1 = "web::page_title_puts_the_context_first_then_project_then_product";
eq(`${r1} (item)`, pageTitle(["FTR-127 Release flow metrics"], "kanbanr"), "FTR-127 Release flow metrics · kanbanr — kanbanr");
eq(`${r1} (page)`, pageTitle(["Review"], "katalogr"), "Review · katalogr — kanbanr");
eq(`${r1} (state on the board)`, pageTitle(["In Progress", "Board"], "kanbanr"), "In Progress · Board · kanbanr — kanbanr");
eq(`${r1} (no project)`, pageTitle(["Portfolio"]), "Portfolio — kanbanr");
eq(`${r1} (nothing)`, pageTitle([]), "kanbanr");

// R-1: a doc is named by its front matter's title, else its first heading, else its file name.
eq(`${r1} (doc front matter)`, docTitle("---\ntitle: The monitor\nitems: [FTR-1]\n---\n# Other\n", "design/components/monitor.md"), "The monitor");
eq(`${r1} (doc heading)`, docTitle("Intro line\n\n# Data flow\n\ntext", "design/data-flow.md"), "Data flow");
eq(`${r1} (doc file name)`, docTitle("no heading here", "notes/today.md"), "today.md");
eq(`${r1} (doc not loaded)`, docTitle(undefined, "notes/today.md"), "today.md");

// R-3: empty parts leave no separator; a long name is cut at a word boundary with "…".
const r3 = "web::page_title_drops_empty_parts_and_cuts_long_names";
eq(`${r3} (empty parts)`, pageTitle([undefined, "", "   ", null, "Docs"], "kanbanr"), "Docs · kanbanr — kanbanr");
eq(`${r3} (empty project)`, pageTitle(["Portfolio"], ""), "Portfolio — kanbanr");
const long = "FTR-127 Release flow metrics on the Release page: intent to tag, CI iterations, person touches";
const cut = pageTitle([long], "kanbanr").split(" · ")[0];
check(`${r3} (long name cut)`, cut.length <= MAX_PART + 1 && cut.endsWith("…") && long.startsWith(cut.slice(0, -1)) && long[cut.length - 1] === " ",
  `cut to ${JSON.stringify(cut)}`);
const word = "x".repeat(90);
eq(`${r3} (one long word)`, pageTitle([word]), `${"x".repeat(MAX_PART)}… — kanbanr`);
eq(`${r3} (short name kept)`, pageTitle(["Plan"], "kanbanr"), "Plan · kanbanr — kanbanr");

// R-4: every routed page sets its title.
const r4 = "web::every_routed_page_sets_its_title";
const main = readFileSync(new URL("../src/main.tsx", import.meta.url), "utf8");
const imports = new Map([...main.matchAll(/import (\w+) from "\.\/pages\/([\w/]+)";/g)].map((m) => [m[1], m[2]]));
const routed = [...new Set([...main.matchAll(/element: <(\w+Page) \/>/g)].map((m) => m[1]))];
check(`${r4} (routes found)`, routed.length >= 15, `only ${routed.length} routed pages found in main.tsx`);
for (const page of routed) {
  const rel = imports.get(page);
  const file = rel && new URL(`../src/pages/${rel}.tsx`, import.meta.url);
  if (!file || !existsSync(file)) {
    check(`${r4} (${page})`, false, `no import of ${page} from ./pages/ in main.tsx`);
    continue;
  }
  check(`${r4} (${page})`, /\busePageTitle\(/.test(readFileSync(file, "utf8")), `pages/${rel}.tsx does not call usePageTitle(`);
}

if (failed) {
  console.error(`${failed} check(s) failed`);
  process.exit(1);
}
