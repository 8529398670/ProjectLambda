// What a page hears by itself, for docs that only browsers open. livereadable.spec.js does the
// same with docs that the host can read.
import { test } from "./fixtures.js";
import { liveTests } from "./live.js";

test.use( { isAlone: "live" } );
liveTests( false );
