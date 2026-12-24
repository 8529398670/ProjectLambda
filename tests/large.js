// Sends a file of 3 GB as the shell does, and reads all of it as a page and as a lambda. No part
// of the way may need the whole file at once.
import { createHash } from "node:crypto";
import { TestHost } from "./browser/host.js";

const SIZE = 3_000_000_000;
// No two pieces are the same, because this does not fit into them.
const PART = 7_000_001;

const part = new Uint8Array( PART ).map( ( _ , at ) => at * 7 + ( at >> 8 ) );
const one = new Blob( [ part ] );
// These all share the same memory.
const file = new Blob( Array.from( { length: Math.ceil( SIZE / PART ) } , () => one ) ).slice( 0 , SIZE );
const wanted = createHash( "sha256" );
for ( let at = 0; at < SIZE; at += PART ) wanted.update( part.subarray( 0 , Math.min( PART , SIZE - at ) ) );
const digest = wanted.digest( "hex" );

let began = Date.now();
const done = ( what ) => {
	console.log( `ok     ${what} in ${( ( Date.now() - began ) / 1000 ).toFixed( 1 )} s` );
	began = Date.now();
};

const host = await TestHost.start();
try {
	const { client } = host;
	const page = await client.page( "/test" );
	await client.doc( page , "docs.create" , { collection: "cards" , id: "large" , data: {} } );
	began = Date.now();
	const { id , size } = await client.doc( page , "files.put" , { collection: "cards" , doc: "large" , file , name: "large" } );
	if ( size !== SIZE ) throw new Error( `the file has ${size} bytes` );
	done( "sent" );

	const { item , key } = await client.Files.find( page , { file: id } , false );
	const got = createHash( "sha256" );
	for ( let number = 0; number * item.piece < SIZE; number++ ) got.update( await client.Files.piece( page , id , key , number ) );
	if ( got.digest( "hex" ) !== digest ) throw new Error( "a page reads something else" );
	done( "read by a page" );

	const last = { get: id , range: "bytes=-5" };
	const call = { lambda: "lambdas/files" , input: { steps: [ last , { get: id } ] } , docs: [ { collection: "cards" , ids: [ "large" ] } ] };
	const { result , error } = await client.answer( page , { verb: "lambdas.call" , input: call } );
	if ( error ) throw new Error( `${error.code}: ${error.message}` );
	const [ end , all ] = result.answers;
	if ( end.length !== 5 || all.length !== SIZE || all.sha256 !== digest ) throw new Error( "a lambda reads something else" );
	done( "read by a lambda" );
} finally {
	await host.stop();
}
process.exit( 0 );
