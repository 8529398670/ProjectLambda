// Ends the host at any moment of a request that has a key for its repeats, and makes the
// request again afterwards. Each change has to be there once, whatever the moment was.
import { TestHost } from "./browser/host.js";

const HOSTS = 4;
const ROUNDS = 12;
// The longest time from a request to the end of the host, in milliseconds.
const LONGEST = 12;

const pause = ( time ) => new Promise( ( resolve ) => { setTimeout( resolve , time ); } );

// end leaves the host no time for anything.
async function end( host ) {
	const ended = new Promise( ( resolve ) => { host.process.once( "exit" , resolve ); } );
	host.process.kill( "SIGKILL" );
	await ended;
}

// work gives how many of the changes were there before their repeat.
async function work( own ) {
	const host = await TestHost.start( { isReadable: true } );
	try {
		const doc = ( page , verb , input , idempotency_key ) => host.client.answer( page , { verb , input: { collection: "cards" , id: "n" , ...input } , idempotency_key } );
		let page = await host.client.page( "/test" );
		await doc( page , "docs.create" , { data: { n: 0 , all: [] } } , "make" );
		let early = 0;
		for ( let round = 1; round <= ROUNDS; round++ ) {
			// Both add something, so a second time shows.
			const change = round % 2 ? [ "docs.add_to_number" , { field: "n" , by: 1 } ] : [ "docs.add_to_list" , { field: "all" , items: [ "x" ] } ];
			const first = doc( page , ...change , `round ${round}` ).catch( () => null );
			await pause( ( own * ROUNDS + round ) * LONGEST / ( HOSTS * ROUNDS ) );
			await end( host );
			await first;
			await host.relaunch();
			page = await host.client.page( "/test" );
			const before = ( await doc( page , "docs.get" , {} ) ).result.data;
			if ( before.n + before.all.length === round ) early++;
			for ( let time = 0; time < 2; time++ ) {
				const { error } = await doc( page , ...change , `round ${round}` );
				if ( error ) throw new Error( `a repeat failed: ${error.message}` );
			}
			const { data } = ( await doc( page , "docs.get" , {} ) ).result;
			if ( data.n + data.all.length !== round ) throw new Error( `${data.n + data.all.length} changes after ${round} requests` );
		}
		return early;
	} finally {
		await host.stop();
	}
}

const early = ( await Promise.all( Array.from( { length: HOSTS } , ( _ , own ) => work( own ) ) ) ).reduce( ( sum , one ) => sum + one );
const all = HOSTS * ROUNDS;
console.log( `ok     ${all} changes, ${early} of them made before the host ended and ${all - early} after` );
// Without both kinds, this shows nothing.
process.exit( early > 0 && early < all ? 0 : 1 );
