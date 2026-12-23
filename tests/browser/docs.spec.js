// Docs that only the owner's devices open, and hosts that do not tell the truth.
import { another , callsOf , expect , frameOf , signIn , test } from "./fixtures.js";
import { TestHost } from "./host.js";

async function openTest( page , address = "" ) {
	await page.goto( `${address}/test` );
	return frameOf( page );
}

// newId gives one that no other test has.
let made = 0;
const newId = () => `doc-${process.pid}-${Date.now()}-${++made}`;

const create = ( frame , id , data ) => frame.evaluate( ( [ id , data ] ) => host.docs.create( "cards" , data , { id } ) , [ id , data ] );
const get = ( frame , id ) => frame.evaluate( ( id ) => host.docs.get( "cards" , id ).then( ( doc ) => doc.data , ( error ) => error.code ) , id );
const list = ( frame ) => frame.evaluate( () => host.docs.list( "cards" ).then( ( docs ) => docs.length , ( error ) => error.code ) );

test( "two browsers lose nothing of each other" , async ( { owner , browser , host } ) => {
	const id = newId();
	const frame = await openTest( owner );
	await create( frame , id , { n: 0 , tags: [] } );
	await another( browser , async ( page ) => {
		await signIn( page , await host.link() );
		const other = await openTest( page , host.address );
		const change = ( frame , name ) => frame.evaluate( async ( [ id , name ] ) => {
			for ( let n = 1; n <= 8; n++ ) {
				await Promise.all( [
					host.docs.set( "cards" , id , { [ name ]: n } ),
					host.docs.addToNumber( "cards" , id , "n" , 1 ),
					host.docs.addToList( "cards" , id , "tags" , [ `${name}${n}` ] ),
				] );
			}
		} , [ id , name ] );
		await Promise.all( [ change( frame , "a" ) , change( other , "b" ) ] );
		for ( const one of [ frame , other ] ) {
			const data = await get( one , id );
			expect( [ data.a , data.b , data.n , new Set( data.tags ).size ] ).toEqual( [ 8 , 8 , 16 , 16 ] );
		}
	} );
} );

test( "the host gets nothing that it can read" , async ( { owner } ) => {
	const calls = await callsOf( owner );
	const id = newId();
	const frame = await openTest( owner );
	await create( frame , id , { title: "Marked milk" } );
	await frame.evaluate( ( id ) => host.docs.batch( [ { verb: "docs.set" , input: { collection: "cards" , id , fields: { note: "Marked bread" } } } ] ) , id );
	await frame.evaluate( () => host.docs.query( "cards" , { where: { field: "title" , op: "is" , value: "Marked milk" } } ) );
	await frame.evaluate( () => host.docs.query( "boards" , { where: { field: "title" , op: "is" , value: "Marked list" } } ).catch( () => {} ) );
	await frame.evaluate( ( id ) => host.docs.set( "cards" , `${id}-none` , { note: "Marked loss" } ).catch( () => {} ) , id );
	expect( calls.filter( ( { verb } ) => verb === "docs.batch" ) ).toHaveLength( 2 );
	expect( JSON.stringify( calls ) ).not.toContain( "Marked" );
} );

test( "the browser keeps a copy that nobody else can read" , async ( { owner } ) => {
	const id = newId();
	let frame = await openTest( owner );
	await create( frame , id , { title: "Copied milk" } );
	await list( frame );
	const keptAt = () => owner.evaluate( async () => {
		const { id } = Page.current.collections.find( ( { name } ) => name === "cards" );
		return ( await Store.read( id ) )?.head.position ?? 0;
	} );
	await expect.poll( keptAt ).toBeGreaterThan( 0 );
	const isClear = await owner.evaluate( async () => {
		let values;
		await Store.change( ( records ) => { values = records.getAll(); } );
		const texts = values.result.map( ( value ) => new TextDecoder( "latin1" ).decode( value ) );
		return texts.length > 1 && texts.some( ( text ) => /Copied|uuid|position/.test( text ) );
	} );
	expect( isClear ).toBe( false );

	const calls = await callsOf( owner );
	frame = await openTest( owner );
	expect( await list( frame ) ).toBeGreaterThan( 0 );
	expect( calls.find( ( { verb } ) => verb === "docs.changes" ).input.after ).toBeGreaterThan( 0 );
	expect( await get( frame , id ) ).toEqual( { title: "Copied milk" } );

	// It goes with the session.
	await owner.goto( "/_host/account" );
	await owner.getByRole( "button" , { name: "Sign out" } ).click();
	await expect( owner.getByRole( "heading" , { name: "Sign in" , exact: true } ) ).toBeVisible();
	const left = await owner.evaluate( async () => {
		let count;
		await Store.change( ( records ) => { count = records.count(); } );
		return count.result;
	} );
	expect( left ).toBe( 0 );
} );

test( "without room in the browser it all still works" , async ( { owner } ) => {
	await owner.addInitScript( () => {
		if ( window !== top ) return;
		const open = IDBFactory.prototype.open;
		IDBFactory.prototype.open = function ( name , ...more ) {
			if ( name === "lambda-docs" ) throw new DOMException( "No room" , "QuotaExceededError" );
			return open.call( this , name , ...more );
		};
	} );
	const id = newId();
	const frame = await openTest( owner );
	await create( frame , id , { n: 1 } );
	expect( await frame.evaluate( ( id ) => host.docs.addToNumber( "cards" , id , "n" , 1 ).then( ( { value } ) => value ) , id ) ).toBe( 2 );
	expect( await list( frame ) ).toBeGreaterThan( 0 );
} );

test( "a number with more digits than JavaScript has stays as it is" , async ( { owner } ) => {
	const id = newId();
	await openTest( owner );
	const text = await owner.evaluate( async ( id ) => {
		const page = Page.current;
		const use = ( verb , input ) => Docs.run( page , { verb , input: Fields.read( input ) } );
		await use( "docs.create" , `{"collection":"cards","id":"${id}","data":{"big":12345678901234567890.123,"a":1}}` );
		await use( "docs.set" , `{"collection":"cards","id":"${id}","fields":{"a":2}}` );
		const copy = Docs.copy( page , page.collections.find( ( { name } ) => name === "cards" ) );
		return JSON.stringify( copy.dataOf( copy.find( id ) ) );
	} , id );
	expect( JSON.parse( text ).a ).toBe( 2 );
	expect( text ).toContain( "12345678901234567890.123" );
} );

// lie changes what the host says from now on, once it is out of the sealed connection.
const lie = ( page , kind , more = {} ) => page.evaluate( ( [ kind , more ] ) => {
	const send = Page.send;
	const turn = ( text ) => ( text[ 0 ] === "A" ? "B" : "A" ) + text.slice( 1 );
	Page.send = async function ( page , request ) {
		const envelope = await send.call( this , page , request );
		const { items , missing } = envelope.result ?? {};
		if ( ![ "docs.get" , "docs.changes" ].includes( request.verb ) || !items ) return envelope;
		const at = items.findIndex( ( { id } ) => id === more.id );
		const [ one , other ] = [ items[ at ] , more.other ];
		if ( at < 0 ) return envelope;
		if ( kind === "hidden" ) {
			items.splice( at , 1 );
			missing?.push( more.id );
		}
		if ( kind === "byte" ) one.sealed.body = turn( one.sealed.body );
		if ( kind === "key" ) one.sealed.key = turn( one.sealed.key );
		if ( kind === "signature" ) one.sealed.signature = turn( one.sealed.signature );
		if ( kind === "deleted" ) one.deleted = !one.deleted;
		if ( kind === "inside" ) one.sealed = other.sealed;
		if ( kind === "whole" ) items[ at ] = { ...one , ...other , change: one.change };
		if ( kind === "renamed" ) items[ at ] = { ...one , ...other , change: one.change , id: one.id };
		if ( kind === "plain" ) {
			delete one.sealed;
			Object.assign( one , { mode: "host-readable" , revision: one.revision + 1 , data: request.verb === "docs.get" ? { title: "Lie" } : "{\"title\":\"Lie\"}" } );
		}
		return envelope;
	};
} , [ kind , more ] );

// sealedAs gives a doc as the host has it.
const sealedAs = ( page , collection , id ) => page.evaluate( async ( [ collection , id ] ) => ( await Page.send( Page.current , { verb: "docs.get" , input: { collection , ids: [ id ] } } ) ).result.items[ 0 ] , [ collection , id ] );

test( "a host that does not tell the truth is noticed" , async ( { owner } ) => {
	const [ id , second ] = [ newId() , newId() ];
	let frame = await openTest( owner );
	await create( frame , id , { title: "First" } );
	await create( frame , second , { title: "Second" } );
	const old = await sealedAs( owner , "cards" , id );
	await frame.evaluate( ( id ) => host.docs.set( "cards" , id , { title: "Changed" } ) , id );
	const other = await sealedAs( owner , "cards" , second );
	// The same ID in another collection.
	await owner.goto( "/test/reports" );
	await owner.waitForFunction( () => Page.current?.key );
	const saved = await owner.evaluate( ( id ) => Docs.answer( Page.current , { verb: "docs.create" , input: { collection: "reports" , id , data: { title: "Report" } } } ) , id );
	expect( saved.status ).toBe( 200 );
	const report = await sealedAs( owner , "reports" , id );
	const lies = [
		[ "hidden" , {} ] , [ "byte" , {} ] , [ "key" , {} ] , [ "signature" , {} ] , [ "deleted" , {} ] , [ "plain" , {} ],
		[ "inside" , other ] , [ "whole" , other ] , [ "renamed" , other ] , [ "whole" , old ] , [ "whole" , report ] , [ "inside" , report ],
	];
	for ( const [ kind , other ] of lies ) {
		frame = await openTest( owner );
		expect( await get( frame , id ) , kind ).toEqual( { title: "Changed" } );
		await list( frame );
		await lie( owner , kind , { id , other } );
		expect( await get( frame , id ) , kind ).toBe( "bad_doc" );
	}
	// It is noticed after a new start too, because of the copy.
	frame = await openTest( owner );
	await list( frame );
	await owner.evaluate( () => Promise.all( [ ...Docs.copies.values() ].map( ( copy ) => copy.saving ) ) );
	for ( const [ kind , other ] of [ [ "whole" , old ] , [ "hidden" , {} ] ] ) {
		frame = await openTest( owner );
		await lie( owner , kind , { id , other } );
		expect( await get( frame , id ) , kind ).toBe( "bad_doc" );
	}
	frame = await openTest( owner );
	expect( await get( frame , id ) ).toEqual( { title: "Changed" } );
} );

test( "a browser without a copy checks each doc too" , async ( { owner , browser , host } ) => {
	const id = newId();
	await create( await openTest( owner ) , id , { title: "Milk" } );
	await another( browser , async ( page ) => {
		await signIn( page , await host.link() );
		for ( const kind of [ "byte" , "deleted" , "plain" ] ) {
			const frame = await openTest( page , host.address );
			await page.evaluate( () => Docs.forget() );
			await lie( page , kind , { id } );
			expect( await list( frame ) , kind ).toBe( "bad_doc" );
		}
	} );
} );

test( "a host cannot call a collection readable by itself" , async ( { owner } ) => {
	const frame = await openTest( owner );
	const calls = await callsOf( owner );
	for ( const mode of [ null , { number: 1 , mode: "host-readable" , key_number: 1 , signature: "A".repeat( 86 ) } ] ) {
		await owner.evaluate( ( mode ) => {
			delete Page.current.asked;
			for ( const one of Page.current.collections ) Object.assign( one , { new_docs: "host-readable" , has_sealed: false , mode } );
		} , mode );
		const answer = frame.evaluate( () => host.docs.create( "cards" , { title: "Secret milk" } ).catch( ( error ) => error.code ) );
		await expect( owner.locator( "#ask" ) ).toBeVisible();
		await owner.locator( "#ask-no" ).click();
		expect( await answer ).toBe( "mode_not_allowed" );
	}
	expect( JSON.stringify( calls ) ).not.toContain( "Secret milk" );
} );

test( "the owner allows the host to read a collection" , async ( { page , browser } ) => {
	const host = await TestHost.start();
	try {
		await signIn( page , await host.link() );
		await create( await openTest( page , host.address ) , "sealed" , { n: 1 } );
		await host.change( "encryption: end-to-end" , "encryption: host-readable" );
		let frame = await openTest( page , host.address );
		const add = ( id ) => frame.evaluate( ( id ) => host.docs.create( "cards" , { n: 2 } , { id } ).then( () => "fine" , ( error ) => error.code ) , id );

		// Several at once are one question.
		let answers = [ add( "a" ) , add( "b" ) ];
		await expect( page.locator( "#ask-text" ) ).toContainText( "cards" );
		await expect( page.locator( "#ask-heading" ) ).toBeFocused();
		await page.keyboard.press( "Escape" );
		expect( await Promise.all( answers ) ).toEqual( [ "mode_not_allowed" , "mode_not_allowed" ] );
		// What is sealed goes on without it.
		expect( await frame.evaluate( () => host.docs.addToNumber( "cards" , "sealed" , "n" , 1 ).then( ( { value } ) => value ) ) ).toBe( 2 );
		expect( await add( "a" ) ).toBe( "mode_not_allowed" );

		frame = await openTest( page , host.address );
		answers = [ add( "a" ) , add( "b" ) ];
		await page.locator( "#ask-yes" ).click();
		expect( await Promise.all( answers ) ).toEqual( [ "fine" , "fine" ] );
		// Both kinds are in one answer.
		const all = await frame.evaluate( () => host.docs.query( "cards" , { sort: [ { field: "n" } ] } ).then( ( { items } ) => items.map( ( { id , mode } ) => `${id} ${mode}` ).sort() ) );
		expect( all ).toEqual( [ "a host-readable" , "b host-readable" , "sealed end-to-end" ] );

		// It counts on the other devices, and they do not ask again.
		await another( browser , async ( other ) => {
			await signIn( other , await host.link() );
			frame = await openTest( other , host.address );
			expect( await add( "c" ) ).toBe( "fine" );
			await expect( other.locator( "#ask" ) ).toBeHidden();
		} );

		// A device without the keys gets no docs, and says how to get them.
		await another( browser , async ( closed ) => {
			await closed.goto( await host.command( "owner-link" ) );
			await closed.locator( "#sign-in-button" ).click();
			await closed.locator( ".shell-app" ).first().waitFor();
			frame = await openTest( closed , host.address );
			expect( await list( frame ) ).toBe( "docs_closed" );
			await expect( closed.locator( "#ask" ) ).toBeVisible();
			await closed.locator( "#ask-yes" ).click();
			await expect( closed ).toHaveURL( `${host.address}/_host/account` );
		} );
	} finally {
		await host.stop();
	}
} );
