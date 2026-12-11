/**
 * The Releases page's Measures section, as pure formatting (FTR-127). The view orders and judges
 * the nine outcomes (O2 first, then O1, O3 to O9), so the page and `kanbanr release measures` agree; this only names
 * each row's pill tone and fills the empty cells.
 */
import { when } from "./agentScopes.ts";
import type { MeasuresView } from "./types.ts";
import type { Tone } from "./ui/tone.ts";

export type MeasurePill = "within target" | "over target" | "no target" | "not derived" | "nothing to measure";

export interface MeasureRow {
  key: string;
  name: string;
  /** The value with its unit, or "not derived". */
  value: string;
  target: string;
  previous: string;
  pill: MeasurePill;
  tone: Tone;
}

const PILL_TONE: Record<MeasurePill, Tone> = {
  "within target": "ok",
  "over target": "warn",
  "no target": "neutral",
  "not derived": "neutral",
  "nothing to measure": "neutral",
};

function pillOf(state: string): MeasurePill {
  return state in PILL_TONE ? (state as MeasurePill) : "no target";
}

/** The rows in the view's order; none when nothing is derived yet. */
export function measureRows(view: MeasuresView): MeasureRow[] {
  if (!view.run) return [];
  return view.rows.map((r) => {
    const pill = pillOf(r.state);
    return {
      key: r.key,
      name: r.name,
      value: r.value,
      target: r.target || "—",
      previous: r.previous || "—",
      pill,
      tone: PILL_TONE[pill],
    };
  });
}

/** The line under the table: when (to the minute) and from how many raw records. */
export function derivedLine(view: MeasuresView): string {
  return view.run ? `Derived ${when(view.run.derived_at)} from ${view.run.records.length} raw records` : "";
}

/** What the section says when nothing is derived for the release. */
export function emptyLine(): string {
  return "No measures derived for this release yet.";
}
