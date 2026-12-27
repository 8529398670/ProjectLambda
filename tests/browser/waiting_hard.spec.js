// The hard cases of changes that wait, for docs that only devices can open.
import { test } from "./fixtures.js";
import { hardTests } from "./waiting_hard.js";

test.use( { isAlone: "waiting hard" , requests: 20000 } );
hardTests( false );
