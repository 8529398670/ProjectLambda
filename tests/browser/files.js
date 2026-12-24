// What files do is the same for docs that the host can read and for those that it cannot.
import { another , callsOf , expect , frameOf , signIn , test } from "./fixtures.js";

let made = 0;
export const newId = () => `files-${process.pid}-${Date.now()}-${++made}`;

export async function openTest( page , address = "" ) {
	await page.goto( `${address}/test` );
	return frameOf( page );
}

// withDoc opens the test page and makes a doc for files.
export async function withDoc( owner ) {
	const frame = await openTest( owner );
	const id = newId();
	await frame.evaluate( ( id ) => host.docs.create( "cards" , { title: "Milk" } , { id } ) , id );
	return { frame , id };
}

export const code = ( work ) => work.then( () => "fine" , ( error ) => error.message.match( /code:(\w+)/ )?.[ 1 ] ?? error.message );

// put attaches a text, and gives what is known of the file. `changed` makes it one that a person
// chose, which can go on after a break.
export const put = ( frame , doc , text , { name = "a.txt" , type = "text/plain" , times = 1 , changed = null } = {} ) => frame.evaluate( async ( { doc , text , name , type , times , changed } ) => {
	const parts = [ text.repeat( times ) ];
	const file = changed === null ? new Blob( parts , { type } ) : new File( parts , name , { type , lastModified: changed } );
	const told = [];
	try {
		const known = await host.files.put( "cards" , doc , file , { name , onProgress: ( progress ) => told.push( progress ) } );
		return { ...known , told };
	} catch ( error ) { throw new Error( `code:${error.code}` ); }
} , { doc , text , name , type , times , changed } );

export const get = ( frame , id , options ) => frame.evaluate( async ( [ id , options ] ) => {
	try {
		const { blob , ...known } = await host.files.get( id , options );
		const text = await blob.text();
		return { ...known , length: blob.size , text: text.slice( 0 , 50 ) , end: text.slice( -5 ) , kind: blob.type };
	} catch ( error ) { throw new Error( `code:${error.code}` ); }
} , [ id , options ] );

export const list = ( frame , doc ) => frame.evaluate( ( doc ) => host.files.list( "cards" , doc ).catch( ( error ) => { throw new Error( `code:${error.code}` ); } ) , doc );

// testFiles has the tests that are for both kinds.
export function testFiles( { isReadable } ) {
	test( "a file from the start to its end" , async ( { owner } ) => {
		const { frame , id } = await withDoc( owner );
		const calls = await callsOf( owner );
		const file = await put( frame , id , "Marked milk 🥛" , { name: "Marked name.txt" } );
		expect( file ).toMatchObject( { name: "Marked name.txt" , type: "text/plain" , size: 16 , collection: "cards" , doc: id , copies: [] } );
		expect( file.told ).toEqual( [ { sent: 0 , size: 16 } , { sent: 16 , size: 16 } ] );
		const got = await get( frame , file.id , { size: "small" } );
		// There is no small one, and it says so.
		expect( got ).toMatchObject( { text: "Marked milk 🥛" , kind: "text/plain" , name: "Marked name.txt" , copy: null } );
		await frame.evaluate( ( id ) => host.files.rename( id , "Marked bread.txt" ) , file.id );
		expect( ( await list( frame , id ) ).map( ( { name } ) => name ) ).toEqual( [ "Marked bread.txt" ] );
		const empty = await put( frame , id , "" );
		expect( await get( frame , empty.id ) ).toMatchObject( { length: 0 } );
		// The host is told nothing that it could read in the open.
		expect( JSON.stringify( calls ) ).not.toContain( "Marked" );
		for ( const { id } of [ file , empty ] ) await frame.evaluate( ( id ) => host.files.delete( id ) , id );
		expect( await list( frame , id ) ).toEqual( [] );
		expect( await code( get( frame , file.id ) ) ).toBe( "no_file" );
	} );

	test( "several pieces, and a break in between" , async ( { owner } ) => {
		const { frame , id } = await withDoc( owner );
		const text = { times: 2_500_000 , changed: 1_700_000_000_000 };
		await owner.evaluate( () => { Files.TRY_FOR = 1; } );
		const calls = await callsOf( owner );
		// The third piece and all after it are lost.
		await owner.evaluate( () => {
			const send = Page.send;
			Page.send = function ( page , request , beside ) {
				if ( request.verb === "files.send" && request.input.piece > 1 && !window.isMended ) return Transport.failed( 0 , "unreachable" , "Lost." , { source: "host" } );
				return send.call( this , page , request , beside );
			};
		} );
		expect( await code( put( frame , id , "0123456789" , text ) ) ).toBe( "unreachable" );
		expect( await list( frame , id ) ).toEqual( [] );
		await owner.evaluate( () => { window.isMended = true; } );
		calls.length = 0;
		const file = await put( frame , id , "0123456789" , text );
		const sent = calls.filter( ( { verb } ) => verb === "files.send" ).map( ( { input } ) => input.piece );
		expect( sent.sort() ).toEqual( [ 2 , 3 ] );
		expect( calls.some( ( { verb } ) => verb === "files.start" ) ).toBe( false );
		expect( file.told[ 0 ] ).toEqual( { sent: 16_000_000 , size: 25_000_000 } );
		expect( await get( frame , file.id ) ).toMatchObject( { length: 25_000_000 , end: "56789" } );
	} );

	test( "a doc that changes a lot still opens its files" , async ( { owner , browser , host } ) => {
		const { frame , id } = await withDoc( owner );
		const file = await put( frame , id , "Kept" );
		await frame.evaluate( async ( id ) => { for ( let n = 0; n < 100; n++ ) await host.docs.set( "cards" , id , { n } ); } , id );
		await another( browser , async ( page ) => {
			await signIn( page , await host.link() );
			const other = await openTest( page , host.address );
			expect( ( await get( other , file.id ) ).text ).toBe( "Kept" );
			const more = await put( other , id , "More" );
			await other.evaluate( ( id ) => host.docs.set( "cards" , id , { n: -1 } ) , id );
			expect( ( await get( frame , more.id ) ).text ).toBe( "More" );
		} );
		await frame.evaluate( ( id ) => host.docs.delete( "cards" , id ) , id );
		expect( await code( get( frame , file.id ) ) ).toBe( "no_file" );
	} );

	test( "two browsers add the first file at once" , async ( { owner , browser , host } ) => {
		const { frame , id } = await withDoc( owner );
		await another( browser , async ( page ) => {
			await signIn( page , await host.link() );
			const other = await openTest( page , host.address );
			const change = ( frame ) => frame.evaluate( async ( id ) => { for ( let n = 0; n < 5; n++ ) await host.docs.addToNumber( "cards" , id , "n" , 1 ); } , id );
			const files = await Promise.all( [ put( frame , id , "One" ) , put( other , id , "Two" ) , put( other , id , "Three" ) , change( frame ) , change( other ) ] );
			for ( const one of [ frame , other ] ) {
				expect( await list( one , id ) ).toHaveLength( 3 );
				for ( const [ at , text ] of [ "One" , "Two" , "Three" ].entries() ) expect( ( await get( one , files[ at ].id ) ).text ).toBe( text );
				expect( await one.evaluate( async ( id ) => ( await host.docs.get( "cards" , id ) ).data.n , id ) ).toBe( 10 );
			}
		} );
	} );

	test( "small copies of a picture" , async ( { owner } ) => {
		const { frame , id } = await withDoc( owner );
		const got = await frame.evaluate( async ( id ) => {
			const canvas = Object.assign( document.createElement( "canvas" ) , { width: 3000 , height: 1500 } );
			const context = canvas.getContext( "2d" );
			for ( let x = 0; x < 3000; x += 10 ) {
				context.fillStyle = `hsl(${x} 80% 50%)`;
				context.fillRect( x , ( x * 7 ) % 900 , 10 , 600 );
			}
			const picture = await new Promise( ( resolve ) => { canvas.toBlob( resolve , "image/jpeg" , 1 ); } );
			const file = await host.files.put( "cards" , id , picture , { name: "photo.jpg" } );
			const sizes = {};
			for ( const size of [ "small" , "medium" , undefined ] ) {
				const { blob , copy } = await host.files.get( file.id , { size } );
				const { width , height } = await createImageBitmap( blob );
				sizes[ size ?? "whole" ] = [ copy , width , height , blob.type !== "image/png" ];
			}
			return { copies: file.copies.sort() , sizes , listed: ( await host.files.list( "cards" , id ) ).length };
		} , id );
		expect( got ).toEqual( {
			copies: [ "medium" , "small" ],
			sizes: { small: [ "small" , 512 , 256 , true ] , medium: [ "medium" , 2048 , 1024 , true ] , whole: [ null , 3000 , 1500 , true ] },
			listed: 1,
		} );
	} );

	test( "a lambda reads and writes files" , async ( { owner } ) => {
		const { frame , id } = await withDoc( owner );
		const file = await put( frame , id , "0123456789" , { times: 900_000 , name: "Ünlocked 🔑.txt" } );
		const run = ( steps , change ) => frame.evaluate( async ( [ steps , id , change ] ) => ( await host.call( "lambdas/files" , { steps } , { docs: [ { collection: "cards" , ids: [ id ] , change } ] } ) ).answers , [ steps , id , change ] );
		const about = { collection: "cards" , doc: id , name: "made" , type: "text/plain" };
		const [ all , part , written , small ] = await run( [
			{ get: file.id },
			{ get: file.id , range: "bytes=7999995-8000004" },
			{ put: about , text: "abcdefghij" , times: 500_000 },
			{ put: { ...about , copy_of: file.id , copy: "small" } , text: "tiny" },
		] , true );
		expect( all ).toMatchObject( { status: 200 , length: 9_000_000 , about: { name: "Ünlocked 🔑.txt" , size: 9_000_000 } } );
		expect( part ).toMatchObject( { status: 206 , text: "5678901234" } );
		expect( await get( frame , written.result.id ) ).toMatchObject( { length: 5_000_000 , end: "fghij" , name: "made" } );
		expect( small.error ).toBeUndefined();
		expect( await get( frame , file.id , { size: "small" } ) ).toMatchObject( { text: "tiny" , copy: "small" } );
		if ( isReadable ) return;
		// Without the right to change the doc, and without its key.
		expect( ( await run( [ { put: about , text: "a" } ] , false ) )[ 0 ].error.code ).toBe( "not_allowed" );
		const other = await withDoc( owner );
		expect( ( await other.frame.evaluate( async ( [ file , id ] ) => ( await host.call( "lambdas/files" , { steps: [ { get: file } ] } , { docs: [ { collection: "cards" , ids: [ id ] } ] } ) ).answers , [ file.id , other.id ] ) )[ 0 ].error.code ).toBe( "no_key" );
	} );
}
