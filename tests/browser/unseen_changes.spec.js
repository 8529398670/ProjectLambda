// Changes that wait for an app that does not open any more here: the person sees them anyway.
import { expect , test } from "./fixtures.js";
import { make , openApp , read , run , settle , together } from "./share.js";
import { comeBack , goAway , isSent } from "./waiting.js";

test.use( { isAlone: "unseen_changes" } );
test.setTimeout( 240_000 );

const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( ( { waiting } ) => waiting ?? false ) , id , title );

for ( const kind of [ "right" , "address" ] ) test( `an app that does not open any more here: ${kind}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , `Ida ${kind}` , async ( { page , theirs } ) => {
		await make( theirs , `own-${kind}` );
		await goAway( page );
		expect( await set( theirs , `own-${kind}` , "What Ida wrote" ) ).toBe( true );
		await owner.evaluate( async ( kind ) => {
			const { items } = await Transport.send( "apps.all" );
			const { id , text } = items.find( ( { slug } ) => slug === "test" );
			if ( kind === "right" ) return Transport.send( "app_rights.save" , { instance: Page.current.instance.id , app: id , is_limited: true , people: [ Page.current.me.id ] , groups: [] , off: [] } );
			return Transport.send( "apps.save" , { id , base: text , text: `${text}\naddress: ${location.origin.replace( "localhost" , "127.0.0.1" )}\n` } );
		} , kind );
		if ( kind === "address" ) {
			await page.goto( "about:blank" );
			await page.context().setOffline( false );
			await page.goto( `${host.address}/test` );
			// It does not go on to the new address before the person knows.
			await expect( page.getByRole( "heading" , { name: "Changes were not saved" } ) ).toBeVisible();
			await page.getByRole( "button" , { name: "Show them" } ).click();
			await expect( page.locator( "#waiting-list" ) ).toContainText( "What Ida wrote" );
			expect( new URL( page.url() ).pathname ).toBe( "/_host/account" );
		} else await comeBack( page );
		const line = page.locator( "#waiting-line" );
		for ( const path of [ "/_host/account" , "/" , ...kind === "right" ? [ "/test" ] : [] ] ) {
			await page.goto( host.address + path );
			await expect( line ).toHaveText( "Changes that need an answer: 1" , { timeout: 20_000 } );
		}
		await line.click();
		const list = page.locator( "#waiting-list" );
		await expect( list ).toContainText( "Test" );
		const wrote = await page.evaluate( () => [ ...Waiting.entries.values() ].map( ( entry ) => WaitingPanel.textOf( entry ) ).join() );
		expect( wrote ).toContain( "What Ida wrote" );
		await expect( list.getByRole( "button" , { name: "Copy what I wrote" } ) ).toBeVisible();
		await list.getByRole( "button" , { name: "Leave it out" } ).click();
		await page.locator( "#ask" ).getByRole( "button" , { name: "Leave it out" } ).click();
		await expect( line ).toBeHidden();
		expect( await page.evaluate( () => Waiting.count() ) ).toBe( 0 );
		// The next test needs the app as it was.
		await owner.evaluate( async ( kind ) => {
			const { items } = await Transport.send( "apps.all" );
			const { id , text } = items.find( ( { slug } ) => slug === "test" );
			if ( kind === "right" ) return Transport.send( "app_rights.save" , { instance: Page.current.instance.id , app: id , is_limited: false , people: [] , groups: [] , off: [] } );
			return Transport.send( "apps.save" , { id , base: text , text: text.replace( /\naddress: .*\n/ , "\n" ) } );
		} , kind );
	});
});

for ( const isBroken of [ false , true ] ) test( `left out while the database ${ isBroken ? "fails once" : "works" }` , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	const id = `drop-${isBroken}`;
	await make( frame , id );
	await goAway( owner );
	await set( frame , id , "Better not" );
	const said = await owner.evaluate( async ( isBroken ) => {
		const { change } = Waiting;
		if ( isBroken ) Waiting.change = () => {
			Waiting.change = change;
			return Promise.reject( new DOMException( "full" , "QuotaExceededError" ) );
		};
		const code = await Waiting.drop( [ ...Waiting.entries.keys() ][ 0 ] ).then( () => "" , ( { code } ) => code );
		return { code , left: Waiting.entries.size , rows: await Waiting.count() };
	} , isBroken );
	expect( said ).toEqual( isBroken ? { code: "not_left_out" , left: 1 , rows: 1 } : { code: "" , left: 0 , rows: 0 } );
	await comeBack( owner );
	await owner.evaluate( () => Waiting.send() );
	await isSent( owner );
	expect( await read( frame , id ) ).toBe( isBroken ? "Better not" : id );
});

test( "an answer without sense stops only its own page" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	await make( frame , "goes" );
	await goAway( owner );
	await set( frame , "goes" , "Later" );
	// Another page, whose change is older.
	await owner.evaluate( async () => {
		const [ entry ] = Waiting.entries.values();
		const other = { ...structuredClone( entry ) , once: Transport.newId() , order: entry.order - 1 , isKept: false , path: "/test/reports" , changes: entry.changes.map( ( change ) => ( { ...change , id: "elsewhere" } ) ) };
		Waiting.entries.set( other.once , other );
		await Waiting.write( other );
		const { ask } = Page;
		Page.ask = ( path , ...rest ) => path === "/test/reports" ? Promise.resolve( { result: {} } ) : ask.call( Page , path , ...rest );
	});
	await comeBack( owner );
	await expect.poll( () => owner.evaluate( () => [ ...Waiting.entries.values() ].map( ( { path } ) => path ) ) , { timeout: 30_000 } ).toEqual( [ "/test/reports" ] );
	expect( await read( frame , "goes" ) ).toBe( "Later" );
	await expect( owner.locator( "#waiting-line" ) ).toHaveText( "Changes that are not saved yet: 1. Something went wrong in this browser." , { timeout: 20_000 } );
	await owner.evaluate( () => Waiting.drop( [ ...Waiting.entries.keys() ][ 0 ] ) );
});
