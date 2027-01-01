// A group goes to another instance with docs that are host-readable. The owner has another account
// after it.
import { test } from "./fixtures.js";
import { groupTest } from "./moving.js";

test.use( { isAlone: "moves_group_readable" } );
test.setTimeout( 60_000 );

groupTest( true );
