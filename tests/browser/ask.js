// Lets another program talk to a host as a signed-in browser. It takes one request in
// each line and answers with its envelope, in any order.
//
//   node ask.js <address> <sign-in link>
import { createInterface } from "node:readline";
import { Client } from "./client.js";

const [ address , link ] = process.argv.slice( 2 );
const client = await Client.open( address );
await client.signIn( link );
for await ( const line of createInterface( { input: process.stdin } ) ) {
	const { number , request } = JSON.parse( line );
	const { csrf } = client.Transport;
	client.ask( request.key ? request : { ...request , csrf } ).then( ( envelope ) => {
		process.stdout.write( `${JSON.stringify( { number , envelope } )}\n` );
	} );
}
