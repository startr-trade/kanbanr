/**
 * Imported history's dates (FTR-131). The onboarding import records an item, a move or a release
 * under its original date and stamps `recorded_at` beside it; an entry with `recorded_at` (or a
 * read that says `imported`) is imported. Wherever such a date is shown, the word "imported" and
 * the import day go beside it, so an original date is never read as one the board watched.
 */

const day = (ts?: string | null): string => (ts ?? "").slice(0, 10);

/** Recorded by the onboarding import: it carries `recorded_at`, or a read marks it `imported`. */
export function isImported(x: { recorded_at?: string | null; imported?: boolean | null } | null | undefined): boolean {
  if (!x) return false;
  return x.imported === true || (typeof x.recorded_at === "string" && x.recorded_at.trim() !== "");
}

/** "Created 2026-03-02", or "Created 2026-03-02, imported 2026-12-11" for an imported item. */
export function createdLabel(item: { created_at: string; recorded_at?: string | null }): string {
  const created = `Created ${day(item.created_at)}`;
  return isImported(item) ? `${created}, imported ${day(item.recorded_at)}` : created;
}

/** "shipped 2026-04-21", or "shipped 2026-04-21, imported 2026-12-11" for a release recorded
 * from history; null when it has not shipped. */
export function shippedLabel(release: { shipped_at?: string | null; recorded_at?: string | null }): string | null {
  if (!release.shipped_at) return null;
  const shipped = `shipped ${day(release.shipped_at)}`;
  return isImported(release) ? `${shipped}, imported ${day(release.recorded_at)}` : shipped;
}

/** One status move as a line: "2026-03-05 Planned → In Progress", with ", imported <day>" when the
 * onboarding import recorded it. */
export function moveLabel(t: { at: string; from: string; to: string; recorded_at?: string | null }): string {
  const line = `${day(t.at)} ${t.from} → ${t.to}`;
  return isImported(t) ? `${line}, imported ${day(t.recorded_at)}` : line;
}

/** What a release recorded from history shows in place of its stage track: it ran none. */
export const NO_STAGES_RUN = "Recorded from history: no release stages were run.";

/** Where a release recorded from history came from: its source's ref and system, and the link
 * when the source has one; null when it names none. */
export function recordedFrom(release: {
  source?: { system: string; ref?: string; url?: string | null } | null;
}): { text: string; url: string | null } | null {
  const src = release.source;
  if (!src) return null;
  return { text: `Recorded from ${src.ref ?? ""} (${src.system})`, url: src.url ?? null };
}
