import type { MeasuresView } from "../../types";
import { useQuery } from "../../data/useQuery";
import { urls } from "../../data/urls";
import { ErrorState, LoadingState, SeverityPill } from "../../ui";
import { derivedLine, emptyLine, measureRows } from "../../releaseMeasures";

/**
 * An open release's Measures section (FTR-127): the newest derived outcomes, O2 first, then O1, O3 to O9, each with
 * this release's target, the previous release's value and a pill against the target. Read only when
 * the row is open.
 */
export function ReleaseMeasures({ project, version }: { project: string; version: string }) {
  const q = useQuery<MeasuresView>(project, urls.releaseMeasures(project, version), ["releases", "measures"]);
  return (
    <section className="release-measures" aria-label={`Measures of ${version}`}>
      <h3 className="small">Measures</h3>
      {q.data ? (
        <MeasuresBody view={q.data} />
      ) : q.error ? (
        <ErrorState error={q.error} retry={q.reload} />
      ) : (
        <LoadingState />
      )}
    </section>
  );
}

/** The section's content for a read view; exported so the checks render it without a daemon. */
export function MeasuresBody({ view }: { view: MeasuresView }): JSX.Element {
  const rows = measureRows(view);
  if (!rows.length) return <p className="muted small">{emptyLine()}</p>;
  const prev = view.previous?.version ?? "Previous";
  return (
    <>
      <div className="ui-table-wrap">
        <table className="ui-table release-measures-table">
          <caption className="ui-sr-only">{`Measures of ${view.version}`}</caption>
          <thead>
            <tr>
              <th scope="col">Outcome</th>
              <th scope="col">Value</th>
              <th scope="col">Target</th>
              <th scope="col">{prev}</th>
              <th scope="col">Against target</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((r) => (
              <tr key={r.key}>
                <th scope="row">{`${r.key} ${r.name}`}</th>
                <td data-label="Value">{r.value}</td>
                <td data-label="Target">{r.target}</td>
                <td data-label={prev}>{r.previous}</td>
                <td data-label="Against target">
                  <SeverityPill tone={r.tone}>{r.pill}</SeverityPill>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <p className="muted small">{derivedLine(view)}</p>
      {view.run?.notes?.length ? (
        <ul className="small">
          {view.run.notes.map((n) => (
            <li key={n}>{n}</li>
          ))}
        </ul>
      ) : null}
      {view.quiet_checks.length ? (
        <p className="small">
          Caught nothing in the last five measured releases: {view.quiet_checks.join(", ")}
        </p>
      ) : null}
    </>
  );
}
