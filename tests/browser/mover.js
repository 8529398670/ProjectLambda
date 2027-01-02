// What the tests of moves without a window share: somebody with docs of every kind, a place to go to,
// and all that they have, to compare it with what is there afterwards.
import { createHash } from "node:crypto";

const pause = ( time ) => new Promise( ( resolve ) => { setTimeout( resolve , time ); } );

// lines does the work for each item, some at a time.
export async function lines( items , work , count = 12 ) {
	const left = [ ...items ];
	await Promise.all( Array.from( { length: count } , async () => { while ( left.length > 0 ) await work( left.shift() ); } ) );
}

// joined gives the browser of somebody who came with an invite, and their account.
export async function joined( host , name ) {
	const { items: [ { id , instance } ] } = await host.client.send( "accounts.list" );
	const { link } = await host.client.Letting.invite( id , "user" );
	// The client of the host that is given, because two shells do not fit into one process.
	const other = await host.client.constructor.open( host.address , `http://127.0.0.1:${host.port}` );
	await other.Joining.ask( Object.fromEntries( new URLSearchParams( link.split( "#" )[ 1 ] ) ) );
	await other.Joining.join( name );
	const { items } = await other.send( "accounts.list" );
	return { other , account: items[ 0 ].id , instance: instance.id };
}

// second makes another instance that has all that the first one has.
export async function second( client , name ) {
	const { items: [ home ] } = await client.send( "instances.all" );
	const { instance } = await client.send( "instances.make" , { name , from: home.id , apps: home.apps.map( ( { id } ) => id ) , collections: home.collections } );
	return instance.id;
}

// allowFor says for somebody that the host can read what they save.
export async function allowFor( client , account , path = "/test" ) {
	const page = await client.page( path , account );
	const { newest , all } = await client.Keys.of( page.me.id );
	const { id } = page.collections.find( ( { name } ) => name === "cards" );
	const signature = await client.Crypt.sign( all.get( newest ).signer , "collection.mode" , [ page.instance.id , id , 1 , 1 ] );
	const proof = client.Docs.copy( page , { id } ).proofOf( all.get( newest ) , signature );
	await client.raw( page , "collections.sign_mode" , { collection: "cards" , mode: "host-readable" , number: 1 , key_number: newest , signature: client.Crypt.base64( signature ) , proof } );
}

// fill makes docs of one mode. Some of them have files and old copies, and some are in the trash.
export async function fill( client , account , mode , count ) {
	const page = await client.page( "/test" , account );
	const doc = ( verb , input ) => client.doc( page , verb , { collection: "cards" , ...input } );
	const numbers = Array.from( { length: count } , ( _ , number ) => number );
	await lines( numbers , async ( number ) => {
		const id = `${mode}-${number}`;
		await doc( "docs.create" , { id , data: { title: id , text: `${mode} `.repeat( number % 50 ) , deep: { number , list: [ number , null , "ä" ] } } } );
		if ( number % 25 === 0 ) for ( const text of [ "second" , "third" ] ) await doc( "docs.set" , { id , fields: { text } } );
		if ( number % 100 === 0 ) await doc( "files.put" , { doc: id , file: new File( [ `${id} `.repeat( 500 + number * 20 ) ] , `${id}.txt` , { type: "text/plain" } ) } );
		if ( number % 40 === 39 ) await doc( "docs.delete" , { id } );
	});
}

async function all( ask ) {
	const found = [];
	for ( let cursor; ; ) {
		const { items , next } = await ask( { limit: 500 , ...cursor && { cursor } } );
		found.push( ...items );
		if ( !next ) return found;
		cursor = next;
	}
}

// seen gives every doc, with what it was before, and every file by what is in it.
export async function seen( client , account ) {
	const page = await client.page( "/test" , account );
	const doc = ( verb , input ) => client.doc( page , verb , { collection: "cards" , ...input } );
	const found = {};
	const there = await all( ( input ) => doc( "docs.list" , input ) );
	for ( const { id , data , revision } of there ) found[ id ] = { data , revision };
	for ( const { id } of await all( ( input ) => doc( "docs.trash" , input ) ) ) found[ id ] = { isInTrash: true };
	await lines( there , async ( { id } ) => {
		const number = Number( id.split( "-" ).at( -1 ) );
		if ( number % 25 === 0 ) found[ id ].copies = ( await doc( "docs.copies" , { id } ) ).items.map( ( { revision , data } ) => ( { revision , data } ) );
		if ( number % 100 !== 0 ) return;
		found[ id ].files = await Promise.all( ( await doc( "files.list" , { doc: id } ) ).items.map( async ( { id: file , name , size } ) => {
			const { blob } = await doc( "files.get" , { file } );
			return { file , name , size , hash: createHash( "sha256" ).update( Buffer.from( await blob.arrayBuffer() ) ).digest( "hex" ) };
		}));
	});
	return JSON.parse( JSON.stringify( found ) );
}

// begin has the owner move somebody, and gives their account there.
export async function begin( client , account , to ) {
	await client.Owner.catchUp();
	const wanted = { account , to , role: "user" };
	const plan = await client.send( "carry.plan" , wanted );
	await client.Carrying.start( wanted , plan );
	return plan.into;
}

// anew leaves a connection, as a browser does when the host was away.
export const anew = ( client ) => { if ( client.Connection.current ) client.Connection.end( client.Connection.current ); };

// carried keeps the browser of somebody at work until no move is left. It can fail at any time.
export async function carried( host , client , account , { until = () => true } = {} ) {
	for ( const end = Date.now() + 300_000; ; ) {
		const items = await host.client.send( "carry.list" ).then( ( found ) => found.items , () => null );
		if ( items?.length === 0 && until() ) return;
		if ( Date.now() > end ) throw new Error( `the move does not end: ${JSON.stringify( items )}` );
		const page = await client.Page.openAccount( account ).catch( () => null );
		if ( page ) await client.Carrying.keepUp( page ).catch( () => {} ); else anew( client );
		await pause( 50 );
	}
}
