// Somebody with many docs moves to another instance while the host is ended again and again, as a
// power cut does, and their browser too, in the middle of what it sends. Somebody goes on writing all
// the time. Afterwards every doc, old copy and file is there, byte for byte:
//
//   node tests/moving.js <how many docs> <what the moments come from>
import { isDeepStrictEqual } from "node:util";
import { allowFor , anew , begin , carried , fill , joined , second , seen } from "./browser/mover.js";
import { TestHost } from "./browser/host.js";
import { randomly } from "./browser/random.js";

const DOCS = Number( process.argv[ 2 ] ?? 5000 );
const random = randomly( Number( process.argv[ 3 ] ?? Date.now() % 100_000 ) );
const pause = ( time ) => new Promise( ( resolve ) => { setTimeout( resolve , time ); } );
let isGood = true;
const check = ( what , isRight , more = "" ) => {
	console.log( `${isRight ? "ok    " : "WRONG "} ${what}${isRight ? "" : ` ${more}`}` );
	isGood &&= isRight;
};

const host = await TestHost.start( { requests: 1_000_000 } );
try {
	const { client } = host;
	// Each save leaves an old copy.
	await host.change( /\s*$/ , "\njoin_saves: 0s\n" );
	const { other , account , instance } = await joined( host , "Robin" );
	await fill( other , account , "sealed" , DOCS / 2 );
	await host.change( "encryption: end-to-end" , "encryption: host-readable" );
	anew( other );
	await allowFor( other , account );
	await fill( other , account , "readable" , DOCS / 2 );
	// Every save of these counts, whenever it comes.
	const page = await other.page( "/test" , account );
	await other.doc( page , "docs.create" , { collection: "cards" , id: "counted" , data: { title: "counted" , n: 0 } } );
	const before = await seen( other , account );
	delete before.counted;
	check( `there are ${DOCS} docs` , Object.keys( before ).length === DOCS , Object.keys( before ).length );
	check( "both modes, old copies, files and the trash are in it" , [ "sealed" , "readable" ].every( ( mode ) => before[ `${mode}-0` ].copies.length === 2 && before[ `${mode}-0` ].files.length === 1 && before[ `${mode}-39` ].isInTrash ) );
	const there = await second( client , "Elsewhere" );

	// In each of these moments the host is ended once.
	const left = new Set( [ "copying" , "waiting" , "clearing" ] );
	const kills = [];
	let isOver = false;
	const watching = ( async () => {
		while ( !isOver ) {
			const state = await client.send( "carry.list" ).then( ( { items } ) => items[ 0 ]?.state , () => null );
			// Once more at any time, so that it is not always the beginning.
			if ( state && ( left.delete( state ) || kills.length < 8 && random( 20 ) === 0 ) ) {
				await pause( random( 60 ) );
				await host.kill();
				kills.push( state );
				await host.relaunch();
				anew( other );
			}
			await pause( 5 );
		}
	})();

	let [ acked , refused ] = [ 0 , 0 ];
	const writing = ( async () => {
		for ( let n = 1; !isOver; n++ ) {
			// What is not answered can have been saved or not, and the next one is higher.
			await other.doc( page , "docs.set" , { collection: "cards" , id: "counted" , fields: { n } } ).then( () => { acked = n; } , () => { refused++; } );
			await pause( 20 );
		}
	})();

	// The browser is gone in the middle of a batch, before or after the host has it.
	let breaks = 0;
	// What it says of that is not wrong.
	console.error = () => {};
	const { send } = other.Transport;
	other.Transport.send = async function ( verb , input ) {
		const isBroken = verb === "carry.put" && input.docs && breaks < 6 && random( 3 ) === 0;
		if ( isBroken && breaks++ % 2 === 0 ) throw new Error( "the tab was closed" );
		const answer = await send.call( this , verb , input );
		if ( isBroken ) throw new Error( "the tab was closed" );
		return answer;
	};
	const into = await begin( client , account , there );
	await carried( host , other , account );
	isOver = true;
	await Promise.all( [ watching , writing ] );
	anew( other );
	console.log( `       the host was ended while ${kills.join( ", " )}, and the browser ${breaks} times` );
	check( "the host was ended in each of these states" , left.size === 0 , [ ...left ].join( ", " ) );
	check( "the browser was gone in the middle" , breaks >= 2 , breaks );

	const after = await seen( other , into );
	const { counted } = after;
	delete after.counted;
	check( "what was saved last is there" , counted?.data.n >= acked && acked > 0 , `${counted?.data.n} of ${acked}, ${refused} refused` );
	const wrong = [ ...new Set( [ ...Object.keys( before ) , ...Object.keys( after ) ] ) ].filter( ( id ) => !isDeepStrictEqual( before[ id ] , after[ id ] ) );
	check( "every doc, old copy and file is there and the same" , wrong.length === 0 , `${wrong.length}: ${JSON.stringify( [ before[ wrong[ 0 ] ] , after[ wrong[ 0 ] ] ] )?.slice( 0 , 1000 )}` );
	const { items } = await client.send( "collections.all" );
	const of = items.filter( ( one ) => one.name === "cards" );
	const count = async ( place ) => ( await client.send( "collections.count" , { id: of.find( ( one ) => one.instance.id === place ).id , instance: place } ) ).docs;
	check( "nothing is left where they were" , await count( instance ) === 0 , await count( instance ) );
} catch ( error ) {
	console.log( error.stack , host.log.split( "\n" ).slice( -15 ).join( "\n" ) );
	isGood = false;
} finally {
	await host.stop();
}
process.exit( isGood ? 0 : 1 );
