/**
 * The Releases page's Measures section, as pure formatting (FTR-127): one row per release outcome,
 * O2 first (the number to watch), each with its value, this release's target, the previous
 * release's value and a pill saying whether it is within its target.
 */
import type { MeasureOutcomes, MeasuresView } from "./types.ts";
import type { Tone } from "./ui/tone.ts";

export type MeasurePill = "within target" | "over target" | "no target";

export interface MeasureRow {
  key: string;
  name: string;
  /** The value as shown, or "absent" when its inputs were missing. */
  value: string;
  target: string;
  previous: string;
  pill: MeasurePill;
  tone: Tone;
}

interface Figure {
  text: string;
  /** What is compared with the target. */
  n: number;
}

function hm(secs: number): string {
  const m = Math.floor(Math.max(0, secs) / 60);
  return `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, "0")} min`;
}

/** Each outcome: its key, its name, the target key it is marked against, and its figure. */
const OUTCOMES: { key: string; name: string; target: string; figure: (o: MeasureOutcomes) => Figure | null }[] = [
  {
    key: "O2",
    name: "Person touches per CI failure",
    target: "o2",
    figure: (o) => (o.o2 ? { text: `${o.o2.touches} (${o.o2.overrides} overrides)`, n: o.o2.touches } : null),
  },
  {
    key: "O1",
    name: "Person touches per release",
    target: "o1",
    figure: (o) =>
      o.o1
        ? { text: `${o.o1.total} (${o.o1.recorded} recorded, ${o.o1.pushes} pushes, ${o.o1.unrecorded} unrecorded)`, n: o.o1.total }
        : null,
  },
  {
    key: "O3",
    name: "Log transfers through the session",
    target: "o3",
    figure: (o) => (o.o3 != null ? { text: String(o.o3), n: o.o3 } : null),
  },
  {
    key: "O4",
    name: "Red runs on main",
    target: "o4",
    figure: (o) => (o.o4 != null ? { text: String(o.o4), n: o.o4 } : null),
  },
  {
    key: "O5",
    name: "Intent to tag",
    target: "o5_hours",
    figure: (o) =>
      o.o5
        ? { text: `${hm(o.o5.total_s)} (machine ${hm(o.o5.machine_s)}, waiting ${hm(o.o5.waiting_s)})`, n: o.o5.total_s / 3600 }
        : null,
  },
  {
    key: "O6",
    name: "Fix-loop length",
    target: "o6_minutes",
    figure: (o) => {
      if (!o.o6) return null;
      const open = o.o6.open > 0 ? `, ${o.o6.open} open` : "";
      return o.o6.longest_s != null
        ? { text: `${hm(o.o6.longest_s)}${open}`, n: o.o6.longest_s / 60 }
        : { text: `no loop closed${open}`, n: 0 };
    },
  },
  {
    key: "O7",
    name: "Compute per release",
    target: "o7_minutes",
    figure: (o) => {
      if (!o.o7) return null;
      const by = Object.entries(o.o7.minutes_by_os)
        .map(([c, m]) => `${c} ${m}`)
        .join(", ");
      const cost = o.o7.cost_usd != null ? `, $${o.o7.cost_usd.toFixed(2)}` : "";
      return { text: `${o.o7.minutes} min${by ? ` (${by})` : ""}${cost}`, n: o.o7.minutes };
    },
  },
  {
    key: "O8",
    name: "Builds per key",
    target: "o8_builds_per_key",
    figure: (o) =>
      o.o8
        ? {
            text: `${o.o8.per_key_max} (tag build ${o.o8.tag_build_minutes} min, reruns ${o.o8.rerun_minutes} min)`,
            n: o.o8.per_key_max,
          }
        : null,
  },
  {
    key: "O9",
    name: "Escaped failures reaching main",
    target: "o9_reach_main",
    figure: (o) =>
      o.o9 ? { text: `${o.o9.reach_main} (${o.o9.tested.length} of ${o.o9.shipped.length} shipped tested)`, n: o.o9.reach_main } : null,
  },
];

const PILL_TONE: Record<MeasurePill, Tone> = {
  "within target": "ok",
  "over target": "warn",
  "no target": "neutral",
};

/** The nine rows, O2 first; none when nothing is derived yet. */
export function measureRows(view: MeasuresView): MeasureRow[] {
  const run = view.run;
  if (!run) return [];
  return OUTCOMES.map((o) => {
    const f = o.figure(run.outcomes);
    const prev = view.previous ? o.figure(view.previous.outcomes) : null;
    const target = view.targets[o.target];
    const pill: MeasurePill = target == null || !f ? "no target" : f.n <= target ? "within target" : "over target";
    return {
      key: o.key,
      name: o.name,
      value: f ? f.text : "absent",
      target: target == null ? "—" : String(target),
      previous: prev ? prev.text : "—",
      pill,
      tone: PILL_TONE[pill],
    };
  });
}

/** The line under the table: when and from how many raw records the shown result was derived. */
export function derivedLine(view: MeasuresView): string {
  return view.run ? `Derived ${view.run.derived_at} from ${view.run.records.length} raw records` : "";
}

/** What the section says when nothing is derived for the release. */
export function emptyLine(): string {
  return "No measures derived for this release yet.";
}
