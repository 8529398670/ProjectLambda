// The tests of share.js with docs that the host can read.
import { shareTests } from "./share.js";
import { test } from "./fixtures.js";

test.use( { isAlone: true , isReadable: true } );
shareTests( true );
