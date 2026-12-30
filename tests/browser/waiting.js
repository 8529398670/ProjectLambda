// The tests of changes that wait for the host, for docs of both modes.
import { expect , frameOf , test } from "./fixtures.js";
import { answering , make , openApp , read , run , settle , share , together } from "./share.js";

const usual = ( isReadable , more = "" ) => `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}\n${more}`;
const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( ( { waiting } ) => waiting ?? false ) , id , title );
const dataOf = ( frame , id ) => run( frame , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data ) , id );
const waits = ( frame ) => run( frame , () => host.waiting().then( ( items ) => items.map( ( { state } ) => state ) ) );
const line = ( page ) => page.locator( "#waiting-line" );
const panel = ( page ) => page.locator( "#waiting-list" );

export async function goAway( page ) {
	await page.context().setOffline( true );
	await expect.poll( () => page.evaluate( () => Away.check() ) ).toBe( true );
}

export async function comeBack( page ) {
	await page.context().setOffline( false );
	await expect.poll( () => page.evaluate( () => Away.isAway ) , { timeout: 15_000 } ).toBe( false );
}

// isSent waits until nothing waits any more. What needs an answer stays.
export const isSent = ( page ) => expect.poll( () => page.evaluate( () => [ ...Waiting.entries.values() ].filter( ( { state } ) => state === "waiting" ).length ) , { timeout: 20_000 } ).toBe( 0 );

async function start( owner , host , isReadable , more ) {
	await settle( owner , "cards" , usual( isReadable , more ) );
	return openApp( owner , host );
}

const copies = ( frame , id ) => run( frame , ( id ) => host.docs.copies( "cards" , id ).then( ( { items } ) => items.map( ( { data } ) => data.title ) ) , id );

export function waitingTests( isReadable ) {
	test( "a change whose answer is still on its way counts once" , async ( { owner , host } ) => {
		const frame = await start( owner , host , isReadable );
		await make( frame , "counted" );
		await run( frame , () => host.docs.set( "cards" , "counted" , { n: 1 } ) );
		await dataOf( frame , "counted" );
		await goAway( owner );
		await run( frame , () => host.docs.addToNumber( "cards" , "counted" , "n" , 2 ) );
		await run( frame , () => host.docs.addToNumber( "cards" , "counted" , "n" , 4 ) );
		await run( frame , () => host.docs.create( "cards" , { title: "new" , n: 1 } , { id: "counted-new" } ) );
		await run( frame , () => host.docs.addToNumber( "cards" , "counted-new" , "n" , 1 ) );
		// The host saves them, and the browser hears of it later.
		await owner.evaluate( () => {
			const { ask } = Waiting;
			const { promise , resolve } = Promise.withResolvers();
			Object.assign( globalThis , { hasSaved: false , goOn: () => { Waiting.ask = ask; resolve(); } } );
			Waiting.ask = async function( page , batches ) {
				const answers = await ask.call( this , page , batches );
				if ( batches.some( ( { changes } ) => changes.length > 0 ) ) {
					globalThis.hasSaved = true;
					await promise;
				}
				return answers;
			};
		});
		await comeBack( owner );
		await expect.poll( () => owner.evaluate( () => globalThis.hasSaved ) ).toBe( true );
		const seen = [ await dataOf( frame , "counted" ) , await dataOf( frame , "counted-new" ) , await run( frame , () => host.docs.query( "cards" , {} ).then( ( { items } ) => items.filter( ( { id } ) => id.startsWith( "counted" ) ).map( ( { data } ) => data.n ).sort() ) ) ];
		await owner.evaluate( () => globalThis.goOn() );
		expect( seen ).toEqual( [ { title: "counted" , lines: [] , n: 7 } , { title: "new" , n: 2 } , [ 2 , 7 ] ] );
		await isSent( owner );
		expect( ( await dataOf( frame , "counted" ) ).n ).toBe( 7 );
		// The next test looks at all docs there are.
		for ( const id of [ "counted" , "counted-new" ] ) await run( frame , ( id ) => host.docs.delete( "cards" , id ) , id );
	});

	test( "a page goes on without a connection" , async ( { owner , host } ) => {
		const frame = await start( owner , host , isReadable );
		await make( frame , "there" );
		await make( frame , "gone" );
		await run( frame , () => host.docs.set( "cards" , "there" , { n: 1 } ) );
		await run( frame , () => host.docs.list( "cards" ) );
		await frame.evaluate( () => { window.told = []; host.onOnline( ( { isOnline , waiting } ) => window.told.push( [ isOnline , waiting ] ) ); } );
		await goAway( owner );
		expect( await frame.evaluate( () => host.isOnline ) ).toBe( false );
		await expect( line( owner ) ).toContainText( "cannot be reached" );

		expect( await set( frame , "there" , "Changed" ) ).toBe( true );
		expect( await run( frame , () => host.docs.addToNumber( "cards" , "there" , "n" , 2 ).then( ( { value } ) => value ) ) ).toBe( 3 );
		expect( await run( frame , () => host.docs.addToList( "cards" , "there" , "lines" , [ "a" ] ).then( () => "" ) ) ).toBe( "" );
		expect( await run( frame , () => host.docs.delete( "cards" , "gone" ).then( () => "" ) ) ).toBe( "" );
		expect( await make( frame , "new" ) ).toBe( "" );
		expect( await set( frame , "new" , "Newer" ) ).toBe( true );
		const id = await run( frame , () => host.docs.create( "cards" , { title: "No ID" } ).then( ( { id } ) => id ) );
		// All of it shows, also in lists and searches.
		expect( await dataOf( frame , "there" ) ).toEqual( { title: "Changed" , lines: [ "a" ] , n: 3 } );
		expect( await dataOf( frame , "gone" ) ).toBe( "not_found" );
		const found = await run( frame , () => host.docs.query( "cards" , {} ) );
		expect( found.items.map( ( { data } ) => data.title ).sort() ).toEqual( [ "Changed" , "Newer" , "No ID" ] );
		expect( [ found.offline , found.complete ] ).toEqual( [ true , !isReadable ] );
		expect( await make( frame , "new" ) ).toBe( "id_taken" );
		expect( await run( frame , () => host.docs.set( "cards" , "there" , { title: "x" } , { base_revision: 1 } ) ) ).toBe( "changed" );
		await expect( line( owner ) ).toContainText( "Changes that wait: 7" );
		expect( ( await waits( frame ) ).length ).toBe( 7 );
		expect( await run( frame , () => host.docs.trash( "cards" ) ) ).toBe( "offline" );
		expect( await run( frame , () => host.call( "lambdas/echo" , {} ) ) ).toBe( "offline" );
		await line( owner ).click();
		await expect( panel( owner ).locator( ".shell-row" ) ).toHaveCount( 7 );
		await owner.locator( "#waiting [data-close]" ).click();

		await comeBack( owner );
		await isSent( owner );
		await expect( line( owner ) ).toBeHidden();
		expect( await waits( frame ) ).toEqual( [] );
		await expect.poll( () => frame.evaluate( () => window.told.at( -1 ) ) ).toEqual( [ true , 0 ] );
		const again = await openApp( owner , host );
		expect( await dataOf( again , "there" ) ).toEqual( { title: "Changed" , lines: [ "a" ] , n: 3 } );
		expect( await read( again , "new" ) ).toBe( "Newer" );
		expect( await read( again , id ) ).toBe( "No ID" );
		expect( await dataOf( again , "gone" ) ).toBe( "not_found" );
	});

	test( "a doc that still waits is there when the host is back" , async ( { owner , host } ) => {
		const frame = await start( owner , host , isReadable );
		await make( frame , "before" );
		await goAway( owner );
		await make( frame , "late" );
		// The host is there again, and sending takes long.
		await owner.evaluate( () => {
			window.usual = { send: Waiting.send , lookAt: Waiting.lookAt };
			Waiting.send = () => new Promise( () => {} );
		});
		await comeBack( owner );
		expect( await read( frame , "late" ) ).toBe( "late" );
		expect( await read( frame , "before" ) ).toBe( "before" );
		expect( await dataOf( frame , "never" ) ).toBe( "not_found" );
		// It is sent after the host said that there is none, and before this browser looks.
		await owner.evaluate( () => {
			Waiting.lookAt = async function( ...all ) {
				Object.assign( Waiting , window.usual );
				await Waiting.send();
				return Waiting.lookAt( ...all );
			};
		});
		expect( await read( frame , "late" ) ).toBe( "late" );
		await isSent( owner );
		expect( await read( frame , "late" ) ).toBe( "late" );
	});

	test( "two people change the same while one is away" , async ( { owner , browser , host } ) => {
		test.slow();
		await together( { owner , browser , host , isReadable } , "Ann" , async ( { mine , theirs , other } ) => {
			const ids = [ "asked" , "kept" , "apart" , "removed" , "dropped" ];
			for ( const id of ids ) {
				await make( mine , id );
				const give = () => share( mine , id , [ { account: other , can: "change" } ] );
				await ( id === ids[ 0 ] ? answering( owner , "yes" , give ) : give() );
			}
			await run( mine , () => host.docs.list( "cards" ) );
			await run( theirs , () => host.docs.list( "cards" ) );
			await goAway( owner );
			for ( const id of ids ) expect( await set( mine , id , "Mine" ) ).toBe( true );
			await run( mine , () => host.docs.addToNumber( "cards" , "apart" , "n" , 2 ) );
			for ( const id of [ "asked" , "kept" ] ) expect( await set( theirs , id , "Theirs" ) ).toBe( false );
			await run( theirs , () => host.docs.set( "cards" , "apart" , { note: "Theirs" } ) );
			await run( theirs , () => host.docs.addToNumber( "cards" , "apart" , "n" , 3 ) );
			await comeBack( owner );
			await expect( line( owner ) ).toContainText( "need an answer: 2" , { timeout: 20_000 } );
			// Nothing of theirs is lost, and what does not clash is there.
			expect( await read( theirs , "asked" ) ).toBe( "Theirs" );
			expect( await dataOf( theirs , "apart" ) ).toEqual( { title: "Mine" , lines: [] , note: "Theirs" , n: 5 } );

			await line( owner ).click();
			const question = ( name ) => panel( owner ).locator( ".shell-waiting-question" ).filter( { hasText: name } );
			await expect( panel( owner ).locator( ".shell-waiting-question" ) ).toHaveCount( 2 );
			await expect( question( "Theirs" ).first() ).toContainText( "Mine" );
			await question( "Theirs" ).first().getByRole( "button" , { name: "Use mine" } ).click();
			await expect( panel( owner ).locator( ".shell-waiting-question" ) ).toHaveCount( 1 );
			await question( "Theirs" ).first().getByRole( "button" , { name: "Keep theirs" } ).click();
			await expect( panel( owner ).locator( ".shell-waiting-question" ) ).toHaveCount( 0 );
			await expect( line( owner ) ).toBeHidden();
			expect( await read( theirs , "asked" ) ).toBe( "Mine" );
			expect( await read( theirs , "kept" ) ).toBe( "Theirs" );
			// Both were there once.
			expect( await copies( mine , "kept" ) ).toEqual( expect.arrayContaining( [ "Mine" , "Theirs" ] ) );
			await owner.locator( "#waiting [data-close]" ).click();

			// A doc that somebody deleted meanwhile.
			await run( mine , () => host.docs.list( "cards" ) );
			await goAway( owner );
			for ( const id of [ "removed" , "dropped" ] ) await set( mine , id , "Later" );
			for ( const id of [ "removed" , "dropped" ] ) expect( await run( theirs , ( id ) => host.docs.delete( "cards" , id ).then( () => "" ) , id ) ).toBe( "" );
			await comeBack( owner );
			await expect( line( owner ) ).toContainText( "need an answer: 2" , { timeout: 20_000 } );
			await line( owner ).click();
			const gone = panel( owner ).locator( ".shell-waiting-question" );
			await gone.first().getByRole( "button" , { name: "Bring it back" } ).click();
			await expect( gone ).toHaveCount( 1 );
			await gone.first().getByRole( "button" , { name: "Leave it out" } ).click();
			await expect( gone ).toHaveCount( 0 );
			expect( [ await read( theirs , "removed" ) , await read( theirs , "dropped" ) ] ).toEqual( [ "Later" , "not_found" ] );
		});
	});

	for ( const [ clash , shown , asks ] of [ [ "last" , "Mine" , 0 ] , [ "first" , "Theirs" , 1 ] ] ) {
		test( `the ${clash} one wins if the collection says so` , async ( { owner , browser , host } ) => {
			await together( { owner , browser , host , isReadable } , `Zoe${clash}` , async ( { mine , theirs , other } ) => {
				await make( mine , "one" );
				await answering( owner , "yes" , () => share( mine , "one" , [ { account: other , can: "change" } ] ) );
				await settle( owner , "cards" , usual( isReadable , `clash: ${clash}` ) );
				const frame = await openApp( owner , host );
				await read( frame , "one" );
				await goAway( owner );
				await set( frame , "one" , "Mine" );
				await set( theirs , "one" , "Theirs" );
				await comeBack( owner );
				await isSent( owner );
				expect( await read( theirs , "one" ) ).toBe( shown );
				expect( await waits( frame ) ).toEqual( Array( asks ).fill( "asks" ) );
				expect( await copies( frame , "one" ) ).toEqual( expect.arrayContaining( [ "Mine" , "Theirs" ].filter( ( title ) => title !== shown ) ) );
				if ( asks === 0 ) return;
				await line( owner ).click();
				await expect( panel( owner ) ).toContainText( "yours was not used" );
				await panel( owner ).getByRole( "button" , { name: "That is fine" } ).click();
				await expect( line( owner ) ).toBeHidden();
			});
		});
	}

	test( "a page says how one change is saved" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Una" , async ( { mine , theirs , other } ) => {
			await make( mine , "one" );
			await answering( owner , "yes" , () => share( mine , "one" , [ { account: other , can: "change" } ] ) );
			await read( mine , "one" );
			await goAway( owner );
			// One that must not wait fails, and nothing of it is left.
			expect( await run( mine , () => host.docs.set( "cards" , "one" , { note: "Now" } , { waits: false } ).then( () => "" ) ) ).toBe( "offline" );
			expect( await waits( mine ) ).toEqual( [] );
			// It is not refused if the host is back and nobody noticed yet.
			expect( await owner.evaluate( async () => {
				const { isBack } = Updating;
				Updating.isBack = async () => true;
				try { return [ Away.isAway , await Away.look() , Away.isAway ]; } finally { Updating.isBack = isBack; }
			})).toEqual( [ true , false , false ] );
			await goAway( owner );
			// The collection would ask, and this change does not.
			expect( await run( mine , () => host.docs.set( "cards" , "one" , { title: "Mine" } , { clash: "last" } ).then( ( { waiting } ) => waiting ) ) ).toBe( true );
			await set( theirs , "one" , "Theirs" );
			await comeBack( owner );
			await isSent( owner );
			expect( await waits( mine ) ).toEqual( [] );
			expect( await read( theirs , "one" ) ).toBe( "Mine" );
			expect( await run( mine , () => host.docs.set( "cards" , "one" , { note: "Now" } , { waits: false } ).then( () => "" ) ) ).toBe( "" );
		});
	});

	test( "a page has a moment to save what is typed" , async ( { owner , host } ) => {
		const frame = await start( owner , host , isReadable );
		await make( frame , "typed" );
		await frame.evaluate( () => {
			host.unsaved( true );
			host.on( "leave" , async () => {
				await new Promise( ( resolve ) => { setTimeout( resolve , 300 ); } );
				await host.docs.set( "cards" , "typed" , { title: "Saved at the end" } );
				host.unsaved( false );
			});
		});
		// The browser is told to ask before the tab is closed.
		const asks = () => owner.evaluate( () => !dispatchEvent( new Event( "beforeunload" , { cancelable: true } ) ) );
		await expect.poll( asks ).toBe( true );
		await owner.locator( "#bar-home" ).click();
		await expect( owner.locator( "#frame-place iframe" ) ).toHaveCount( 0 );
		expect( await asks() ).toBe( false );
		const again = await openApp( owner , host );
		expect( await read( again , "typed" ) ).toBe( "Saved at the end" );

		// What cannot be saved is asked about, and the page stays with its address.
		await again.evaluate( () => host.unsaved( true ) );
		const address = owner.url();
		const home = () => owner.locator( "#bar-home" ).click();
		await home();
		await owner.locator( "#ask-no" ).click();
		await expect.poll( () => owner.url() ).toBe( address );
		expect( await read( again , "typed" ) ).toBe( "Saved at the end" );
		await home();
		await owner.locator( "#ask-yes" ).click();
		await expect( owner.locator( "#frame-place iframe" ) ).toHaveCount( 0 );
	});

	test( "undo without a connection" , async ( { owner , host } ) => {
		const frame = await start( owner , host , isReadable );
		// Any other page is loaded anew.
		await frame.evaluate( () => { host.onChange( () => {} ); } );
		await make( frame , "card" );
		await set( frame , "card" , "Before" );
		await goAway( owner );
		const press = async ( direction ) => owner.evaluate( ( direction ) => Undo.press( direction ) , direction );
		await set( frame , "card" , "Away" );
		expect( await press( "undo" ) ).toBe( true );
		const now = await frameOf( owner );
		await expect.poll( () => read( now , "card" ) ).toBe( "Before" );
		expect( await waits( now ) ).toEqual( [] );
		expect( await press( "redo" ) ).toBe( true );
		expect( await read( now , "card" ) ).toBe( "Away" );
		expect( await press( "undo" ) ).toBe( true );
		// This one the host has already, so taking it back waits.
		expect( await press( "undo" ) ).toBe( true );
		expect( await read( now , "card" ) ).toBe( "card" );
		expect( await waits( now ) ).toEqual( [ "waiting" ] );
		expect( await press( "redo" ) ).toBe( true );
		expect( await read( now , "card" ) ).toBe( "Before" );
		expect( await waits( now ) ).toEqual( [] );
		expect( await press( "undo" ) ).toBe( true );
		await comeBack( owner );
		await isSent( owner );
		expect( await read( await openApp( owner , host ) , "card" ) ).toBe( "card" );
	});
}
