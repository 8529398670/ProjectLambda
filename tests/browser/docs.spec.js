// Docs that only the owner's devices open, and hosts that do not tell the truth.
import { another , callsOf , expect , frameOf , isOpen , setUp , signIn , test } from "./fixtures.js";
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
				]);
			}
		} , [ id , name ] );
		await Promise.all( [ change( frame , "a" ) , change( other , "b" ) ] );
		for ( const one of [ frame , other ] ) {
			const data = await get( one , id );
			expect( [ data.a , data.b , data.n , new Set( data.tags ).size ] ).toEqual( [ 8 , 8 , 16 , 16 ] );
		}
	});
});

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
});

test( "the browser keeps a copy that nobody else can read" , async ( { owner } ) => {
	const id = newId();
	let frame = await openTest( owner );
	await create( frame , id , { title: "Copied milk" } );
	await list( frame );
	const keptAt = () => owner.evaluate( async () => {
		const { id } = Page.current.collections.find( ( { name } ) => name === "cards" );
		return ( await Store.read( `${id} ${Page.current.me.id}` ) )?.head.position ?? "";
	});
	await expect.poll( keptAt ).not.toBe( "" );
	const isClear = await owner.evaluate( async () => {
		let values;
		await Store.change( ( records ) => { values = records.getAll(); } );
		const texts = values.result.map( ( value ) => new TextDecoder( "latin1" ).decode( value ) );
		return texts.length > 1 && texts.some( ( text ) => /Copied|uuid|position/.test( text ) );
	});
	expect( isClear ).toBe( false );

	const calls = await callsOf( owner );
	frame = await openTest( owner );
	expect( await list( frame ) ).toBeGreaterThan( 0 );
	expect( calls.find( ( { verb } ) => verb === "docs.changes" ).input.after ).not.toBe( "" );
	expect( await get( frame , id ) ).toEqual( { title: "Copied milk" } );

	// It goes with the session.
	await owner.goto( "/_host/account" );
	await owner.getByRole( "button" , { name: "Sign out" } ).click();
	await expect( owner.getByRole( "heading" , { name: "Sign in" , exact: true } ) ).toBeVisible();
	const left = await owner.evaluate( async () => {
		let count;
		await Store.change( ( records ) => { count = records.count(); } );
		return count.result;
	});
	expect( left ).toBe( 0 );
});

test( "without room in the browser it all still works" , async ( { owner } ) => {
	await owner.addInitScript( () => {
		if ( window !== top ) return;
		const open = IDBFactory.prototype.open;
		IDBFactory.prototype.open = function ( name , ...more ) {
			if ( name === "lambda-docs" ) throw new DOMException( "No room" , "QuotaExceededError" );
			return open.call( this , name , ...more );
		};
	});
	const id = newId();
	const frame = await openTest( owner );
	await create( frame , id , { n: 1 } );
	expect( await frame.evaluate( ( id ) => host.docs.addToNumber( "cards" , id , "n" , 1 ).then( ( { value } ) => value ) , id ) ).toBe( 2 );
	expect( await list( frame ) ).toBeGreaterThan( 0 );
});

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
});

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

	// That a change of this browser was only written, and never read again, is enough.
	const before = ( await owner.evaluate( ( id ) => Page.send( Page.current , { verb: "docs.get" , input: { collection: "cards" , ids: [ id ] } } ) , id ) ).result.items[ 0 ];
	await frame.evaluate( ( id ) => host.docs.set( "cards" , id , { title: "Last" } ) , id );
	await owner.evaluate( () => Promise.all( [ ...Docs.copies.values() ].map( ( copy ) => copy.saving ) ) );
	frame = await openTest( owner );
	await lie( owner , "whole" , { id , other: before } );
	expect( await get( frame , id ) ).toBe( "bad_doc" );
});

// Each part works on a copy of its own, with a host that is only what the test says.
test( "an old doc, an old key and a late answer" , async ( { page , fresh } ) => {
	await setUp( page , fresh );
	await page.evaluate( () => Owner.renew( () => false , [] , true ) );
	const found = await page.evaluate( async () => {
		const [ { id: account } ] = ( await Owner.catchUp() ).accounts;
		const newId = () => Transport.newId();
		const start = async ( collection = newId() ) => {
			const copy = new Copy( collection , "10111213-1415-1617-1819-1a1b1c1d1e1f" , account );
			copy.ask = async () => ( { items: [] } );
			await copy.open();
			return copy;
		};
		const make = ( copy , before , data ) => copy.seal( before , "card" , data , false , { action_id: newId() } , null ).then( ( { item } ) => item );
		const answer = ( items , last , permits = {} ) => ( { items , lost: [] , lists: [] , next: String( last ) , more: false , permits } );
		const take = ( copy , given , asked ) => copy.take( given , asked ?? ++Copy.clock , false ).then( () => copy.dataOf( copy.find( "card" ) ).t , ( { code } ) => code );
		// permit gives a lambda's change of a doc, and the permit for it.
		const permit = async ( copy , before , number , from , wrap , ofLambda ) => {
			const { publicKey , key , action } = ofLambda ?? { ...await Crypt.signer( Crypt.random( 32 ) ) , action: newId() };
			const text = JSON.stringify( { sign: Crypt.base64( publicKey ) , instance: copy.instance , account , action , collections: { [ copy.id ]: { change: { [ before.uuid ]: [ from , Crypt.shortHash( before.sealed.key ) ] } } } } );
			const name = Crypt.shortHash( text );
			const signature = Crypt.base64( await Crypt.sign( copy.keys.all.get( number ).signer , "lambda.permit" , [ text ] ) );
			const item = { ...before , revision: before.revision + 1 };
			const [ own , wrapped ] = wrap ? wrap() : [ copy.keyOf( before ) , Crypt.fromBase64( before.sealed.key ) ];
			const body = Crypt.seal( own , "doc.body" , [ item.uuid , item.revision ] , Crypt.utf8( '{"t":"lambda"}' ) );
			item.sealed = { action , key: Crypt.base64( wrapped ) , key_number: 2 , body: Crypt.base64( body ) , permit: name };
			item.sealed.signature = Crypt.base64( await Crypt.sign( key , "doc.change" , copy.fields( item , item.sealed , wrapped , body ) ) );
			return [ item , { [ name ]: { text , signature , key_number: number } } , { publicKey , key , action } ];
		};
		const found = {};

		// A removed device signs a permit with the key it knows, for a lambda of its own.
		let copy = await start();
		let first = await make( copy , null , { t: "first" } );
		copy.put( first );
		const wrap = () => {
			const own = Crypt.random( 32 );
			return [ own , Crypt.sealBox( Keys.boxOf( copy.keys.all.get( 2 ) ).publicKey , "doc.key.account" , [ copy.id , first.uuid , 2 ] , own ) ];
		};
		found.removed = [];
		for ( const number of [ 1 , 2 ] ) {
			const [ item , permits ] = await permit( copy , first , number , 9e15 );
			found.removed.push( await take( copy , answer( [ item ] , 1 , permits ) ) );
		}

		// A host that kept the permit does not know the doc's key, and gives it another.
		copy = await start();
		copy.put( first = await make( copy , null , { t: "first" } ) );
		const forged = await permit( copy , first , 2 , 1 , wrap );
		found.forged = await take( copy , answer( [ forged[ 0 ] ] , 1 , forged[ 1 ] ) );
		// It knows an old key, and there was a change by a device and then by another lambda.
		const early = await permit( copy , first , 2 , 1 );
		const mine = await make( copy , first , { t: "mine" } );
		copy.put( mine );
		const other = await permit( copy , mine , 2 , 2 );
		found.gap = [ await take( copy , answer( [ other[ 0 ] ] , 1 , other[ 1 ] ) ) ];
		const [ replayed , replayedPermits ] = await permit( copy , { ...first , revision: 3 } , 2 , 1 , null , early[ 2 ] );
		found.gap.push( await take( copy , answer( [ replayed ] , 2 , replayedPermits ) ) );

		// A lambda's change arrives after this browser has gone on from it.
		copy = await start();
		first = await make( copy , null , { t: "first" } );
		copy.put( first );
		const slow = ++Copy.clock;
		const [ item , permits ] = await permit( copy , first , 2 , 1 );
		await take( copy , answer( [ item ] , 1 , permits ) );
		copy.put( await make( copy , item , { t: "mine" } ) );
		found.late = await take( copy , answer( [ { ...item , change: 7 } ] , 7 , permits ) , slow );

		// The host says that it has another history, and nothing in it.
		copy = await start();
		first = await make( copy , null , { t: "first" } );
		const second = await make( copy , first , { t: "second" } );
		await copy.sync( async () => answer( [ { ...first , change: 40 } ] , 40 ) , false );
		copy.put( second );
		await copy.sync( async () => answer( [] , 1 ) , false );
		await copy.saving;
		copy = await start( copy.id );
		found.again = [ copy.position , copy.hasSealed , await take( copy , answer( [ first ] , 1 ) ) , await take( copy , answer( [ second ] , 1 ) ) ];

		// This tab changes a doc while it checks a change of a lambda that had the old key.
		copy = await start();
		copy.put( first = await make( copy , null , { t: "first" } ) );
		const next = await make( copy , first , { t: "mine" } );
		const [ racing , racingPermits ] = await permit( copy , { ...first , revision: 2 } , 2 , 1 );
		copy.isSigned = async ( ...given ) => {
			const isRight = await Copy.prototype.isSigned.apply( copy , given );
			copy.put( next );
			return isRight;
		};
		found.race = [ await take( copy , answer( [ racing ] , 1 , racingPermits ) ) , copy.dataOf( copy.find( "card" ) ).t ];

		// Many docs with a key that this tab has not seen are one question.
		copy = await start();
		const many = await Promise.all( [ 1 , 2 , 3 , 4 ].map( ( n ) => copy.seal( null , `many-${n}` , { n } , false , { action_id: newId() } , null ).then( ( { item } ) => item ) ) );
		copy.keys = { ...copy.keys , all: new Map( [ ...copy.keys.all ].filter( ( [ number ] ) => number !== 2 ) ) };
		const { of } = Keys;
		found.asked = 0;
		Keys.of = ( ...given ) => {
			found.asked += 1;
			return of.apply( Keys , given );
		};
		await copy.take( answer( many , 1 ) , ++Copy.clock , false );
		Keys.of = of;

		// Another tab signs in again, which leaves nothing of what was kept.
		copy = await start();
		first = await make( copy , null , { t: "first" } );
		await copy.sync( async () => answer( [ { ...first , change: 1 } ] , 1 ) , false );
		await copy.saving;
		const { saved } = await Crypt.newDevice();
		const device = await Device.read();
		await Device.change( ( store ) => store.put( { ...device , lock: saved.lock } , "current" ) );
		const { item: more } = await copy.seal( null , "more" , { t: "more" } , false , { action_id: newId() } , null );
		await copy.sync( async () => answer( [ { ...more , change: 2 } ] , 2 ) , false );
		await copy.saving;
		copy = await start( copy.id );
		// A new pass for the same app and host leaves what this browser has seen.
		const { state } = await Device.preparePass( "/" );
		const { saved: renewed } = await Device.read( `pass/${state}` );
		const { host , app } = await Device.read();
		const { number , person } = ( await Device.read() ).list;
		await Device.keepAt( renewed , { host , app } , person );
		found.list = ( await Device.read() ).list.number === number;
		const kept = async () => {
			copy = await start( copy.id );
			return [ copy.position , [ ...copy.docs.values() ].map( ( { item } ) => item.id ).sort() ];
		};
		found.kept = await kept();
		// Nothing of one host is there for another.
		await Device.keepAt( renewed , { host: Crypt.random( host.length ) , app } );
		found.others = ( await Device.read() ).list === undefined;
		found.left = await kept();
		return found;
	});
	expect( found.removed ).toEqual( [ "bad_doc" , "lambda" ] );
	expect( found.forged ).toBe( "bad_doc" );
	expect( found.asked ).toBe( 1 );
	expect( found.race ).toEqual( [ "bad_doc" , "mine" ] );
	expect( [ found.list , found.others ] ).toEqual( [ true , true ] );
	expect( found.gap ).toEqual( [ "lambda" , "bad_doc" ] );
	expect( found.kept ).toEqual( [ "2" , [ "card" , "more" ] ] );
	expect( found.left ).toEqual( [ "" , [] ] );
	expect( found.late ).toBe( "mine" );
	expect( found.again ).toEqual( [ "1" , true , "bad_doc" , "second" ] );
});

test( "each change gives a doc a new key" , async ( { owner } ) => {
	const id = newId();
	const frame = await openTest( owner );
	await create( frame , id , { n: 1 } );
	const before = await sealedAs( owner , "cards" , id );
	await frame.evaluate( ( id ) => host.docs.set( "cards" , id , { n: 2 } ) , id );
	const after = await sealedAs( owner , "cards" , id );
	const open = ( key , item ) => owner.evaluate( ( [ key , item ] ) => {
		const copy = Docs.copy( Page.current , Page.current.collections.find( ( { name } ) => name === "cards" ) );
		try {
			const body = Crypt.open( copy.keyOf( key ) , "doc.body" , [ item.uuid , item.revision ] , Crypt.fromBase64( item.sealed.body ) );
			return JSON.parse( new TextDecoder().decode( body ) );
		} catch { return "closed"; }
	} , [ key , item ] );
	expect( await open( before , before ) ).toEqual( { n: 1 } );
	expect( await open( after , after ) ).toEqual( { n: 2 } );
	expect( await open( before , after ) ).toBe( "closed" );
});

test( "the host does not decide how a doc is shown" , async ( { owner } ) => {
	const id = newId();
	const frame = await openTest( owner );
	await create( frame , id , { n: 1 } );
	await owner.evaluate( () => {
		const send = Page.send;
		Page.send = async function ( ...given ) {
			const envelope = await send.apply( this , given );
			for ( const item of envelope.result?.items ?? [] ) item.mode = "host-readable";
			return envelope;
		};
		Docs.copies.clear();
		return Store.forget();
	});
	expect( await frame.evaluate( ( id ) => host.docs.get( "cards" , id ).then( ( { mode } ) => mode ) , id ) ).toBe( "end-to-end" );
	// Names that the host chose are only names.
	const isClean = await owner.evaluate( async () => {
		const collection = { ...Page.current.collections.find( ( { name } ) => name === "cards" ) , id: "__proto__" };
		const lambda = { name: "a/b" , sign: "" , collections: {} };
		const [ copy , sync ] = [ Docs.copy , Docs.sync ];
		const real = Docs.copy( Page.current , Page.current.collections[ 0 ] );
		Object.assign( Docs , { copy: () => real , sync: async () => {} } );
		try { await Docs.permit( Page.current , lambda , [ { collection , change: true , create: true , ids: null , takes: () => true } ] , Transport.newId() ); } finally { Object.assign( Docs , { copy , sync } ); }
		return !( "create" in {} ) && !( "change" in {} );
	});
	expect( isClean ).toBe( true );
});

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
	});
});

test( "a host cannot call a collection readable by itself" , async ( { owner } ) => {
	const frame = await openTest( owner );
	const calls = await callsOf( owner );
	// A browser at another app's address has the key that signs, but not the one of this collection.
	const signed = ( number , isHere ) => owner.evaluate( async ( [ number , isHere ] ) => {
		const page = Page.current;
		const { id } = page.collections.find( ( { name } ) => name === "cards" );
		const { newest , all } = await Keys.of( page.me.id );
		const signature = await Crypt.sign( all.get( newest ).signer , "collection.mode" , [ page.instance.id , id , number , 1 ] );
		return { number , mode: "host-readable" , key_number: newest , signature: Crypt.base64( signature ) , proof: new Copy( isHere ? id : Transport.newId() , page.instance.id , page.me.id ).proofOf( all.get( newest ) , signature ) };
	} , [ number , isHere ] );
	// No browser gives a mode the number 0, which stands for one that was never seen.
	const lies = [ await signed( 1 , false ) , await signed( 0 , true ) ];
	for ( const mode of [ null , { number: 1 , mode: "host-readable" , key_number: 1 , signature: "A".repeat( 86 ) } , ...lies ] ) {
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
});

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
		// A press that was meant for the page does nothing.
		await page.evaluate( () => { Ask.rest( true ); document.getElementById( "ask-yes" ).click(); } );
		await expect( page.locator( "#ask" ) ).toBeVisible();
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
		});

		// After new keys, a browser that knew the mode signs it again by itself. One that did
		// not asks, because a removed device can have made it.
		await page.evaluate( () => Promise.all( [ ...Docs.copies.values() ].map( ( copy ) => copy.saving ) ) );
		await page.goto( `${host.address}/` );
		await isOpen( page );
		await page.evaluate( () => Owner.renew( () => false , [] , true ) );
		await host.client.Owner.catchUp();
		await another( browser , async ( other ) => {
			await signIn( other , await host.link() );
			frame = await openTest( other , host.address );
			const answer = add( "d" );
			await other.locator( "#ask-no" ).click();
			expect( await answer ).toBe( "mode_not_allowed" );
			expect( await list( frame ) ).toBe( 4 );
		});
		frame = await openTest( page , host.address );
		expect( await add( "e" ) ).toBe( "fine" );
		await expect( page.locator( "#ask" ) ).toBeHidden();
		expect( await page.evaluate( () => {
			const { mode } = Page.current.collections.find( ( { name } ) => name === "cards" );
			return [ mode.number , mode.key_number ];
		})).toEqual( [ 2 , 2 ] );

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
		});
	} finally {
		await host.stop();
	}
});
