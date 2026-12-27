// Changes that wait for the host, for docs that only devices can open.
import { test } from "./fixtures.js";
import { waitingTests } from "./waiting.js";

test.use( { isAlone: "waiting" } );
waitingTests( false );
