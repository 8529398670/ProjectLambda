// The history of docs that the host can read.
import { test } from "./fixtures.js";
import { testHistory } from "./history.js";

test.use( { isReadable: true } );

testHistory();
