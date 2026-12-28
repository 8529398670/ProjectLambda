// The host of the iPhone test. It writes a sign-in link to the file that is named, and stops
// when it is told to.
import { writeFileSync } from "node:fs";
import { TestHost } from "../browser/host.js";

const host = await TestHost.start( { requests: 20_000 } );
process.on( "SIGTERM" , async () => {
	await host.stop();
	process.exit();
});
writeFileSync( process.argv[ 2 ] , await host.link() );
setInterval( () => {} , 60_000 );
