// Opening the shell and pages while the host is away, and what a browser keeps for that.
import { get , put } from "./files.js";
import { another , expect , frameOf , isKept , isOpen , keptFrameOf , linkOf , openAway , signIn , test } from "./fixtures.js";
import { answering , make , openApp , read , run , settle } from "./share.js";
import { comeBack , goAway , isSent } from "./waiting.js";

test.use( { isAlone: "opening" } );
test.slow();

const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( ( { waiting } ) => waiting ?? false ) , id , title );
const countOf = ( page , kind ) => page.evaluate( ( kind ) => Store.names( kind ).then( ( names ) => names.length ) , kind );

// leftOf says what of the host is still in a browser.
const leftOf = ( page ) => page.evaluate( async () => {
	const waiting = await new Promise( ( resolve ) => { Waiting.change( ( store ) => { const asked = store.count(); asked.onsuccess = () => resolve( asked.result ); } ); } );
	return { caches: await caches.keys() , workers: ( await navigator.serviceWorker.getRegistrations() ).length , kinds: await Store.kinds() , waiting , device: Boolean( await Device.read() ) };
});
const nothing = { caches: [] , workers: 0 , kinds: [] , waiting: 0 , device: false };

for ( const isReadable of [ false , true ] ) {
	const mode = isReadable ? "host-readable" : "end-to-end";
	test( `an app opens without the host and sends its changes later: ${mode}` , async ( { owner , host } ) => {
		await settle( owner , "cards" , `new_docs: {encryption: ${mode}}` );
		const frame = await openApp( owner , host );
		if ( isReadable ) await answering( owner , "yes" , () => make( frame , `open-${mode}` ) ); else await make( frame , `open-${mode}` );
		await run( frame , () => host.docs.list( "cards" ) );
		await isKept( owner , "/test" );

		const kept = await openAway( owner , `${host.address}/test/some/view` );
		expect( await kept.evaluate( () => [ host.isOnline , host.view ] ) ).toEqual( [ false , "/some/view" ] );
		// Its styles, icons, pictures and texts are all there.
		await expect( kept.locator( "h1" ) ).not.toBeEmpty();
		expect( await kept.evaluate( () => document.getElementById( "picture" ).naturalWidth ) ).toBeGreaterThan( 0 );
		expect( await kept.evaluate( () => document.fonts.load( "16px bootstrap-icons" ).then( ( fonts ) => fonts.length ) ) ).toBeGreaterThan( 0 );
		expect( await read( kept , `open-${mode}` ) ).toBe( `open-${mode}` );
		expect( await set( kept , `open-${mode}` , "Changed" ) ).toBe( true );
		expect( await make( kept , `new-${mode}` ) ).toBe( "" );
		await expect( owner.locator( "#waiting-line" ) ).toContainText( "Changes that wait: 2" );

		// The browser is closed and opened again, still without the host.
		const again = await openAway( owner , `${host.address}/test` );
		expect( await read( again , `open-${mode}` ) ).toBe( "Changed" );
		await comeBack( owner );
		await isSent( owner );
		// The page goes on by itself, with everything that needs the host.
		expect( await make( again , `later-${mode}` ) ).toBe( "" );
		expect( await run( again , () => host.docs.trash( "cards" ).then( () => "" ) ) ).toBe( "" );
		const fresh = await openApp( owner , host );
		for ( const [ id , title ] of [ [ "open" , "Changed" ] , [ "new" , `new-${mode}` ] , [ "later" , `later-${mode}` ] ] ) expect( await read( fresh , `${id}-${mode}` ) ).toBe( title );
	});
}

test( "docs that made room for others are all kept again once a tab goes on with them" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	await make( frame , "room-1" );
	await make( frame , "room-2" );
	const keptOf = () => owner.evaluate( async () => {
		const [ place ] = [ ...Docs.copies.keys() ].filter( ( place ) => place.startsWith( Page.current.collections.find( ( { name } ) => name === "cards" ).id ) );
		const { head , docs } = await Store.read( place );
		return { isWhole: head.position !== "" , sealed: head.has_sealed === true , ids: docs.filter( ( { sealed } ) => sealed ).map( ( { id } ) => id ).filter( ( id ) => id.startsWith( "room-" ) ).sort() };
	});
	await expect.poll( keptOf ).toMatchObject( { isWhole: true , ids: [ "room-1" , "room-2" ] } );
	await owner.evaluate( () => Promise.all( [ ...Docs.copies.keys() ].map( ( place ) => Store.lose( place ) ) ) );
	expect( await keptOf() ).toEqual( { isWhole: false , sealed: true , ids: [] } );
	await make( frame , "room-3" );
	await expect.poll( keptOf ).toEqual( { isWhole: true , sealed: true , ids: [ "room-1" , "room-2" , "room-3" ] } );
	const again = await openApp( owner , host );
	for ( const id of [ "room-1" , "room-3" ] ) expect( await read( again , id ) ).toBe( id );
});

test( "home and My account say what is here without the host" , async ( { owner , host } ) => {
	await openApp( owner , host );
	await isKept( owner , "/test" );
	await owner.goto( host.address );
	await owner.locator( ".shell-app" ).first().waitFor();
	await host.halt();
	try {
		for ( const answersAlone of [ false , true ] ) {
			host.tunnel.answersAlone = answersAlone;
			await owner.goto( host.address );
			await owner.locator( ".shell-app" ).first().waitFor();
			await owner.goto( `${host.address}/test` );
			await keptFrameOf( owner );
			if ( answersAlone ) continue;
			// One that was never opened here.
			await owner.goto( `${host.address}/test/reports` );
			await expect( owner.locator( "#problem" ) ).toContainText( "not kept in this browser" );
		}
	} finally {
		host.tunnel.answersAlone = false;
		await host.relaunch();
	}
	await owner.goto( `${host.address}/test` );
	await frameOf( owner );
});

test( "a page that the browser kept is locked as any other" , async ( { owner , host , other } ) => {
	await owner.goto( `${host.address}/hostile` );
	await frameOf( owner );
	await isKept( owner , "/hostile" );
	const kept = await openAway( owner , `${host.address}/hostile` );
	// What it tries then goes nowhere because it is locked, and not because there is no network.
	await owner.context().setOffline( false );
	const all = await kept.evaluate( async ( [ own , other ] ) => {
		const got = [ await readShell() , await callHost( own ) , await reachOther( other ) ];
		for ( const one of got ) delete one.beacon;
		return got;
	} , [ host.address , other.address ] );
	// Safari gives no cookies where the others give an error.
	for ( const got of all ) expect( new Set( Object.values( got ).map( ( one ) => one || "failed" ) ) , JSON.stringify( got ) ).toEqual( new Set( [ "failed" ] ) );
	expect( other.hits ).toEqual( [] );
	expect( await kept.evaluate( () => window.inlineRan ) ).toBe( undefined );
	expect( await kept.evaluate( () => ask( { verb: "session.me" } ).then( ( { error } ) => error.code ) ) ).toBe( "not_allowed" );
	// Nobody opens the wrapper as a page, and nothing else is behind it.
	expect( ( await owner.request.get( `${host.address}/_host/saved/` ) ).status() ).toBe( 404 );
});

test( "signing out leaves nothing" , async ( { owner , host } ) => {
	await openApp( owner , host );
	await isKept( owner , "/test" );
	await owner.goto( `${host.address}/_host/account` );
	await owner.getByRole( "button" , { name: "Sign out" } ).click();
	await owner.locator( "#screen-signed-out" ).waitFor();
	expect( await leftOf( owner ) ).toEqual( nothing );
	await owner.context().setOffline( true );
	await expect( owner.goto( `${host.address}/test` ) ).rejects.toThrow();
});

test( "a browser that was removed deletes everything and gives back what was written" , async ( { owner , browser , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const link = await linkOf( owner , host );
	await another( browser , async ( device ) => {
		await signIn( device , link );
		await isOpen( device );
		const frame = await openApp( device , host );
		await make( frame , "removed" );
		await isKept( device , "/test" );
		const id = await device.evaluate( () => Transport.send( "devices.list" ).then( ( { devices } ) => devices.find( ( one ) => one.is_this ).id ) );
		await goAway( device );
		expect( await set( frame , "removed" , "What I wrote" ) ).toBe( true );
		await owner.goto( `${host.address}/_host/account` );
		await isOpen( owner );
		await owner.evaluate( ( id ) => Devices.end( { id } ) , id );
		await comeBack( device );
		await device.locator( "#screen-removed" ).waitFor();
		await expect( device.locator( "#removed-text" ) ).toHaveValue( /What I wrote/ );
		expect( await leftOf( device ) ).toEqual( nothing );
		await device.locator( "#removed-again" ).click();
		await device.locator( "#screen-signed-out" ).waitFor();
	});
	await host.client.Owner.catchUp();
});

test( "nothing is kept on a computer that others use" , async ( { owner , browser , host } ) => {
	const link = await linkOf( owner , host );
	await another( browser , async ( device , context ) => {
		await device.goto( link );
		await device.locator( "#shared-sign-in" ).check();
		await device.locator( "#sign-in-button" ).click();
		await device.locator( ".shell-app" ).first().waitFor();
		const frame = await openApp( device , host );
		await make( frame , "shared" );
		expect( await read( frame , "shared" ) ).toBe( "shared" );
		expect( await leftOf( device ) ).toEqual( { ...nothing , device: true } );
		// The cookie goes with the browser, and then the rest does.
		const [ cookie ] = await context.cookies();
		expect( cookie.expires ).toBe( -1 );
		await context.clearCookies();
		await device.goto( `${host.address}/test` );
		await device.locator( "#screen-signed-out" ).waitFor();
		expect( await leftOf( device ) ).toEqual( nothing );
	});
});

test( "what is kept goes after its time, and changes that wait do not" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	await make( frame , "late" );
	await isKept( owner , "/test" );
	const kept = await openAway( owner , `${host.address}/test` );
	expect( await set( kept , "late" , "Written" ) ).toBe( true );
	const days = ( count ) => owner.evaluate( ( count ) => Store.keep( "answers" , "heard" , { at: Date.now() - count * 24 * 60 * 60 * 1000 } ) , count );
	await days( 6.9 );
	await openAway( owner , `${host.address}/test` );
	await days( 7.1 );
	await owner.goto( `${host.address}/test` );
	await expect( owner.locator( "#problem" ) ).toContainText( "not kept in this browser" );
	expect( [ await countOf( owner , "pages" ) , await countOf( owner , "page_files" ) ] ).toEqual( [ 0 , 0 ] );
	await comeBack( owner );
	await isSent( owner );
	// It goes once an app is open again.
	const back = await openApp( owner , host );
	await expect.poll( () => read( back , "late" ) ).toBe( "Written" );
});

test( "files that were opened are there without the host" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	await make( frame , "filed" );
	const [ seen , unseen ] = [ await put( frame , "filed" , "seen " , { times: 1000 } ) , await put( frame , "filed" , "unseen" , { name: "b.txt" } ) ];
	await get( frame , seen.id );
	await run( frame , () => host.files.list( "cards" , "filed" ) );
	await run( frame , () => host.docs.list( "cards" ) );
	await isKept( owner , "/test" );
	const kept = await openAway( owner , `${host.address}/test` );
	expect( await get( kept , seen.id ) ).toMatchObject( { length: 5000 , end: "seen " , name: "a.txt" } );
	await expect( get( kept , unseen.id ) ).rejects.toThrow( "code:offline" );
	expect( await run( kept , () => host.files.list( "cards" , "filed" ).then( ( all ) => all.length ) ) ).toBe( 2 );
	await comeBack( owner );
	expect( ( await get( kept , unseen.id ) ).text ).toBe( "unseen" );
});

test( "the oldest goes first when there is too much" , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	await make( frame , "many" );
	const file = await put( frame , "many" , "x" , { times: 100_000 } );
	await get( frame , file.id );
	await isKept( owner , "/test" );
	expect( await countOf( owner , "files" ) ).toBe( 1 );
	await owner.evaluate( () => SavedPages.fit( 1 ) );
	expect( await countOf( owner , "files" ) ).toBe( 0 );
	expect( await owner.evaluate( () => Store.kinds( "pieces " ) ) ).toEqual( [] );
	// What is open stays.
	expect( await read( await openAway( owner , `${host.address}/test` ) , "many" ) ).toBe( "many" );
});

test( "a file of the shell is never of another version than the page" , async ( { owner , host } ) => {
	const ask = ( address ) => owner.request.get( `${host.address}${address}` );
	const other = await ask( "/_host/shell/js/text.js?v=another" );
	expect( await other.text() ).toContain( "location.reload();" );
	expect( ( await ask( "/_host/lib/host.css?v=another" ) ).status() ).toBe( 409 );
	await owner.goto( host.address );
	const addresses = await owner.evaluate( () => [ ...document.querySelectorAll( "script[src],link[href^='/_host']" ) ].map( ( one ) => one.getAttribute( "src" ) ?? one.getAttribute( "href" ) ) );
	expect( new Set( addresses.map( ( address ) => address.split( "?v=" )[ 1 ] ) ).size ).toBe( 1 );
});

for ( const way of [ "form" , "link" , "tabLink" , "topLink" , "address" , "innerFrame" , "tab" , "top" ] ) {
	test( `a page that the browser kept cannot leave its frame by ${way}` , async ( { owner , host , other , context } ) => {
		await owner.goto( `${host.address}/hostile` );
		await frameOf( owner );
		await isKept( owner , "/hostile" );
		const kept = await openAway( owner , `${host.address}/hostile` );
		await context.setOffline( false );
		await kept.evaluate( ( [ way , address ] ) => { setTimeout( () => leave[ way ]( address ) ); } , [ way , other.address ] ).catch( () => {} );
		await owner.waitForTimeout( 500 );
		expect( other.hits ).toEqual( [] );
		expect( context.pages() ).toHaveLength( 1 );
		await expect( owner ).toHaveURL( `${host.address}/hostile` );
	});
}
