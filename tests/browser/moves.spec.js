// Somebody moves to another instance with docs that only their browsers can open. Their own browser
// carries them, and there they open as before, with their old copies and what is in the trash.
import { expect , frameOf , isOpen , test } from "./fixtures.js";
import { begin , left , placeOf , second , set } from "./moving.js";
import { allow , answering , listed , make , openApp , read , run , settle , share , together } from "./share.js";
import { openApp as openPlace } from "./copying.js";
import { comeBack , goAway , isSent } from "./waiting.js";

test.use( { isAlone: "moves" } );
test.setTimeout( 60_000 );

test( "the browser of whoever moves carries their end-to-end docs" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Robin" , async ( { page } ) => {
		await settle( owner , "cards" , "new_docs: {encryption: end-to-end}\njoin_saves: 0s" );
		const frame = await openApp( page , host );
		for ( const id of [ "one" , "two" , "gone" ] ) await make( frame , id );
		for ( const title of [ "Second" , "Third" ] ) await set( frame , "one" , title );
		await run( frame , () => host.docs.delete( "cards" , "gone" ).then( () => "" ) );
		await run( frame , () => host.schedules.save( { name: "nightly" , lambda: "lambdas/echo" , cron: "0 3 * * *" } ).then( () => "" ) );
		const home = await owner.evaluate( () => Page.current?.instance.id ?? Transport.send( "accounts.list" ).then( ( { items } ) => items[ 0 ].instance.id ) );
		const [ there , old ] = [ await second( owner , "Elsewhere" ) , await placeOf( owner , "Robin" ) ];
		const plan = await begin( owner , old , there );
		expect( plan.schedules ).toBe( 1 );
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
		const schedules = ( frame ) => run( frame , () => host.schedules.list().then( ( { items } ) => items.map( ( { name , paused } ) => [ name , paused ] ) ) );
		expect( await schedules( mine ) ).toEqual( [ [ "nightly" , "by_hand" ] ] );

		// It all goes back as well, with what was signed in either place.
		const back = await begin( owner , now , home );
		await expect.poll( async () => {
			await page.evaluate( () => Carrying.keepUp( Page.current ) ).catch( () => {} );
			return left( owner );
		}).toEqual( [] );
		expect( back.into ).not.toBe( old );
		const again = await openPlace( page , host , back.into );
		expect( await listed( again ) ).toEqual( [ "gone" , "one" , "two" ] );
		expect( await read( again , "one" ) ).toBe( "Fourth" );
		expect( await page.evaluate( async () => {
			const { result , error } = await Docs.answer( Page.current , { verb: "docs.copies" , input: { collection: "cards" , id: "one" } } );
			return error?.code ?? result.items.map( ( { data } ) => data.title );
		})).toEqual( [ "Third" , "Second" , "one" ] );
		expect( await schedules( again ) ).toEqual( [ [ "nightly" , "by_hand" ] ] );
		expect( await set( again , "one" , "Fifth" ) ).toBe( "" );
		expect( await read( again , "one" ) ).toBe( "Fifth" );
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
		// Somebody else can have "one" there by now, from another test on the same host.
		for ( const id of [ "open" , "other" ] ) expect( await make( theirs , id ) ).toBe( "" );
		expect( await read( theirs , "open" ) ).toBe( "open" );
		const [ there , old ] = [ await second( owner , "Far" ) , await placeOf( owner , "Uli" ) ];
		await goAway( page );
		expect( await set( theirs , "open" , "While away" ) ).toBe( "" );
		const plan = await begin( owner , old , there );
		await expect.poll( () => left( owner ) ).toEqual( [] );
		await comeBack( page );
		await page.waitForFunction( ( account ) => Page.current?.me.id === account , plan.into );
		// Whether the host can read what is saved there is for them to say, once for each place.
		await page.locator( "#ask-yes" ).click();
		await isSent( page );
		const mine = await frameOf( page );
		await expect.poll( () => read( mine , "open" ) ).toBe( "While away" );
		expect( await read( mine , "other" ) ).toBe( "other" );
		// The address of the old place leads to the new one, for them alone.
		await page.goto( `${host.address}/test/~home` );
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
			// The screen goes back by itself.
			await expect( owner.locator( "main" ) ).toContainText( "On the move" );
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

for ( const isReadable of [ false , true ] ) test( `what somebody shares of ${isReadable ? "host-readable" : "end-to-end"} docs stays, goes along, or stays with a copy for them` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host , isReadable } , `Tess${isReadable}` , async ( { page , mine , theirs , sam } ) => {
		await settle( owner , "cards" , `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}\njoin_saves: 0s` );
		const shared = [ "copied" , "goes" , "stays" ].map( ( id ) => `${id}-${isReadable}` );
		const [ copied , goes , stays ] = shared;
		if ( isReadable ) await allow( owner );
		for ( const id of shared ) {
			expect( await make( theirs , id ) ).toBe( "" );
			const done = share( theirs , id , [ { account: sam , can: "change" } ] );
			// They are asked about somebody new only once.
			await Promise.race( [ done , page.locator( "#ask-yes" ).click().catch( () => {} ) ] );
			expect( await done ).toEqual( [ "Sam change" , `Tess${isReadable} change` ] );
		}
		// Sam still has what the other test left there.
		const seen = async () => ( await listed( mine ) ).filter( ( id ) => id.endsWith( `-${isReadable}` ) );
		await expect.poll( seen ).toEqual( shared );
		expect( await set( mine , goes , "Sam was here" ) ).toBe( "" );
		const [ there , old ] = [ await second( owner , `Picked ${isReadable}` ) , await placeOf( owner , `Tess${isReadable}` ) ];
		const plan = await begin( owner , old , there , { [ copied ]: "copy" , [ isReadable ? "Sam was here" : goes ]: "go" } );
		expect( plan.shared.map( ( { names , what } ) => [ ...names , what ] ).sort() ).toEqual( [ [ copied , "copy" ] , [ isReadable ? "Sam was here" : goes , "go" ] , [ stays , "stay" ] ].sort() );
		await expect.poll( async () => {
			await page.evaluate( () => Sharing.keepUp( Page.current ) ).catch( () => {} );
			return left( owner );
		} , { timeout: 20_000 } ).toEqual( [] );
		await comeBack( page );
		await page.waitForFunction( ( account ) => Page.current?.me.id === account , plan.into );
		const now = await frameOf( page );
		const ids = await listed( now );
		expect( ids ).toHaveLength( 2 );
		expect( await read( now , goes ) ).toBe( "Sam was here" );
		expect( await read( now , ids.find( ( id ) => id !== goes ) ) ).toBe( copied );
		await expect.poll( seen ).toEqual( [ copied , stays ] );
		expect( await read( mine , goes ) ).toBe( "not_found" );
		// The two copies have nothing to do with each other any more.
		expect( await set( mine , copied , "Only here" ) ).toBe( "" );
		expect( await read( now , ids.find( ( id ) => id !== goes ) ) ).toBe( copied );
	});
});

test( "new keys in the middle of a move leave nothing closed" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Uma" , async ( { page } ) => {
		await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
		await make( await openApp( page , host ) , "kept" );
		const [ there , old ] = [ await second( owner , "With new keys" ) , await placeOf( owner , "Uma" ) ];
		const { into } = await begin( owner , old , there );
		await expect.poll( async () => ( await left( owner ) )[ 0 ]?.state ).toBe( "waiting" );
		// Their new account has its keys, and the tab is closed before the docs go.
		const numbers = await page.evaluate( async () => {
			const { seal } = Carrying;
			Carrying.seal = async () => { throw new Error( "the tab was closed" ); };
			await Carrying.keepUp( Page.current );
			Carrying.seal = seal;
			const before = Owner.version.list.key_number;
			await Owner.renew( undefined , [] , true );
			return [ before , Owner.version.list.key_number ];
		});
		expect( numbers[ 1 ] ).toBeGreaterThan( numbers[ 0 ] );
		await expect.poll( async () => {
			await page.evaluate( () => Carrying.keepUp( Page.current ) ).catch( () => {} );
			return left( owner );
		}).toEqual( [] );
		const mine = await openPlace( page , host , into );
		expect( await read( mine , "kept" ) ).toBe( "kept" );
		expect( await set( mine , "kept" , "Changed" ) ).toBe( "" );
		expect( await read( mine , "kept" ) ).toBe( "Changed" );
	});
});
