// Lets another program talk to a host as a signed-in browser. It takes one request in
// each line and answers with its envelope, in any order. One with the path of a page is
// sent as that page would send it. "test.recovery" gives the recovery key that the setup made,
// and "test.recover" opens docs with one.
//
// The third word is where the host really is, if that is not its address.
//
//   node ask.js <address> <sign-in link> [<place>]
import { createInterface } from "node:readline";
import { Client } from "./client.js";

const [ address , link , place ] = process.argv.slice( 2 );
const client = await Client.open( address , place );
await client.signIn( link );
const pages = new Map();
for await ( const line of createInterface( { input: process.stdin } ) ) {
	const { number , request } = JSON.parse( line );
	answer( request ).then( ( envelope ) => {
		process.stdout.write( `${JSON.stringify( { number , envelope } )}\n` );
	} );
}

async function answer( { path , ...request } ) {
	if ( request.verb === "setup.finish" ) return { result: await client.setUp( request.input.name , request.input.instance ) };
	if ( request.verb === "test.recovery" ) return { result: Buffer.from( client.recovery ).toString( "hex" ) };
	if ( request.verb === "test.recover" ) {
		await client.recover( Uint8Array.from( Buffer.from( request.input , "hex" ) ) );
		return { result: true };
	}
	if ( !path ) return client.ask( { ...request , csrf: client.Transport.csrf } );
	for ( let isAgain = false; ; isAgain = true ) {
		if ( !pages.has( path ) ) pages.set( path , await client.page( path ) );
		const envelope = await client.answer( pages.get( path ) , request );
		// The key of a page ends with the host, and nothing was done.
		if ( envelope.error?.code !== "key_expired" || isAgain ) return envelope;
		pages.delete( path );
	}
}
