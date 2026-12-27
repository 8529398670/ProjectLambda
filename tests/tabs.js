// Opens 50 tabs of two people that all hear of changes by themselves. It looks at how much memory
// the host needs for them, how fast a change is in all of them, and how long they take to come
// back after the host was killed. The container of the host has 1 GB.
import { execFileSync } from "node:child_process";
import { Client } from "./browser/client.js";
import { TestHost } from "./browser/host.js";

const [ BROWSERS , TABS ] = [ 5 , 10 ];
// The most that is right, in MB and in milliseconds.
const [ MEMORY , CHANGE , BACK ] = [ 300 , 2000 , 15_000 ];

const pause = ( time ) => new Promise( ( resolve ) => { setTimeout( resolve , time ); } );

let isGood = true;
const check = ( what , value , most , unit ) => {
	console.log( `${value <= most ? "ok    " : "WRONG "} ${what}: ${Math.round( value )} ${unit}, and ${most} at most` );
	isGood &&= value <= most;
};

// Tab is one tab with an app, which listens again after a break as the shell does.
class Tab {
	opened = 0;
	changes = 0;

	constructor( client ) {
		this.client = client;
		this.stop = new AbortController();
	}

	async run() {
		const { Jobs , Connection } = this.client;
		const { signal } = this.stop;
		for ( let tried = 0; !signal.aborted; tried++ ) {
			this.page ??= await this.client.page( "/test" ).catch( () => null );
			if ( this.page ) {
				const { error } = await Connection.stream( { verb: "live.open" , input: { after: this.at ?? {} } , key: this.page.key } , ( event ) => {
					tried = 0;
					this.hear( event );
				} , signal );
				if ( error?.code === "key_expired" ) this.page = null;
			}
			if ( !signal.aborted ) await Jobs.rest( Math.min( Jobs.FIRST_WAIT * 2 ** tried , Jobs.LONGEST_WAIT ) * ( 0.75 + Math.random() / 2 ) , signal );
		}
	}

	hear( event ) {
		if ( event.kind === "open" ) {
			this.opened++;
			this.at = { ...event.at };
		} else if ( event.kind === "changed" ) {
			this.changes++;
			this.at[ event.collection ] = event.next;
		}
	}
}

// until gives how long it takes until something is so for all of these tabs.
async function until( tabs , isSo ) {
	const start = performance.now();
	while ( !tabs.every( isSo ) ) {
		if ( performance.now() - start > 60_000 ) throw new Error( `only ${tabs.filter( isSo ).length} of ${tabs.length} tabs after a minute` );
		await pause( 5 );
	}
	return performance.now() - start;
}

const host = await TestHost.start( { isReadable: true } );
const memory = () => Number( execFileSync( "ps" , [ "-o" , "rss=" , "-p" , String( host.process.pid ) ] , { encoding: "utf8" } ) ) / 1024;
const open = () => Client.open( host.address , `http://127.0.0.1:${host.port}` );
const running = [];
let tabs = [];
try {
	const clients = [];
	for ( let at = 1; at < BROWSERS; at++ ) {
		const client = await open();
		await client.signIn( await host.link() );
		clients.push( client );
	}
	// One person has fewer streams than all of them need.
	const other = await open();
	const { items: [ { id } ] } = await host.client.send( "accounts.list" );
	const { link } = await host.client.Letting.invite( id , "user" , { places: 1 , days: 1 } );
	await other.Joining.ask( Object.fromEntries( new URLSearchParams( link.split( "#" )[ 1 ] ) ) );
	await other.Joining.join( "Robin" );
	const before = memory();
	const own = clients.flatMap( ( client ) => Array.from( { length: TABS } , () => new Tab( client ) ) );
	tabs = [ ...own , ...Array.from( { length: TABS } , () => new Tab( other ) ) ];
	for ( const tab of tabs ) running.push( tab.run() );
	await until( tabs , ( { opened } ) => opened === 1 );
	console.log( `       ${tabs.length} tabs are open. They take ${Math.round( memory() - before )} MB` );

	const page = await host.client.page( "/test" );
	const doc = ( verb , input ) => host.client.doc( page , verb , { collection: "cards" , ...input } );
	const made = doc( "docs.create" , { id: "seen" , data: { title: "Seen by all" } } );
	check( "a change is in every tab of its owner" , await until( own , ( { changes } ) => changes > 0 ) , CHANGE , "ms" );
	await made;
	for ( let at = 0; at < 50; at++ ) await doc( "docs.set" , { id: "seen" , fields: { at } } );
	check( "memory of the host" , memory() , MEMORY , "MB" );
	await pause( 500 );
	if ( tabs.at( -1 ).changes > 0 ) throw new Error( "somebody heard of a doc that is not theirs" );

	await host.kill();
	await host.relaunch();
	check( "every tab is back after the host was killed" , await until( tabs , ( { opened } ) => opened > 1 ) , BACK , "ms" );
	check( "memory of the host after that" , memory() , MEMORY , "MB" );
} finally {
	for ( const { stop } of tabs ) stop.abort();
	await Promise.all( running );
	await host.stop();
}
process.exit( isGood ? 0 : 1 );
