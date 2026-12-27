// The hard cases of changes that wait, for docs that the host can read.
import { test } from "./fixtures.js";
import { hardTests } from "./waiting_hard.js";

test.use( { isAlone: "waiting hardreadable" , isReadable: true , requests: 20000 } );
hardTests( true );
