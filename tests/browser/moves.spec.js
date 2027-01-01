// Somebody moves to another instance with docs that only their browsers can open. Their own browser
// carries them, and there they open as before, with their old copies and what is in the trash.
import { expect , frameOf , isOpen , test } from "./fixtures.js";
import { make , openApp , read , run , settle , together } from "./share.js";
import { comeBack , goAway , isSent } from "./waiting.js";

test.use( { isAlone: "moves" } );
test.setTimeout( 60_000 );

const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );

// second makes another instance with the same app and collections, and gives its ID.
const second = ( owner , name ) => owner.evaluate( async ( name ) => {
	const { items } = await Transport.send( "accounts.list" );
	const { items: apps } = await Transport.send( "apps.all" );
	const { items: collections } = await Transport.send( "collections.all" );
	const from = items[ 0 ].instance.id;
	const { instance } = await Transport.send( "instances.make" , { name , from , apps: apps.filter( ( one ) => one.slug === "test" ).map( ( { id } ) => id ) , collections: collections.filter( ( one ) => one.instance.id === from ).map( ( { name } ) => name ) } );
	return instance.id;
} , name );

const placeOf = ( owner , name ) => owner.evaluate( async ( name ) => ( await Transport.send( "everyone.list" , { search: name } ) ).items[ 0 ].places[ 0 ].account , name );

// begin has the owner move somebody, as the page for that does.
const begin = ( owner , account , to ) => owner.evaluate( async ( [ account , to ] ) => {
	await Owner.open();
	const wanted = { account , to , role: "user" };
	const plan = await Transport.send( "carry.plan" , wanted );
	await Carrying.start( wanted , plan );
	return plan;
} , [ account , to ] );

const left = ( owner ) => owner.evaluate( async () => ( await Transport.send( "carry.list" ) ).items );

test( "the browser of whoever moves carries their end-to-end docs" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Robin" , async ( { page } ) => {
		await settle( owner , "cards" , "new_docs: {encryption: end-to-end}\njoin_saves: 0s" );
		const frame = await openApp( page , host );
		for ( const id of [ "one" , "two" , "gone" ] ) await make( frame , id );
		for ( const title of [ "Second" , "Third" ] ) await set( frame , "one" , title );
		await run( frame , () => host.docs.delete( "cards" , "gone" ).then( () => "" ) );
		const [ there , old ] = [ await second( owner , "Elsewhere" ) , await placeOf( owner , "Robin" ) ];
		const plan = await begin( owner , old , there );
		expect( plan.docs.map( ( { collection , browser } ) => [ collection , browser ] ) ).toEqual( [ [ "cards" , 3 ] ] );
		await expect.poll( async () => ( await left( owner ) )[ 0 ]?.state ).toBe( "waiting" );
		// They go on with their work meanwhile.
		expect( await set( frame , "two" , "Meanwhile" ) ).toBe( "" );
		await page.evaluate( () => Carrying.keepUp( Page.current ) );
		await expect.poll( () => left( owner ) ).toEqual( [] );
		const now = await placeOf( owner , "Robin" );
		expect( now ).toBe( plan.into );

		await page.goto( host.address );
		await isOpen( page );
		await page.evaluate( ( account ) => { Switch.open( account , "/test" ); } , now );
		await page.waitForFunction( ( account ) => Page.current?.me.id === account , now );
		const mine = await frameOf( page );
		expect( await read( mine , "one" ) ).toBe( "Third" );
		expect( await read( mine , "two" ) ).toBe( "Meanwhile" );
		expect( await run( mine , () => host.docs.list( "cards" ).then( ( docs ) => docs.map( ( { id } ) => id ).sort() ) ) ).toEqual( [ "one" , "two" ] );
		const copies = await page.evaluate( async () => {
			const { result , error } = await Docs.answer( Page.current , { verb: "docs.copies" , input: { collection: "cards" , id: "one" } } );
			return error?.code ?? result.items.map( ( { data } ) => data.title );
		});
		expect( copies ).toEqual( [ "Second" , "one" ] );
		expect( await run( mine , () => host.docs.restore( "cards" , "gone" ).then( () => "" ) ) ).toBe( "" );
		expect( await read( mine , "gone" ) ).toBe( "gone" );
		expect( await set( mine , "one" , "Fourth" ) ).toBe( "" );
		expect( await read( mine , "one" ) ).toBe( "Fourth" );
	});
});

test( "whoever is in both instances has all of it in one account" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Sky" , async ( { page } ) => {
		await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
		const openAs = async ( account ) => {
			await page.goto( host.address );
			await isOpen( page );
			await page.evaluate( ( account ) => { Switch.open( account , "/test" ); } , account );
			await page.waitForFunction( ( account ) => Page.current?.me.id === account , account );
			return frameOf( page );
		};
		const listed = ( frame ) => run( frame , () => host.docs.list( "cards" ).then( ( docs ) => docs.map( ( { id } ) => id ).sort() ) );
		const first = await openApp( page , host );
		for ( const id of [ "same" , "mine" ] ) await make( first , id );
		const [ there , old ] = [ await second( owner , "Both" ) , await placeOf( owner , "Sky" ) ];
		const own = await owner.evaluate( ( [ account , instance ] ) => Transport.send( "everyone.add" , { account , instance , role: "user" } ).then( ( { id } ) => id ) , [ old , there ] );
		const other = await openAs( own );
		await make( other , "same" );
		const plan = await begin( owner , old , there );
		expect( [ plan.into , plan.is_new ] ).toEqual( [ own , false ] );
		await expect.poll( async () => ( await left( owner ) )[ 0 ]?.state ).toBe( "waiting" );
		expect( await listed( other ) ).toEqual( [ "same" ] );
		await page.evaluate( () => Carrying.keepUp( Page.current ) );
		await expect.poll( () => left( owner ) ).toEqual( [] );
		// The tab that is open there hears of them. The one that was there keeps its ID.
		await expect.poll( async () => ( await listed( other ) ).length ).toBe( 3 );
		const ids = await listed( other );
		expect( ids.filter( ( id ) => [ "same" , "mine" ].includes( id ) ) ).toEqual( [ "mine" , "same" ] );
		const moved = ids.find( ( id ) => ![ "same" , "mine" ].includes( id ) );
		expect( await read( other , moved ) ).toBe( "same" );
		expect( await set( other , moved , "Changed" ) ).toBe( "" );
		expect( await read( other , moved ) ).toBe( "Changed" );
	});
});

test( "an open tab and a change that waits follow to the new place" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host , isReadable: true } , "Uli" , async ( { page , theirs } ) => {
		for ( const id of [ "one" , "two" ] ) await make( theirs , id );
		expect( await read( theirs , "one" ) ).toBe( "one" );
		const [ there , old ] = [ await second( owner , "Far" ) , await placeOf( owner , "Uli" ) ];
		await goAway( page );
		expect( await set( theirs , "one" , "While away" ) ).toBe( "" );
		const plan = await begin( owner , old , there );
		await expect.poll( () => left( owner ) ).toEqual( [] );
		await comeBack( page );
		await page.waitForFunction( ( account ) => Page.current?.me.id === account , plan.into );
		// Whether the host can read what is saved there is for them to say, once for each place.
		await page.locator( "#ask-yes" ).click();
		await isSent( page );
		const mine = await frameOf( page );
		await expect.poll( () => read( mine , "one" ) ).toBe( "While away" );
		expect( await read( mine , "two" ) ).toBe( "two" );
		// The address of the old place leads to the new one, for them alone.
		const short = await owner.evaluate( async ( id ) => ( await Transport.send( "instances.all" ) ).items.find( ( one ) => one.id !== id && one.short_name ).short_name , there );
		await page.goto( `${host.address}/test/~${short}` );
		await page.waitForFunction( ( account ) => Page.current?.me.id === account , plan.into );
	});
});

test( "the owner moves somebody from their page, and goes on without what nobody carries" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Vic" , async ( { page , theirs } ) => {
		await make( theirs , "sealed" );
		const old = await placeOf( owner , "Vic" );
		const there = await second( owner , "Further" );
		// Their browser is not there.
		await page.goto( "about:blank" );
		const openPerson = async () => {
			await owner.goto( `${host.address}/_host/people` );
			await isOpen( owner );
			await owner.evaluate( ( account ) => Manage.enter( () => Person.show( account ) ) , old );
		};
		const form = () => owner.locator( ".card" , { has: owner.getByRole( "heading" , { name: "Move to another instance" } ) } );
		const pressTwice = async ( name ) => {
			const button = owner.locator( "main" ).getByRole( "button" , { name } );
			const place = await button.elementHandle();
			await place.click();
			await place.click();
		};
		const start = async () => {
			await openPerson();
			await form().getByLabel( "Instance" ).selectOption( there );
			await form().getByRole( "button" , { name: "See what will happen" } ).click();
			await expect( owner.locator( "main" ) ).toContainText( "1 docs are end-to-end" );
			await owner.getByRole( "button" , { name: "Move them" } ).click();
			await expect.poll( async () => ( await left( owner ) )[ 0 ]?.state ).toBe( "waiting" );
		};
		await start();
		await openPerson();
		await expect( owner.locator( "main" ) ).toContainText( "1 docs wait for a browser of Vic" );
		await pressTwice( "Stop it" );
		await expect.poll( () => left( owner ) ).toEqual( [] );
		expect( await placeOf( owner , "Vic" ) ).toBe( old );

		await start();
		await owner.goto( `${host.address}/_host/people` );
		await pressTwice( "Go on without them" );
		await expect.poll( () => left( owner ) ).toEqual( [] );
		expect( await placeOf( owner , "Vic" ) ).not.toBe( old );
		// The doc waits for the owner to say who gets it, like those of somebody who was removed.
		const behind = await owner.evaluate( async () => {
			const { items } = await Transport.send( "members.places" );
			const all = await Promise.all( items.map( ( { id } ) => Transport.send( "members.left" , { instance: id } ) ) );
			return all.flatMap( ( { items } ) => items ).map( ( { name , docs , sealed } ) => [ name , docs + sealed ] );
		});
		expect( behind ).toEqual( [ [ "Vic" , 1 ] ] );
	});
});
