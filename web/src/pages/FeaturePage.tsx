import { useState } from "react";
import { Link, Navigate, useLocation, useParams } from "react-router-dom";
import { api, viaOrigin, type Meta } from "../api";
import { isReadOnly } from "../runtimeConfig";
import { useQuery } from "../data/useQuery";
import { useAsync } from "../live";
import { dependencyPath, externalBoard } from "../boards";
import { TAGS, urls } from "../data/urls";
import { useScrollToHash } from "../useBoardIndex";
import Markdown from "../components/Markdown";
import { ErrorBox, FeatureBadges, Loading, LiveDot, TaskBadge, progress } from "../components/bits";
import {
  durationText,
  featureProgress,
  lastDuration,
  listsNewestFirst,
  listFullyCompleted,
  zachmanColumns,
} from "../types";
import type { Activity, AgentScope, CompactIndex, Feature, Lesson, PendingReview, Release, Requirement, ScopeDrift, Signoff, TestRef, TestTiming } from "../types";
import { signoffDocs } from "../position";
import { catalogRowHref, viewsChanged } from "../systemBaselineView";
import { releaseLine } from "../releaseLine";
import { currentCode } from "../aliases";
import { byAgentText, liveScopes, scopeBanner, scopeRows } from "../agentScopes";
import { usePageTitle } from "../usePageTitle";
import { createdLabel, isImported, moveLabel } from "../importedDates";

/** Dedicated page for one feature (epic): Specification + a tile per todo-list (newest first). */
export default function FeaturePage() {
  const { project = "", code = "" } = useParams();
  // This item alone, with its spec; the config and the known codes from the compact index. Never
  // the whole board (DEF-081).
  const { data: feature, error, loading } = useQuery<Feature>(
    project,
    urls.feature(project, code),
    TAGS.feature(code),
  );
  usePageTitle(feature?.title ? `${code} ${feature.title}` : code);
  const index = useQuery<CompactIndex>(project, urls.index(project), TAGS.index);
  // The boards a server shows, to mark a dependency held on another board (FTR-040 R-5).
  const boards = useAsync(() => api.getBoards(), []).data ?? [];
  useScrollToHash(!!feature);
  const usesReleases = index.data?.config.cadence.releases === true;
  const releases = useQuery<Release[]>(project, usesReleases ? urls.releases(project) : null, TAGS.releases);

  // An earlier code of a renamed item goes to the item's address under its current code, keeping
  // the hash (FTR-056).
  const location = useLocation();
  const current = currentCode(index.data?.items ?? [], code);
  if (current && current !== code) {
    return (
      <Navigate
        replace
        to={`/p/${encodeURIComponent(project)}/feature/${encodeURIComponent(current)}${location.hash}`}
      />
    );
  }

  if (loading && !feature) return <Loading />;
  if (error?.startsWith("404 ")) return <ErrorBox error={`Feature ${code} not found`} />;
  if (error) return <ErrorBox error={error} />;
  if (!feature) return <ErrorBox error={`Feature ${code} not found`} />;
  const p = featureProgress(feature);
  // Nothing until the releases have loaded, so the chip never flashes "Not in a release".
  const line = usesReleases && releases.data ? releaseLine(feature, releases.data, true) : null;
  const lists = listsNewestFirst(feature.todo_lists);

  return (
    <div className="feature-page">
      <div className="page-head">
        <h1>
          <span className="mono">{feature.code}</span> — {feature.title}
        </h1>
        <LiveDot />
      </div>

      <div className="feature-meta">
        <span className="chip status">{feature.status}</span>
        {feature.milestone && (
          <Link
            className="chip"
            to={`/p/${encodeURIComponent(project)}/milestone/${encodeURIComponent(feature.milestone)}`}
          >
            {feature.milestone}
          </Link>
        )}
        {line && <span className="chip release">{line}</span>}
        <span className="chip tasks">
          {p.done}/{p.total} tasks
        </span>
        <FeatureBadges feature={feature} />
        {feature.due && <span className="chip">due {feature.due}</span>}
        <span className="spacer" />
        <a className="btn" href={api.exportUrl(project, feature.code, "md")} target="_blank" rel="noreferrer">
          Export .md
        </a>
        <a className="btn" href={api.exportUrl(project, feature.code, "json")} target="_blank" rel="noreferrer">
          Export .json
        </a>
      </div>

      {(feature.depends_on ?? []).length > 0 && (
        <div className="depends">
          <span className="muted small">Blocked by:</span>
          {(feature.depends_on ?? []).map((dep) => {
            const known = (index.data?.items ?? []).some((f) => f.code === dep);
            const other = externalBoard(dep, project, boards);
            if (other !== null) {
              return (
                <span key={dep}>
                  <Link className="chip blocked" to={dependencyPath(dep)}>{dep}</Link>
                  <span className="muted small"> (board {other}, not resolved here)</span>
                </span>
              );
            }
            return known ? (
              <Link
                key={dep}
                className="chip blocked"
                to={`/p/${encodeURIComponent(project)}/feature/${encodeURIComponent(dep)}`}
              >
                {dep}
              </Link>
            ) : (
              <span key={dep} className="chip blocked">{dep}</span>
            );
          })}
        </div>
      )}

      <Provenance feature={feature} />
      <ImportedHistory feature={feature} />
      <Definition feature={feature} project={project} />
      <LessonsFor project={project} code={feature.code} />

      <section className="section">
        <h2>Specification</h2>
        {feature.specification.trim() ? (
          <Markdown source={feature.specification} headingOffset={1} at={feature.code} />
        ) : (
          <p className="muted">No specification provided.</p>
        )}
      </section>

      <section className="section">
        <h2>
          Todo-lists <span className="muted small">(newest first)</span>
        </h2>
        {lists.length === 0 ? (
          <p className="muted">No todo-lists yet.</p>
        ) : (
          <div className="todo-tiles">
            {lists.map((l) => {
              const lp = progress(l.tasks);
              return (
                <section className={`todo-tile${listFullyCompleted(l) ? " done" : ""}`} key={l.code}>
                  <div className="todo-tile-head">
                    <code className="taskkey">{l.code}</code>
                    <span className="todo-desc">{l.description || "(no description)"}</span>
                    <span className="muted small">
                      {lp.done}/{lp.total}
                    </span>
                  </div>
                  {l.tasks.length === 0 ? (
                    <div className="muted small pad">No tasks.</div>
                  ) : (
                    <ul className="tasklist">
                      {l.tasks.map((t) => (
                        <li key={t.key}>
                          <code className="taskkey">{t.key}</code>
                          <span className="tasktext">{t.text}</span>
                          <TaskBadge state={t.state} />
                        </li>
                      ))}
                    </ul>
                  )}
                </section>
              );
            })}
          </div>
        )}
      </section>

      <FeatureAgents project={project} code={feature.code} />

      <FeatureActivity project={project} code={feature.code} />
    </div>
  );
}

/**
 * The agents that worked or work on this item (FEAT-214): a banner for each scope in force, then
 * the item's scope history, expired and revoked ones included. Issued and revoked from the CLI.
 */
function FeatureAgents({ project, code }: { project: string; code: string }) {
  const scopes = useQuery<AgentScope[]>(project, urls.scopes(project), TAGS.scopes);
  // Needs the code repository; a daemon started elsewhere refuses it, and no drift is shown.
  const drift = useQuery<ScopeDrift[]>(project, urls.scopeDrift(project), TAGS.scopeDrift);
  const mine = (scopes.data ?? []).filter((s) => s.item === code);
  if (mine.length === 0) return null;
  const now = Date.now();
  return (
    <section className="section">
      <h2>Agents</h2>
      {liveScopes(mine).map((s) => {
        const ahead = (drift.data ?? []).find((d) => d.scope === s.id)?.commits.length;
        return (
          <div className="warn-box" key={s.id}>
            {scopeBanner(s, now, ahead)}
          </div>
        );
      })}
      <ul className="guard-list">
        {scopeRows(mine, code, now).map((r) => (
          <li key={r.id}>
            <span>
              {r.id} · {r.role} · {r.covers}
            </span>
            <span className="muted small">
              {r.state}, issued {r.issued} · {r.ends}
            </span>
          </li>
        ))}
      </ul>
      <p className="muted small">
        Issued and revoked from the CLI: <code>kanbanr scope issue &lt;design|build&gt; {code}</code>,{" "}
        <code>kanbanr scope revoke &lt;SC-id&gt;</code>
      </p>
    </section>
  );
}

const day = (ts?: string | null) => (ts ?? "").slice(0, 10);

/**
 * Why this item exists, what must be true, and how it is verified (FEAT-047..049).
 * Blanks are shown as gaps rather than hidden: an unanswered dimension is information, and
 * hiding it is how a board ends up looking complete while saying nothing.
 */
/**
 * What this project already learned that bears on this item (FEAT-055). The Charter tab lists every
 * lesson, which is the wrong moment — the useful moment is beside the work you are about to start,
 * which is where `kanbanr lessons --for <CODE>` puts it on the command line.
 */
function LessonsFor({ project, code }: { project: string; code: string }) {
  const lessons = useQuery<Lesson[]>(project, urls.lessons(project, { for: code }), TAGS.lessonsFor(code));
  const matched = lessons.data ?? [];
  if (matched.length === 0) return null;
  return (
    <section className="section">
      <h2>
        Lessons that bear on this{" "}
        <span className="muted small">(read before starting; confidence decays)</span>
      </h2>
      <ul className="dep-list">
        {matched.map((l) => (
          <li key={l.id}>
            <code className="taskkey">{l.id}</code> {l.lesson}
            {l.evidence ? <div className="muted small">{l.evidence}</div> : null}
          </li>
        ))}
      </ul>
    </section>
  );
}

function Definition({ feature, project }: { feature: Feature; project: string }) {
  const def = feature.definition;
  // Each test's last kept duration (FTR-058); the item page shows it beside the test's name.
  const timings = useQuery<{ tests: TestTiming[] }>(project, urls.timings(project, feature.code), TAGS.timings);
  const [asking, setAsking] = useState(false);
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState(false);
  const [done, setDone] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const meta = useQuery<Meta>(null, urls.meta(), TAGS.meta, () => api.getMeta());
  const who = api.approver(meta.data ?? null);
  // The catalog rows the design changes (FTR-006): the review queue derives them from its docs.
  const queue = useQuery<PendingReview[]>(project, urls.pendingReviews(project), TAGS.pendingReviews);
  const views = viewsChanged(
    (queue.data ?? []).find((e) => e.code === feature.code)?.views_changed,
    def?.affects_views,
  );
  if (!def) return null;
  const approval =
    def.approval == null
      ? { label: "not approved", cls: "chip warn" }
      : {
          label: `approved by ${def.approval.by} · ${day(def.approval.at)}${viaOrigin(def.approval.origin)}`,
          cls: "chip",
        };

  /// Withdrawing is the other half of agreeing (FEAT-069): an approval recorded by the wrong hand,
  /// or a mind since changed, needs a remedy that is not editing yaml.
  ///
  /// The reason is collected in the page rather than by `window.prompt` (FEAT-077). A prompt cannot
  /// show what withdrawing does, is suppressible by the browser, and gave the reviewer no way to
  /// see the item while writing about it — so the one field that makes a withdrawal accountable was
  /// being typed blind into a modal that some browsers never draw.
  const withdraw = async () => {
    if (!who) return;
    setBusy(true);
    try {
      await api.unapprove(project, feature.code, who, reason.trim());
      setDone(true);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <>
      <section className="section">
        <h2>Definition</h2>
        {def.statement?.trim() ? (
          <blockquote className="muted">{def.statement}</blockquote>
        ) : (
          <span className="chip warn">[MISSING: statement]</span>
        )}
        <div className="provenance">
          {(def.goals ?? []).length ? (
            (def.goals ?? []).map((g) => (
              <Link key={g} className="chip" to={`/p/${encodeURIComponent(project)}/charter#${g}`}>
                {g}
              </Link>
            ))
          ) : (
            <span className="chip warn">no goal link</span>
          )}
          <span className={done ? "chip warn" : approval.cls}>
            {done ? "not approved — withdrawn" : approval.label}
          </span>
          {def.started_unapproved?.trim() ? (
            <span className="chip warn">started unapproved: {def.started_unapproved}</span>
          ) : null}
          {def.exempt?.trim() ? <span className="chip">exempt: {def.exempt}</span> : null}
        </div>
        {(def.affects_docs ?? []).length ? (
          // The docs this item's design changes (FEAT-180); a `docs_updated` gate checks each.
          <div className="provenance">
            <span className="muted">Affects docs</span>
            {(def.affects_docs ?? []).map((d) => (
              <Link key={d} className="chip" to={`/p/${encodeURIComponent(project)}/docs/file/${d}`}>
                {d}
              </Link>
            ))}
          </div>
        ) : null}
        {/* Why the item changes no doc, as the person confirmed it (DEF-075): a plain line, not a chip. */}
        {def.affects_no_docs?.trim() ? (
          <p>Changes no docs: {def.affects_no_docs.trim()}</p>
        ) : null}
        {views.length ? (
          // The catalog rows this design changes (FTR-006), each linking its row on the Catalog page.
          <div className="provenance">
            <span className="muted">Views changed</span>
            {views.map((v) => (
              <Link key={v} className="chip" to={catalogRowHref(project, v)}>
                {v}
              </Link>
            ))}
          </div>
        ) : null}
        {/* Read-only copy of the monitor (FEAT-178): the command that withdraws, not a button. */}
        {def.approval != null && isReadOnly() ? (
          <p className="muted small">
            To withdraw this approval, run{" "}
            <code>kanbanr unapprove {feature.code} --reason "…"</code>.
          </p>
        ) : null}
        {def.approval != null && !isReadOnly() && meta.data?.writes === true && !done ? (
          <div className="review-actions">
            {asking ? (
              <>
                <label className="muted small" htmlFor="withdraw-reason">
                  Why is this approval being withdrawn? It returns to the review queue, and starting
                  work on it is gated again until someone agrees to it afresh.
                </label>
                <textarea
                  id="withdraw-reason"
                  className="reason"
                  rows={2}
                  autoFocus
                  value={reason}
                  onChange={(e) => setReason(e.target.value)}
                  placeholder="e.g. the requirements changed after the walkthrough"
                />
                <div className="review-actions">
                  <button
                    className="btn btn-danger"
                    onClick={withdraw}
                    disabled={busy || !reason.trim()}
                  >
                    {busy ? "recording…" : `Withdraw, recorded as ${who}`}
                  </button>
                  <button className="btn" onClick={() => setAsking(false)} disabled={busy}>
                    Cancel
                  </button>
                </div>
              </>
            ) : (
              <button className="btn btn-danger" onClick={() => setAsking(true)} disabled={!who}>
                Withdraw approval
              </button>
            )}
            {/* An approval that cannot name who gave it is not evidence of agreement (FEAT-077). */}
            {who == null ? (
              <span className="muted small">
                This board has no commit identity, so no verdict can be attributed. Set one with{" "}
                <code>kanbanr identity --name "You" --email you@example.com</code>.
              </span>
            ) : null}
            {error ? <span className="chip warn">{error}</span> : null}
          </div>
        ) : null}
        {done ? (
          <p className="muted small">
            Withdrawn. It is waiting for review again —{" "}
            <Link to={`/p/${encodeURIComponent(project)}/review`}>see the review queue</Link>.
          </p>
        ) : null}
        {(def.approvals ?? []).length > 0 ? (
          <ul className="dep-list">
            {(def.approvals ?? []).map((event, i) => (
              <li key={i} className="muted small">
                {day(event.at)} — {event.verdict} by {event.by}
                {viaOrigin(event.origin)}
                {event.reason ? `: ${event.reason}` : ""}
              </li>
            ))}
          </ul>
        ) : null}
        <Signoffs
          feature={feature}
          project={project}
          writable={meta.data?.writes === true}
          who={who}
        />
        <div className="tiles">
          {zachmanColumns(def.zachman).map(({ column, answer }) => (
            <div className="tile" key={column}>
              <div className="tile-title">{column}</div>
              {answer.trim() ? (
                <div className="tile-desc">{answer}</div>
              ) : (
                <span className="chip warn">[MISSING: {column}]</span>
              )}
            </div>
          ))}
        </div>
      </section>

      <section className="section">
        <h2>
          Requirements <span className="muted small">(and the evidence for each)</span>
        </h2>
        {(def.requirements ?? []).length === 0 ? (
          <p className="muted">Nothing states what must be true for this to be done.</p>
        ) : (
          <div className="todo-tiles">
            {(def.requirements ?? []).map((r) => (
              <RequirementTile key={r.id} requirement={r} timings={timings.data?.tests} />
            ))}
          </div>
        )}
      </section>
    </>
  );
}

function RequirementTile({
  requirement: r,
  timings,
}: {
  requirement: Requirement;
  timings: readonly TestTiming[] | undefined;
}) {
  const tests = r.tests ?? [];
  return (
    <section className="todo-tile" id={r.id}>
      <div className="todo-tile-head">
        <code className="taskkey">{r.id}</code>
        <span className="badge kind">{r.kind}</span>
        {(r.iso25010 ?? []).map((tag) => (
          <span className="badge label" key={tag}>
            {tag}
          </span>
        ))}
        {r.violates?.trim() ? <span className="chip blocked">violates {r.violates}</span> : null}
      </div>
      <div className="pad">{r.text}</div>
      {r.scenario ? (
        <div className="muted small pad">
          {r.scenario.stimulus} / {r.scenario.environment} / {r.scenario.response} —{" "}
          <strong>{r.scenario.measure || "[MISSING: measure]"}</strong>
        </div>
      ) : null}
      {tests.length === 0 ? (
        <div className="pad">
          <span className="chip warn">no test — this cannot be shown to be met</span>
        </div>
      ) : (
        <ul className="tasklist">
          {tests.map((t) => (
            <li key={t.name}>
              <code className="taskkey">{t.kind || "test"}</code>
              <span className="tasktext">{t.name}</span>
              {/* The last kept duration, muted, only for a test a capture timed (FTR-058 R-8). */}
              {(() => {
                const ms = lastDuration(timings, r.id, t.name);
                return ms === undefined ? null : (
                  <span className="muted">· {durationText(ms)}</span>
                );
              })()}
              <TestBadge test={t} />
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

/** planned / red / green, reusing the task badge colours: todo, in-progress, done. */
function TestBadge({ test }: { test: TestRef }) {
  const cls = test.state === "green" ? "done" : test.state === "red" ? "wip" : "todo";
  return <span className={`taskbadge ${cls}`}>{test.state}</span>;
}

/** An item the onboarding import recorded (FTR-131): its original creation day beside the day it
 *  was imported, and each status move with its original date, every imported one marked so. Nothing
 *  for an item recorded live. */
export function ImportedHistory({ feature }: { feature: Pick<Feature, "created_at" | "recorded_at" | "history"> }) {
  if (!isImported(feature)) return null;
  const moves = feature.history ?? [];
  return (
    <div className="provenance imported-history">
      <span className="chip">imported</span>
      <span className="muted small">{createdLabel(feature)}</span>
      {moves.length > 0 && (
        <ol className="imported-moves muted small" aria-label="Status moves">
          {moves.map((t, i) => (
            <li key={`${t.at}-${i}`}>{moveLabel(t)}</li>
          ))}
        </ol>
      )}
    </div>
  );
}

/** Where the feature was imported from, and the issue it is mirrored to. The source is history:
 *  its original text lives in the spec, so a vanished source is labeled, never a broken link. */
function Provenance({ feature }: { feature: Feature }) {
  const { source, issue } = feature;
  if (!source && !issue) return null;
  return (
    <div className="provenance">
      {source && (
        <span className="muted small">
          Imported from <code>{source.ref}</code> ({source.system})
          {source.revision && (
            <>
              {" "}at commit <code>{source.revision.slice(0, 7)}</code>
            </>
          )}{" "}
          on {day(source.imported_at)}
          {source.url && !source.missing_since && (
            <>
              {" · "}
              <a href={source.url} target="_blank" rel="noreferrer">
                open ↗
              </a>
            </>
          )}
        </span>
      )}
      {source?.missing_since && (
        <span className="chip warn" title="The original text is preserved in the specification below.">
          source no longer present (since {day(source.missing_since)})
        </span>
      )}
      {issue && (
        <a className="chip" href={issue.url} target="_blank" rel="noreferrer">
          {issue.system === "github" ? "GitHub" : issue.system} issue #{issue.number} ↗
        </a>
      )}
      {issue && (
        <span className="muted small">
          {issue.synced_at ? `mirrored ${day(issue.synced_at)}` : "not yet mirrored"}
        </span>
      )}
    </div>
  );
}

/** This feature's recent activity (the changelog filtered to its code). */
function FeatureActivity({ project, code }: { project: string; code: string }) {
  const { data } = useQuery<Activity[]>(project, urls.activity(project, { ref: code }), TAGS.activity);
  if (!data || data.length === 0) return null;
  return (
    <section className="activity">
      <h2>Activity</h2>
      <ul className="activity-list">
        {data.slice(0, 10).map((a, i) => (
          <li key={i}>
            <span className="activity-msg">{a.message}</span>
            <span className="activity-meta">
              {byAgentText(a)} · {new Date(a.time).toLocaleString()}
            </span>
          </li>
        ))}
      </ul>
    </section>
  );
}

/**
 * What a sign-off read (FTR-004): the commit its docs were read at and a link to each doc, opened at
 * that commit, so the reviewer sees exactly what was signed. Nothing when it recorded no position.
 */
export function SignoffDocs({ project, signoff }: { project: string; signoff: Signoff }) {
  const docs = signoffDocs(project, signoff);
  if (!docs) return null;
  return (
    <span className="muted small">
      {" "}
      · {docs.line}
      {docs.links.map((l) => (
        <span key={l.path}>
          {" "}
          <Link to={l.href} className="mono">
            {l.path}
          </Link>
        </span>
      ))}
    </span>
  );
}

/**
 * The sign-offs on an item, latest per name, with their history (FEAT-182). A sign-off given in
 * error is withdrawn here with a reason, as an approval is: the earlier entry stays on the record
 * and stops counting.
 */
function Signoffs({
  feature,
  project,
  writable,
  who,
}: {
  feature: Feature;
  project: string;
  writable: boolean;
  who: string | null;
}) {
  const entries = feature.definition?.signoffs ?? [];
  // Whether a sign-off's spec changed is the review queue's answer, so the rule lives in one place
  // (FTR-023).
  const queue = useQuery<PendingReview[]>(project, urls.pendingReviews(project), TAGS.pendingReviews);
  const specChanged = (queue.data ?? []).find(
    (e) => e.code === feature.code && e.approval === "spec_changed",
  )?.spec?.signoff;
  const [asking, setAsking] = useState<string | null>(null);
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState(false);
  const [withdrawn, setWithdrawn] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);
  if (entries.length === 0) return null;
  const latest = new Map<string, Signoff>();
  for (const s of entries) latest.set(s.id, s);

  const withdraw = async (name: string) => {
    if (!who) return;
    setBusy(true);
    try {
      await api.withdrawSignoff(project, feature.code, name, who, reason.trim());
      setWithdrawn([...withdrawn, name]);
      setAsking(null);
      setReason("");
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="section">
      <h3>Sign-offs</h3>
      <ul className="dep-list">
        {[...latest.values()].map((s) => {
          const gone = s.verdict === "withdrawn" || withdrawn.includes(s.id);
          return (
            <li key={s.id}>
              <span className={gone ? "chip warn" : "chip done"}>{s.id}</span>{" "}
              {!gone && specChanged === s.id ? (
                <>
                  <Link
                    className="chip warn"
                    to={`/p/${encodeURIComponent(project)}/review#${encodeURIComponent(feature.code)}`}
                  >
                    changed since sign-off
                  </Link>{" "}
                </>
              ) : null}
              <span className="muted small">
                {gone && s.verdict === "withdrawn"
                  ? `withdrawn by ${s.by} · ${day(s.at)}${viaOrigin(s.origin)}: ${s.reason ?? ""}`
                  : gone
                    ? "withdrawn"
                    : `by ${s.by} · ${day(s.at)}${viaOrigin(s.origin)}${s.status ? ` (at ${s.status})` : ""}${s.note ? ` — ${s.note}` : ""}`}
              </span>
              {!gone ? <SignoffDocs project={project} signoff={s} /> : null}
              {writable && !gone ? (
                asking === s.id ? (
                  <div className="review-actions">
                    <label className="muted small" htmlFor={`withdraw-${s.id}`}>
                      Why is this sign-off being withdrawn? The stage that asks for it is gated
                      again until someone signs off afresh.
                    </label>
                    <textarea
                      id={`withdraw-${s.id}`}
                      className="reason"
                      rows={2}
                      autoFocus
                      value={reason}
                      onChange={(e) => setReason(e.target.value)}
                      placeholder="e.g. given before the design review was held"
                    />
                    <div className="review-actions">
                      <button
                        className="btn btn-danger"
                        onClick={() => withdraw(s.id)}
                        disabled={busy || !reason.trim()}
                      >
                        {busy ? "recording…" : `Withdraw, recorded as ${who}`}
                      </button>
                      <button className="btn" onClick={() => setAsking(null)} disabled={busy}>
                        Cancel
                      </button>
                    </div>
                  </div>
                ) : (
                  <button
                    className="btn btn-danger"
                    onClick={() => setAsking(s.id)}
                    disabled={!who}
                  >
                    Withdraw
                  </button>
                )
              ) : null}
            </li>
          );
        })}
      </ul>
      {entries.length > latest.size ? (
        <details className="muted small">
          <summary>History</summary>
          <ul className="dep-list">
            {entries.map((s, i) => (
              <li key={i}>
                {day(s.at)} — {s.id} {s.verdict === "withdrawn" ? "withdrawn" : "given"} by {s.by}
                {s.reason ? `: ${s.reason}` : ""}
              </li>
            ))}
          </ul>
        </details>
      ) : null}
      {error ? <span className="chip warn">{error}</span> : null}
    </div>
  );
}
