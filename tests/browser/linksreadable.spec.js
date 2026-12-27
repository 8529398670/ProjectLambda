// The tests of links.spec.js again, with docs that the host can read.
import { test } from "./fixtures.js";
import { linkTests } from "./links.js";

test.use( { isAlone: "links readable" , isReadable: true } );
linkTests( true );
