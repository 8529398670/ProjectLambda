// Two accounts of the owner of a kept folder whose docs stay in step, with docs that the host cannot read.
import { anew , second } from "../browser/mover.js";

const pause = ( time ) => new Promise( ( resolve ) => { setTimeout( resolve , time ); } );

// until takes the turns of the browser until something is as it has to be.
async function until( client , look ) {
	for ( const end = Date.now() + 60_000; ; ) {
		await client.Mirrors.keepUp();
		if ( await look() ) return;
		if ( Date.now() > end ) throw new Error( "the mirror does not get in step" );
		await pause( 200 );
	}
}

// mirror makes both accounts, in an instance of their own, and waits until each has the docs of the other.
export async function mirror( client ) {
	const instance = await second( client , "Mirrored" );
	const accounts = [ await client.addAccount( instance , "Here" ) , await client.addAccount( instance , "There" ) ];
	for ( const [ at , account ] of accounts.entries() ) {
		const page = await client.page( "/test" , account );
		const id = [ "of-here" , "of-there" ][ at ];
		await client.doc( page , "docs.create" , { collection: "cards" , id , data: { title: id , n: 1 } } );
		await client.doc( page , "files.put" , { collection: "cards" , doc: id , file: new File( [ `a file of ${id}` ] , "a.txt" , { type: "text/plain" } ) } );
	}
	const [ from , other ] = accounts;
	const { items } = await client.send( "mirrors.people" , { from } );
	await client.Mirrors.offer( from , items.find( ( { id } ) => id === other ) , { kind: "all" } , "" , true );
	await until( client , async () => ( await inStep( client ) ) && ( await look( client , accounts ) ).every( ( { docs } ) => docs.length === 2 ) );
	return { accounts , seen: await look( client , accounts ) };
}

async function inStep( client ) {
	const [ one ] = ( await client.send( "mirrors.list" ) ).items;
	return one.in_step !== null && one.waits_for_from + one.waits_for_to + one.waits_for_host === 0;
}

// lookAtMirrored also changes a doc on one side, which has to arrive on the other.
export async function lookAtMirrored( client , { accounts } ) {
	anew( client );
	const seen = await look( client , accounts );
	const title = `${Date.now()}`;
	await client.doc( await client.page( "/test" , accounts[ 1 ] ) , "docs.set" , { collection: "cards" , id: await idOf( client , accounts[ 1 ] , "of-here" ) , fields: { later: title } } );
	const page = await client.page( "/test" , accounts[ 0 ] );
	await until( client , async () => ( await client.doc( page , "docs.get" , { collection: "cards" , id: "of-here" } ) ).data.later === title );
	return seen;
}

async function docsOf( client , account ) {
	const page = await client.page( "/test" , account );
	return ( await client.doc( page , "docs.list" , { collection: "cards" } ) ).items.sort( ( one , other ) => one.data.title < other.data.title ? -1 : 1 );
}

async function idOf( client , account , title ) {
	return ( await docsOf( client , account ) ).find( ( { data } ) => data.title === title ).id;
}

async function look( client , accounts ) {
	const sides = [];
	for ( const account of accounts ) {
		const page = await client.page( "/test" , account );
		const docs = [];
		for ( const { id , data } of await docsOf( client , account ) ) {
			const files = ( await client.doc( page , "files.list" , { collection: "cards" , doc: id } ) ).items;
			const texts = await Promise.all( files.map( async ( { id: file } ) => ( await client.doc( page , "files.get" , { collection: "cards" , file } ) ).blob.text() ) );
			docs.push( { id , title: data.title , n: data.n , texts } );
		}
		sides.push( { account , docs } );
	}
	return sides;
}
