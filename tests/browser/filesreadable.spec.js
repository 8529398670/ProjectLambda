// Files of docs that the host can read.
import { test } from "./fixtures.js";
import { testFiles } from "./files.js";

test.use( { isReadable: true } );

testFiles( { isReadable: true } );
