// The trash with docs that the host can read.
import { test } from "./fixtures.js";
import { testTrash } from "./trash.js";

test.use( { isReadable: true } );

testTrash();
