// Keys for scripts that open end-to-end docs: what a browser signs and seals for them, what it takes
// from them, and how it ends.
import { expect , test } from "./fixtures.js";
import { answering , listed , make , openApp , read , run , share , together } from "./share.js";

// Its people and keys are not those of the other files.
test.use( { isAlone: "granting" } );

// ask is a script: it has the address and the key, and no cookie.
async function ask( host , key , verb , input = {} ) {
	const answer = await fetch( `${host.address}/_host/api` , {
		method: "POST",
		headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` },
		body: JSON.stringify( { verb , input } ),
	});
	const { result , error } = await answer.json();
	return error?.code ?? result;
}
const cards = ( more ) => ( { collection: "cards" , ...more } );
const title = async ( host , key , id ) => {
	const found = await ask( host , key , "docs.get" , cards( { id } ) );
	return found.data?.title ?? found.code ?? found;
};
const retitle = ( host , key , id , text ) => ask( host , key , "docs.set" , cards( { id , fields: { title: text } } ) );

// keyFor makes a key on the screen, with these ticks.
async function keyFor( page , host , name , can ) {
	await page.goto( `${host.address}/_host/keys` );
	const body = page.locator( "#manage-body" );
	const button = body.getByRole( "button" , { name: "Make a key" , exact: true } );
	await button.click();
	await body.getByLabel( "Name" , { exact: true } ).fill( name );
	if ( can ) {
		await body.getByLabel( "What it can open" ).selectOption( "ticked" );
		await body.getByLabel( "cards" , { exact: true } ).selectOption( can );
	}
	await button.click();
	const field = body.getByLabel( "Key" , { exact: true } );
	await field.waitFor();
	await expect( body ).not.toContainText( "This browser cannot open your docs yet" );
	return field.inputValue();
}

async function stop( page , host , name ) {
	await page.goto( `${host.address}/_host/keys` );
	const row = page.locator( "#manage-body .shell-row" , { hasText: name } );
	await row.getByRole( "button" , { name: "Stop it" , exact: true } ).click();
	await row.getByRole( "button" , { name: "Press again" } ).click();
	await expect( page.locator( "#manage-said" ) ).toContainText( "The key is stopped." );
}

// rights gives what the host has of the rights of the account of a page.
const rights = ( page ) => page.evaluate( async () => {
	const { list , rights , ended , docs } = await Docs.ask( Page.current , "rights.read" , {} );
	return { number: list ? JSON.parse( list.text ).number : 0 , rights: rights.length , wanted: rights.flatMap( ( { wanted } ) => wanted ).length , ended: ended.length , docs: docs.length };
});
const signedBy = ( page , id ) => page.evaluate( async ( id ) => {
	const collection = Docs.collection( Page.current , { collection: "cards" } );
	await Docs.sync( Page.current , collection );
	const { sealed , revision } = Docs.copy( Page.current , collection ).find( id ).item;
	return { byKey: Boolean( sealed.right ) , revision };
} , id );
// keepUp does it at once, after what the page does by itself.
const keepUp = ( page ) => page.evaluate( () => Granting.keepUp( Page.current , {} ) );

test( "a script opens and changes what was ticked" , async ( { owner , host } ) => {
	let frame = await openApp( owner , host );
	await make( frame , "one" );
	const key = await keyFor( owner , host , "Writer" , "write" );
	const reader = await keyFor( owner , host , "Reader" , "read" );

	expect( await title( host , key , "one" ) ).toBe( "one" );
	expect( await title( host , reader , "one" ) ).toBe( "one" );
	expect( await ask( host , key , "docs.list" , { collection: "reports" } ) ).toBe( "not_listed" );
	expect( await retitle( host , reader , "one" , "no" ) ).toBe( "not_allowed" );
	expect( ( await retitle( host , key , "one" , "by a script" ) ).id ).toBe( "one" );
	expect( ( await ask( host , key , "docs.create" , cards( { id: "two" , data: { title: "new" } } ) ) ).id ).toBe( "two" );
	expect( ( await ask( host , reader , "docs.query" , cards() ) ).items.map( ( { data } ) => data.title ).sort() ).toEqual( [ "by a script" , "new" ] );

	// The browser takes both, and what it changes the script reads.
	frame = await openApp( owner , host );
	expect( [ await read( frame , "one" ) , await read( frame , "two" ) ] ).toEqual( [ "by a script" , "new" ] );
	expect( await signedBy( owner , "one" ) ).toEqual( { byKey: true , revision: 2 } );
	await run( frame , () => host.docs.set( "cards" , "two" , { title: "by a page" } ) );
	expect( await title( host , key , "two" ) ).toBe( "by a page" );
	// No page is open meanwhile, which would see this state.
	await owner.goto( "about:blank" );
	expect( ( await retitle( host , key , "two" , "again" ) ).id ).toBe( "two" );
	expect( await ask( host , key , "docs.delete" , cards( { id: "two" } ) ) ).not.toBe( "end_to_end" );
	frame = await openApp( owner , host );
	expect( await listed( frame ) ).toEqual( [ "one" ] );

	// Once it is stopped, the browser signs again what the key changed last, and then its list has
	// nothing of the key any more.
	await stop( owner , host , "Writer" );
	expect( await title( host , key , "one" ) ).toBe( "key_ended" );
	frame = await openApp( owner , host );
	expect( await signedBy( owner , "one" ) ).toEqual( { byKey: false , revision: 3 } );
	expect( await read( frame , "one" ) ).toBe( "by a script" );
	expect( await title( host , reader , "one" ) ).toBe( "by a script" );
	// What the stopped key deleted comes back as it left it, once the person says yes: this browser did
	// not see that state while the key counted.
	expect( await listed( frame ) ).toEqual( [ "one" ] );
	await answering( owner , "yes" , () => run( frame , () => host.docs.restore( "cards" , "two" ) ) );
	expect( await read( frame , "two" ) ).toBe( "again" );
});

test( "a key that was stopped while no browser could sign" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const key = await keyFor( owner , host , "Cut off" );
	await ask( host , key , "docs.create" , cards( { id: "cut" , data: { title: "cut" } } ) );
	await owner.evaluate( async ( id ) => Transport.send( "api_keys.stop" , { id } ) , key.split( "." )[ 1 ] );
	// Another tab and one that breaks off in the middle change nothing about it.
	await owner.goto( `${host.address}/test` );
	await owner.waitForFunction( () => Page.current );
	await owner.evaluate( () => { Granting.tidy = () => Promise.reject( new Error( "cut off" ) ); } );
	await expect( keepUp( owner ) ).rejects.toThrow( "cut off" );
	const between = await rights( owner );
	expect( between.ended ).toBeGreaterThan( 0 );
	expect( between.docs ).toBe( 0 );
	const frame = await openApp( owner , host );
	await keepUp( owner );
	const after = await rights( owner );
	expect( after.number ).toBe( between.number + 1 );
	expect( await read( frame , "cut" ) ).toBe( "cut" );
	expect( ( await signedBy( owner , "cut" ) ).byKey ).toBe( false );
});

test( "a key opens what is shared with its account, until who manages it says no" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , theirs , other } ) => {
		await make( mine , "both" );
		await answering( owner , "yes" , () => share( mine , "both" , [ { account: other , can: "change" } ] ) );
		expect( await read( theirs , "both" ) ).toBe( "both" );
		const key = await keyFor( page , host , "Of Alex" , "write" );
		expect( await title( host , key , "both" ) ).toBe( "both" );
		expect( ( await retitle( host , key , "both" , "by the script of Alex" ) ).id ).toBe( "both" );
		// Somebody else checks it against what Alex signed.
		expect( await read( mine , "both" ) ).toBe( "by the script of Alex" );
		await run( mine , () => host.docs.set( "cards" , "both" , { title: "back" } ) );
		expect( await title( host , key , "both" ) ).toBe( "back" );

		const list = await owner.evaluate( async () => {
			await Docs.sync( Page.current , Docs.collection( Page.current , { collection: "cards" } ) );
			return Docs.copy( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ).find( "both" ).item.list.id;
		});
		const allow = ( who , allowed ) => who.evaluate( ( [ id , allowed ] ) => Sharing.allowKeys( Page.current , id , allowed ).then( () => "" , ( { code } ) => code ) , [ list , allowed ] );
		await openApp( page , host );
		expect( await allow( page , false ) ).toBe( "not_allowed" );
		expect( await owner.evaluate( async ( id ) => ( await Sharing.open( Page.current ) ).lists.load( ( await Sharing.open( Page.current ) ).ask , [ { id } ] , true ).then( () => Shared.accounts.get( Page.current.me.id ).lists.get( id ).said.opened_by_keys.length ) , list ) ).toBe( 1 );
		expect( await allow( owner , false ) ).toBe( "" );
		expect( await title( host , key , "both" ) ).toBe( "no_key" );
		await keepUp( page );
		expect( await title( host , key , "both" ) ).toBe( "no_key" );
		expect( await allow( owner , true ) ).toBe( "" );
		await keepUp( page );
		expect( await title( host , key , "both" ) ).toBe( "back" );
	});
});

test( "a browser refuses what an account did not sign" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const key = await keyFor( owner , host , "Honest" , "write" );
	await ask( host , key , "docs.create" , cards( { id: "sure" , data: { title: "sure" } } ) );
	await openApp( owner , host );
	const found = await owner.evaluate( async () => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Docs.sync( page , collection );
		const copy = Docs.copy( page , collection );
		const { item } = copy.find( "sure" );
		const id = item.sealed.right;
		const { rights , rights_lists: lists } = await Docs.ask( page , "docs.changes" , { collection: "cards" , after: "" } );
		const signer = copy.keys.all.get( copy.keys.newest ).signer;
		const signAs = async ( key , label , text , key_number = copy.keys.newest ) => ( { text , key_number , signature: Crypt.base64( await Crypt.sign( key , label , [ text ] ) ) } );
		const stranger = await Crypt.signer( Crypt.random( 32 ) );
		const takes = ( given , more = item , isOld = false ) => copy.isSigned( more , copy.proofsOf( given ) , isOld );
		const right = JSON.parse( rights[ id ].text );
		const list = JSON.parse( lists[ page.me.id ].text );
		const rightWith = ( more ) => JSON.stringify( { ...right , ...more } );
		const said = { usual: await takes( { rights , rights_lists: lists } ) };
		said.nothing = await takes( {} );
		// The list is the one that the browser has seen.
		said.noList = await takes( { rights } );
		const wider = rightWith( { collections: "all" } );
		said.wider = await takes( { rights: { [ id ]: { ...rights[ id ] , text: wider } } , rights_lists: lists } );
		said.byStranger = await takes( { rights: { [ id ]: await signAs( stranger.key , "account.right" , wider ) } , rights_lists: lists } );
		// Even one that the account signed counts only in its list.
		said.notInList = await takes( { rights: { [ id ]: await signAs( signer , "account.right" , wider ) } , rights_lists: lists } );
		const swapped = rightWith( { sign: Crypt.base64( stranger.publicKey ) } );
		const forged = { ...item , sealed: { ...item.sealed , signature: Crypt.base64( await Crypt.sign( stranger.key , "doc.change" , copy.fields( item , item.sealed , Crypt.fromBase64( item.sealed.key ) , Crypt.fromBase64( item.sealed.body ) ) ) ) } };
		said.ownKey = await takes( { rights , rights_lists: lists } , forged );
		said.swapped = await takes( { rights: { [ id ]: { ...rights[ id ] , text: swapped } } , rights_lists: lists } , forged );
		// One that may only read, or something else.
		const only = rightWith( { collections: { [ copy.id ]: "read" } } );
		const next = async ( number , all , key = signer ) => signAs( key , "account.rights" , JSON.stringify( { account: page.me.id , number , previous: Crypt.hashText( "x" ) , rights: all } ) );
		const seen = Granting.lists.get( page.me.id );
		const strange = await next( list.number + 5 , {} , stranger.key );
		said.listOfStranger = await takes( { rights , rights_lists: { [ page.me.id ]: strange } } );
		const reading = await next( list.number + 1 , { [ id ]: Crypt.hashText( only ) } );
		said.onlyReads = await takes( { rights: { [ id ]: await signAs( signer , "account.right" , only ) } , rights_lists: { [ page.me.id ]: reading } } );
		const without = await next( list.number + 2 , {} );
		said.stopped = await takes( { rights , rights_lists: { [ page.me.id ]: without } } );
		// The host gives the list from before that again.
		said.older = await takes( { rights , rights_lists: lists } );
		said.oldState = await takes( { rights , rights_lists: lists } , item , true );
		// What is kept is written one after the other.
		await navigator.locks.request( `lambda-lists ${page.me.id}` , () => {} );
		Granting.forget();
		said.olderLater = await takes( { rights , rights_lists: lists } );
		Granting.forget();
		Granting.lists.set( page.me.id , seen );
		await Store.keep( "rights" , page.me.id , seen );
		said.back = await takes( { rights , rights_lists: lists } );
		return said;
	});
	expect( found ).toEqual( { usual: true , nothing: false , noList: true , wider: false , byStranger: false , notInList: false , ownKey: false , swapped: false , listOfStranger: true , onlyReads: false , stopped: false , older: false , oldState: true , olderLater: false , back: true } );
});

test( "keys follow what the owner picked" , async ( { owner , host } ) => {
	const pick = ( key_access ) => owner.evaluate( async ( key_access ) => {
		await Manage.goTo( "/_host/security" );
		const found = await Transport.send( "security.read" );
		const last = ( await Security.all( found ) ).at( -1 );
		await Owner.catchUp();
		await Transport.send( "security.save" , await Picks.write( { host: { level: "balanced" , key_access } , instances: [] , people: [] } , last , Owner.version.list.key_number , Owner.secret ) );
	} , key_access );
	let frame = await openApp( owner , host );
	await make( frame , "picked" );
	const some = await keyFor( owner , host , "Some" , "write" );
	await pick( "all" );
	const all = await keyFor( owner , host , "All" );
	expect( [ await title( host , some , "picked" ) , await title( host , all , "picked" ) ] ).toEqual( [ "picked" , "picked" ] );

	await pick( "none" );
	expect( [ await title( host , some , "picked" ) , await title( host , all , "picked" ) ] ).toEqual( [ "not_listed" , "not_listed" ] );
	await openApp( owner , host );
	await keepUp( owner );
	expect( await rights( owner ) ).toMatchObject( { rights: 0 , ended: 0 } );

	// What was signed is gone with it, so the keys that are there open these docs no more.
	await pick( "chosen" );
	frame = await openApp( owner , host );
	await keepUp( owner );
	expect( await title( host , some , "picked" ) ).toBe( "no_key" );
	expect( await read( frame , "picked" ) ).toBe( "picked" );
	const again = await keyFor( owner , host , "Again" );
	expect( await title( host , again , "picked" ) ).toBe( "picked" );

	// One for everything has what is there now, once that is not picked any more.
	await pick( "all" );
	const every = await keyFor( owner , host , "Every" );
	await pick( "chosen" );
	frame = await openApp( owner , host );
	await keepUp( owner );
	expect( await owner.evaluate( async () => ( await Docs.ask( Page.current , "rights.read" , {} ) ).rights.some( ( { text } ) => JSON.parse( text ).collections === "all" ) ) ).toBe( false );
	expect( await title( host , every , "picked" ) ).toBe( "picked" );
	expect( ( await retitle( host , every , "picked" , "still" ) ).id ).toBe( "picked" );
	expect( await read( frame , "picked" ) ).toBe( "still" );
});

test( "ending a key is cut off at every moment" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const key = await keyFor( owner , host , "Often cut" );
	for ( const id of [ "cut-1" , "cut-2" ] ) await ask( host , key , "docs.create" , cards( { id , data: { title: id } } ) );
	await owner.evaluate( async ( id ) => Transport.send( "api_keys.stop" , { id } ) , key.split( "." )[ 1 ] );
	const frame = await openApp( owner , host );
	const cuts = await owner.evaluate( async () => {
		const page = Page.current;
		const { ask } = Docs;
		for ( let at = 0; ; at++ ) {
			let left = at;
			// Half of them get lost after the host did it.
			Docs.ask = async function( ...values ) {
				if ( left-- > 0 ) return ask.apply( this , values );
				if ( at % 2 ) await ask.apply( this , values );
				throw new HostError( 502 , { code: "cut_off" , message: "" , source: "host" } );
			};
			await Granting.keepUp( page , {} ).catch( () => {} );
			Docs.ask = ask;
			const { ended } = await Docs.ask( page , "rights.read" , {} );
			if ( ended.length === 0 ) return at;
			if ( at > 40 ) return -1;
		}
	});
	expect( cuts ).toBeGreaterThan( 0 );
	for ( const id of [ "cut-1" , "cut-2" ] ) {
		expect( await read( frame , id ) ).toBe( id );
		expect( ( await signedBy( owner , id ) ).byKey ).toBe( false );
	}
});
