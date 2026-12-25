// Sends a file of 3 GB as the shell does, and reads all of it as a page and as a lambda. Then the
// app goes out with it and comes back, with a break in the middle. No part of the way may need the
// whole file at once.
import { createHash } from "node:crypto";
import { spawn } from "node:child_process";
import { openAsBlob } from "node:fs";
import { open } from "node:fs/promises";
import path from "node:path";
import { setTimeout as sleep } from "node:timers/promises";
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

	const phrase = "a long passphrase";
	const place = path.join( host.folder , "test.export" );
	const out = await open( place , "w" );
	const making = spawn( path.join( import.meta.dirname , "../target/debug/host" ) , [ "export" , "test" ] , { cwd: host.folder , stdio: [ "pipe" , out.fd , "inherit" ] } );
	making.stdin.end( `${phrase}\n` );
	const code = await new Promise( ( resolve ) => { making.on( "exit" , resolve ); } );
	await out.close();
	if ( code !== 0 ) throw new Error( "the export was not made" );
	done( "exported" );

	const sealed = await openAsBlob( place );
	const { id: one } = await client.send( "imports.begin" , { name: "test.export" , size: sealed.size } );
	let arrived = 0;
	const send = async ( end ) => {
		while ( arrived < end ) {
			const bytes = new Uint8Array( await sealed.slice( arrived , arrived + 4 * 1024 * 1024 ).arrayBuffer() );
			( { result: { arrived } } = await client.Transport.exchange( "imports.send" , { id: one , at: arrived } , bytes ) );
		}
	};
	await send( sealed.size / 2 );
	await host.kill();
	await host.relaunch();
	( { arrived } = await client.send( "imports.show" , { id: one } ) );
	if ( arrived < sealed.size / 2 ) throw new Error( "what had arrived is gone" );
	await send( sealed.size );
	done( "sent as an import, with a break" );
	const later = await client.page( "/test" );
	await client.doc( later , "docs.delete" , { collection: "cards" , id: "large" } );
	await client.doc( later , "docs.purge" , { collection: "cards" , id: "large" } );
	const until = async ( state ) => {
		for ( ;; ) {
			const shown = await client.send( "imports.show" , { id: one } );
			if ( shown.problem ) throw new Error( shown.problem );
			if ( shown.state === state ) return shown;
			await sleep( 200 );
		}
	};
	await client.send( "imports.open" , { id: one , passphrase: phrase } );
	const { collections } = await until( "ready" );
	const waiting = collections.find( ( { name } ) => name === "cards" ).waiting;
	if ( waiting !== 1 ) throw new Error( `${waiting} docs wait for the browser` );
	done( "opened" );
} finally {
	await host.stop();
}
process.exit( 0 );
