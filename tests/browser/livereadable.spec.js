// What a page hears by itself, for docs that the host can read.
import { test } from "./fixtures.js";
import { liveTests } from "./live.js";

test.use( { isAlone: "live readable" , isReadable: true } );
liveTests( true );
