// The hook every routed monitor page calls to set its browser title (DEF-131). The title itself is
// built by `pageTitle` (pageTitle.ts), kept free of React so its check runs under plain node.
import { useEffect } from "react";
import { useParams } from "react-router-dom";
import { pageTitle } from "./pageTitle";

/**
 * Set the document title for the routed page that calls it (R-1, R-2), with the project read from
 * the route. Call it once, unconditionally, before any early return, so a page that is still
 * loading already carries its title.
 */
export function usePageTitle(...parts: Array<string | null | undefined>): void {
  const { project } = useParams();
  const title = pageTitle(parts, project);
  useEffect(() => {
    document.title = title;
  }, [title]);
}
