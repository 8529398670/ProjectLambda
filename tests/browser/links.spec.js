// Links for people with no account, for docs that only browsers open. linksreadable.spec.js does
// the same with docs that the host can read.
import { test } from "./fixtures.js";
import { linkTests } from "./links.js";

test.use( { isAlone: "links" } );
linkTests( false );
