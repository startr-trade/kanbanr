// The browser title of each monitor page (DEF-131): what the page shows, most specific first, then
// the project, then the product — "FTR-127 Release flow metrics · kanbanr — kanbanr". The title is
// set from the URL as soon as the route changes and gains the loaded name when the data arrives;
// the hook that sets it is usePageTitle.ts.

/** The product name every title ends with, and the whole title before any page sets one. */
export const PRODUCT = "kanbanr";

/** A name longer than this is cut at a word boundary, with "…" (DEF-131 R-3). */
export const MAX_PART = 60;

/** `text` cut to at most MAX_PART characters at a word boundary, ending in "…" when cut. */
export function cutPart(text: string, max: number = MAX_PART): string {
  if (text.length <= max) return text;
  const head = text.slice(0, max);
  const space = head.lastIndexOf(" ");
  // A single long word has no boundary to cut at: cut it where it stands.
  const kept = (space > 0 ? head.slice(0, space) : head).replace(/[\s,;:.·—-]+$/u, "");
  return `${kept}…`;
}

/**
 * The document title for a page: its non-empty parts, each trimmed and cut (R-3), then the
 * project, joined by " · ", then " — kanbanr" (R-1). No parts and no project give "kanbanr".
 */
export function pageTitle(parts: ReadonlyArray<string | null | undefined>, project?: string | null): string {
  const shown = parts
    .map((p) => (p ?? "").trim())
    .filter((p) => p !== "")
    .map((p) => cutPart(p));
  const where = (project ?? "").trim();
  if (where !== "") shown.push(where);
  return shown.length === 0 ? PRODUCT : `${shown.join(" · ")} — ${PRODUCT}`;
}

/**
 * A doc's name for its title: the front matter's `title:`, else its first `# ` heading, else its
 * file name. Read from the text the page already loaded; null text gives the file name.
 */
export function docTitle(text: string | null | undefined, path: string): string {
  const file = path.replace(/\/+$/, "").split("/").pop() ?? "";
  if (!text) return file;
  const front = /^---\r?\n([\s\S]*?)\r?\n---/.exec(text);
  const named = front && /^title:\s*["']?(.+?)["']?\s*$/m.exec(front[1]);
  if (named) return named[1];
  const heading = /^#\s+(.+?)\s*#*\s*$/m.exec(front ? text.slice(front[0].length) : text);
  return heading ? heading[1] : file;
}
