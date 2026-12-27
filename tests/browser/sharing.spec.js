// Docs under a list, with several people in browsers of their own, and hosts that lie about it.
import { another , expect , frameOf , invite , isOpen , join , test } from "./fixtures.js";

// Each file has a host of its own, because these leave people, docs and settings behind.
test.use( { isAlone: "lists" } );

const save = ( frame , id , title ) => frame.evaluate( ( [ id , title ] ) => host.docs.set( "cards" , id , { title } , { create: true } ).then( () => "" , ( { code } ) => code ) , [ id , title ] );
const read = ( frame , id ) => frame.evaluate( ( id ) => host.docs.get( "cards" , id ).then( ( doc ) => doc?.data.title ?? null , ( { code } ) => code ) , id );
const listed = ( frame ) => frame.evaluate( () => host.docs.list( "cards" ).then( ( docs ) => docs.map( ( { id } ) => id ).sort() , ( { code } ) => code ) );
const me = ( page ) => page.evaluate( () => Page.current.me.id );

async function openApp( page , host ) {
	await page.goto( `${host.address}/test` );
	return frameOf( page );
}

// change makes the next version of a list, or the first one, from what is said of each member.
const change = ( page , id , kind , members ) => page.evaluate( async ( [ id , kind , members ] ) => {
	const current = Page.current;
	const copy = Docs.copy( current , Docs.collection( current , { collection: "cards" } ) );
	await copy.open();
	if ( copy.lists.lists.has( id ) === false ) await copy.lists.load( copy.ask , [ { id , number: 0 } ] );
	const groups = members.filter( ( { group } ) => group ).map( ( { group } ) => ( { id: group , number: 1 } ) );
	await copy.lists.load( copy.ask , groups );
	const { number , secret } = await copy.lists.save( copy.ask , { id , kind , ...kind === "group" && { name: "Friends" } } , () => members );
	return [ number , secret.number ];
} , [ id , kind , members ] );

// put takes a doc to a list, as it is.
const put = ( page , doc , list ) => page.evaluate( async ( [ doc , list ] ) => {
	const collection = Docs.collection( Page.current , { collection: "cards" } );
	const copy = Docs.copy( Page.current , collection );
	await Docs.sync( Page.current , collection );
	await copy.lists.load( copy.ask , [ { id: list , number: 1 } ] );
	const known = copy.find( doc );
	const data = copy.dataOf( known );
	const act = { action_id: Transport.newId() };
	const { item , note } = await copy.seal( known.item , doc , data , false , act , Docs.about( collection , [] , data ) , list );
	const { results: [ done ] } = await Docs.ask( Page.current , "docs.batch" , { changes: [ Docs.entryOf( collection , item , note ) ] } , act );
	copy.learn( item , done );
} , [ doc , list ] );

const [ L , G ] = [ "11111111-1111-4111-8111-111111111111" , "22222222-2222-4222-8222-222222222222" ];

test( "a doc is shared, changed by two, and closed again" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , "Alex" );
		await isOpen( page );
		// The owner's browser finds out that the keys are theirs.
		await owner.evaluate( () => Letting.vouch() );
		const [ mine , theirs ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		const [ sam , alex ] = [ await me( owner ) , await me( page ) ];
		const states = await owner.evaluate( ( id ) => Trust.of( Page.current.me.id , ( verb , input ) => Docs.ask( Page.current , verb , input ) , [ id ] ).then( ( found ) => found.get( id ).state ) , alex );
		expect( states ).toBe( "vouched" );

		expect( await save( mine , "plan" , "First" ) ).toBe( "" );
		expect( await save( mine , "own" , "Mine" ) ).toBe( "" );
		const manager = { account: sam , can: "change" , manages: true };
		expect( await change( owner , L , "list" , [ manager , { account: alex , can: "read" } ] ) ).toEqual( [ 1 , 1 ] );
		await put( owner , "plan" , L );
		expect( await listed( theirs ) ).toEqual( [ "plan" ] );
		expect( await read( theirs , "plan" ) ).toBe( "First" );
		expect( await read( theirs , "own" ) ).toBe( "not_found" );
		expect( await save( theirs , "plan" , "No" ) ).toBe( "read_only" );

		await change( owner , L , "list" , [ manager , { account: alex , can: "change" } ] );
		expect( await save( theirs , "plan" , "Second" ) ).toBe( "" );
		expect( await read( mine , "plan" ) ).toBe( "Second" );
		expect( await save( mine , "plan" , "Third" ) ).toBe( "" );
		expect( await read( theirs , "plan" ) ).toBe( "Third" );
		expect( await read( await openApp( page , host ) , "plan" ) ).toBe( "Third" );

		// Off the list, it is gone there, and what comes after has another secret.
		expect( await change( owner , L , "list" , [ manager ] ) ).toEqual( [ 3 , 2 ] );
		expect( await save( mine , "plan" , "Fourth" ) ).toBe( "" );
		const again = await openApp( page , host );
		expect( await listed( again ) ).toEqual( [] );
		expect( await read( again , "plan" ) ).toBe( "not_found" );
		expect( await read( await openApp( owner , host ) , "plan" ) ).toBe( "Fourth" );
	});
});

test( "a group opens everything under it for whoever comes later" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , "Kim" );
		await isOpen( page );
		await owner.evaluate( () => Letting.vouch() );
		const [ mine , theirs ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		const [ sam , kim ] = [ await me( owner ) , await me( page ) ];
		const manager = { account: sam , can: "change" , manages: true };
		await change( owner , G , "group" , [ manager ] );
		await change( owner , "33333333-3333-4333-8333-333333333333" , "list" , [ manager , { group: G , can: "change" } ] );
		for ( const id of [ "one" , "two" ] ) await save( mine , id , id );
		await put( owner , "one" , G );
		await put( owner , "two" , "33333333-3333-4333-8333-333333333333" );
		expect( await listed( theirs ) ).toEqual( [] );
		await change( owner , G , "group" , [ manager , { account: kim , can: "change" } ] );
		expect( await listed( theirs ) ).toEqual( [ "one" , "two" ] );
		expect( await read( theirs , "two" ) ).toBe( "two" );
		expect( await save( theirs , "two" , "From Kim" ) ).toBe( "" );
		expect( await read( mine , "two" ) ).toBe( "From Kim" );

		// A lambda that Kim calls signs with Kim's permit, and a file of Kim's opens for both.
		const revision = await theirs.evaluate( async () => {
			const requests = [ { verb: "docs.set" , input: { collection: "cards" , id: "two" , fields: { title: "Lambda" } } } ];
			const { answers } = await host.call( "lambdas/docs" , { requests } , { docs: [ { collection: "cards" , ids: [ "two" ] , change: true } ] } );
			return answers[ 0 ].result?.revision ?? answers[ 0 ].error;
		});
		expect( revision ).toBe( 4 );
		expect( await read( mine , "two" ) ).toBe( "Lambda" );
		expect( await read( theirs , "two" ) ).toBe( "Lambda" );
		await theirs.evaluate( () => host.files.put( "cards" , "two" , new File( [ "for both" ] , "note.txt" , { type: "text/plain" } ) ) );
		const text = await mine.evaluate( async () => {
			const [ file ] = await host.files.list( "cards" , "two" );
			return [ file.name , await ( await host.files.get( file.id ) ).blob.text() ];
		});
		expect( text ).toEqual( [ "note.txt" , "for both" ] );
		expect( await save( mine , "two" , "Last" ) ).toBe( "" );
		expect( await read( theirs , "two" ) ).toBe( "Last" );
	});
});

test( "who can only add cannot do more without being noticed" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , "Robin" );
		await isOpen( page );
		await owner.evaluate( () => Letting.vouch() );
		const [ mine , theirs ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		const [ sam , robin ] = [ await me( owner ) , await me( page ) ];
		const id = "66666666-6666-4666-8666-666666666666";
		await mine.evaluate( () => host.docs.set( "cards" , "log" , { title: "Log" , lines: [ "one" ] } , { create: true } ) );
		await save( mine , "beside" , "Beside" );
		await change( owner , id , "list" , [ { account: sam , can: "change" , manages: true } , { account: robin , can: "add" } ] );
		await put( owner , "log" , id );
		const write = ( frame , lines ) => frame.evaluate( ( lines ) => host.docs.set( "cards" , "log" , { lines } ).then( () => "" , ( { code } ) => code ) , lines );
		const lines = ( frame ) => frame.evaluate( () => host.docs.get( "cards" , "log" ).then( ( doc ) => doc.data.lines , ( { code } ) => code ) );
		expect( await write( theirs , [ "one" , "two" ] ) ).toBe( "" );
		expect( await lines( mine ) ).toEqual( [ "one" , "two" ] );
		expect( await write( theirs , [ "two" ] ) ).toBe( "add_only" );
		expect( await save( theirs , "log" , "Renamed" ) ).toBe( "add_only" );
		const end = ( frame , at ) => frame.evaluate( ( at ) => host.docs.set( "cards" , "log" , {} , { delete_at: at } ).then( () => "" , ( { code } ) => code ) , at );
		expect( await end( theirs , "2999-01-01T00:00:00Z" ) ).toBe( "add_only" );
		// A changed shell does it anyway.
		await page.evaluate( () => { Copy.isAdded = () => true; } );
		expect( await write( theirs , [ "mine" ] ) ).toBe( "" );
		expect( await lines( mine ) ).toEqual( [ "one" , "two" ] );
		expect( await write( theirs , [ "mine" , "more" ] ) ).toBe( "" );
		const again = await openApp( owner , host );
		expect( await lines( again ) ).toEqual( [ "one" , "two" ] );
		expect( ( await listed( again ) ).includes( "beside" ) ).toBe( true );
		// The next change goes on from what counts, and everybody has that.
		expect( await write( again , [ "one" , "two" , "three" ] ) ).toBe( "" );
		expect( await lines( theirs ) ).toEqual( [ "one" , "two" , "three" ] );
	});
});

test( "a host that lies about a list is noticed" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	const manager = { account: await me( owner ) , can: "change" , manages: true };
	const id = "44444444-4444-4444-8444-444444444444";
	await save( frame , "doc" , "Text" );
	await change( owner , id , "list" , [ manager ] );
	await put( owner , "doc" , id );
	await change( owner , id , "list" , [ manager ] );
	for ( const about of [ "another member" , "an older version" , "another secret" , "somebody else's signature" , "another list" ] ) {
		const got = await owner.evaluate( async ( [ id , about ] ) => {
			const lies = {
				"another member": ( [ item ] ) => { item.versions[ 1 ].text = item.versions[ 1 ].text.replace( `"members":[` , `"members":[{"account":"99999999-9999-4999-8999-999999999999","can":"read"},` ); },
				"an older version": ( [ item ] ) => { item.versions.pop(); },
				"another secret": ( [ item ] ) => { item.keys[ 0 ].key = ( item.keys[ 0 ].key[ 0 ] === "A" ? "B" : "A" ) + item.keys[ 0 ].key.slice( 1 ); },
				"somebody else's signature": ( [ item ] ) => { item.versions[ 1 ].signature = item.versions[ 0 ].signature; },
				"another list": ( [ item ] ) => { item.id = "55555555-5555-4555-8555-555555555555"; },
			};
			const collection = Docs.collection( Page.current , { collection: "cards" } );
			const copy = Docs.copy( Page.current , collection );
			await copy.open();
			const lists = new SharedLists( copy.account );
			lists.keys = copy.keys;
			// What this browser remembers may not be written yet.
			await Store.keep( "lists" , id , { number: 2 , hash: copy.lists.lists.get( id ).versions[ 1 ].hash } );
			const ask = async ( verb , input ) => {
				const answer = await copy.ask( verb , input );
				if ( verb === "lists.read" ) lies[ about ]( answer.items );
				return answer;
			};
			try {
				await lists.load( ask , [ { id , number: 1 } ] );
				lists.secret( id , 1 );
				return "opened";
			} catch ( error ) {
				return error.code ?? error.constructor.name;
			}
		} , [ id , about ] );
		expect( got , about ).not.toBe( "opened" );
	}

	// The list of a doc is in what was signed, so the host cannot put it under another one.
	const other = "77777777-7777-4777-8777-777777777777";
	await change( owner , other , "list" , [ manager ] );
	const moved = await owner.evaluate( async ( other ) => {
		const collection = Docs.collection( Page.current , { collection: "cards" } );
		const { ask } = Docs;
		Docs.ask = async function( ...values ) {
			const answer = await ask.apply( this , values );
			for ( const item of answer.items ?? [] ) if ( item.list ) Object.assign( item , { revision: item.revision + 1 , list: { ...item.list , id: other , number: 1 , secret: 1 } } );
			return answer;
		};
		try {
			await Docs.fetch( Page.current , collection , [ "doc" ] );
			return "taken";
		} catch ( error ) {
			return error.code;
		} finally {
			Docs.ask = ask;
		}
	} , other );
	expect( moved ).toBe( "bad_doc" );
});
