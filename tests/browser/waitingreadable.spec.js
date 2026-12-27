// Changes that wait for the host, for docs that the host can read.
import { test } from "./fixtures.js";
import { waitingTests } from "./waiting.js";

test.use( { isAlone: "waitingreadable" , isReadable: true } );
waitingTests( true );
