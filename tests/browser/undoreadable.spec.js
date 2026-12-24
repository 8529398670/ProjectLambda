// Undo and redo of docs that the host can read.
import { test } from "./fixtures.js";
import { testUndo } from "./undo.js";

test.use( { isReadable: true } );

testUndo( { isReadable: true } );
