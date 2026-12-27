// The tests of links for people with no account, for docs of both modes.
import { another , expect , frameOf , test } from "./fixtures.js";
import { answering , listed , make , openApp , read , run , settle , share , together } from "./share.js";

const usual = ( isReadable ) => `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}`;
const makeLink = ( frame , what ) => run( frame , ( what ) => host.links.make( what ) , what );

// visit opens a link in a browser that nobody uses yet.
const visit = ( browser , address , work ) => another( browser , async ( page ) => {
	await page.goto( address );
	await work( page , await frameOf( page ) );
} );

async function start( owner , host , isReadable ) {
	await settle( owner , "cards" , usual( isReadable ) );
	return openApp( owner , host );
}

const isEnded = ( page ) => expect( page.locator( "#screen-link" ) ).toBeVisible();

export function linkTests( isReadable ) {
	test( "a view link shows a group as it is and as it becomes" , async ( { owner , browser , host } ) => {
		const mine = await start( owner , host , isReadable );
		const { id: group } = await run( mine , () => host.groups.create( "Board" ) );
		expect( await make( mine , "board" , { group } ) ).toBe( "" );
		expect( await make( mine , "alone" ) ).toBe( "" );
		await mine.evaluate( () => host.files.put( "cards" , "board" , new File( [ "picture" ] , "a.txt" , { type: "text/plain" } ) ) );
		const what = { group , collections: [ "cards" ] , view: "/first" };
		expect( await answering( owner , "no" , () => makeLink( mine , what ) ) ).toBe( "not_allowed" );
		const link = await answering( owner , "yes" , () => makeLink( mine , what ) );
		expect( link.address ).toContain( "/test/first/_view/" );

		await visit( browser , link.address , async ( page , frame ) => {
			expect( await listed( frame ) ).toEqual( [ "board" ] );
			expect( await read( frame , "alone" ) ).toBe( "not_found" );
			expect( await frame.evaluate( () => [ host.view , host.me.role , host.me.name ?? "" , host.instance.name , host.link.kind ] ) ).toEqual( [ "/first" , "visitor" , "" , "" , "view" ] );
			expect( await frame.evaluate( async () => ( await host.files.get( ( await host.files.list( "cards" , "board" ) )[ 0 ].id ) ).blob.text() ) ).toBe( "picture" );
			// Nobody is named, neither by the library nor by the host.
			const shown = await run( frame , () => host.docs.list( "cards" ) );
			expect( Object.keys( shown[ 0 ] ) ).not.toContain( "owner" );
			expect( shown[ 0 ].can ).toBe( "read" );

			// What comes later is there, and it changes nothing.
			expect( await make( mine , "later" , { group } ) ).toBe( "" );
			await run( mine , () => host.docs.set( "cards" , "board" , { title: "New" } ).then( () => "" ) );
			expect( await listed( frame ) ).toEqual( [ "board" , "later" ] );
			expect( await read( frame , "board" ) ).toBe( "New" );
			for ( const verb of [ "docs.create" , "docs.set" , "docs.delete" , "docs.batch" , "docs.share" , "files.put" , "files.delete" , "groups.create" , "links.make" , "boxes.make" , "entries.add" , "lambdas.call" ] ) {
				expect( [ verb , await run( frame , ( verb ) => host.send( verb , { collection: "cards" , id: "board" } ) , verb ) ] ).toEqual( [ verb , "read_only" ] );
			}
			for ( const verb of [ "people.find" , "groups.list" , "docs.copies" , "docs.access" , "links.list" ] ) expect( await run( frame , ( verb ) => host.send( verb , { collection: "cards" , id: "board" } ) , verb ) ).toBe( "not_allowed" );

			// It stays the same link in another view, after a new start and on the way back.
			await frame.evaluate( () => host.go( "/second" ) );
			expect( page.url() ).toContain( "/test/second/_view/" );
			await page.reload();
			const again = await frameOf( page );
			expect( await again.evaluate( () => host.view ) ).toBe( "/second" );
			expect( await listed( again ) ).toEqual( [ "board" , "later" ] );
			await page.goBack();
			await expect.poll( () => page.url() ).toContain( "/test/first/_view/" );

			// Nothing is kept in this browser.
			expect( await page.evaluate( async () => [ await Device.read() ?? null , localStorage.length ] ) ).toEqual( [ null , 0 ] );
			for ( const id of [ "bar-home" , "bar-undo" , "bar-menu" ] ) await expect( page.locator( `#${id}` ) ).toBeHidden();
		} );
	} );

	test( "a link for one doc, and stopping it" , async ( { owner , browser , host } ) => {
		const mine = await start( owner , host , isReadable );
		await make( mine , "one" );
		await make( mine , "two" );
		const { id , address } = await answering( owner , "yes" , () => makeLink( mine , { collection: "cards" , id: "one" } ) );
		const list = () => run( mine , () => host.links.list( { collection: "cards" , id: "one" } ).then( ( all ) => all.map( ( { kind , name , works } ) => [ kind , name , works ] ) ) );
		expect( await list() ).toEqual( [ [ "view" , "Sam" , true ] ] );
		await visit( browser , address , async ( page , frame ) => {
			expect( await listed( frame ) ).toEqual( [ "one" ] );
			// One part of it that is wrong, or missing, is no link.
			await another( browser , async ( other ) => {
				const [ place , secrets ] = address.split( "#" );
				const [ secret , key , mark ] = secrets.split( "." );
				for ( const hash of [ "" , secret , `${secret}.${key}` , `${key}.${key}.${mark}` , `${secret}.${secret}.${mark}` ] ) {
					await other.goto( "about:blank" );
					await other.goto( `${place}#${hash}` );
					await isEnded( other );
				}
			} );
			await run( mine , ( id ) => host.links.stop( id ) , id );
			expect( await list() ).toEqual( [] );
			await run( mine , () => host.docs.set( "cards" , "one" , { title: "After" } ).then( () => "" ) );
			await run( frame , () => host.docs.get( "cards" , "one" ) ).catch( () => {} );
			await isEnded( page );
			await page.reload();
			await isEnded( page );
		} );
	} );

	test( "whoever is signed in uses a link without their own rights" , async ( { owner , host } ) => {
		const mine = await start( owner , host , isReadable );
		await make( mine , "shown" );
		await make( mine , "private" );
		const { address } = await answering( owner , "yes" , () => makeLink( mine , { collection: "cards" , id: "shown" } ) );
		const page = await owner.context().newPage();
		await page.goto( address );
		const frame = await frameOf( page );
		expect( await listed( frame ) ).toEqual( [ "shown" ] );
		expect( await frame.evaluate( () => host.me.role ) ).toBe( "visitor" );
		expect( await run( frame , () => host.docs.set( "cards" , "shown" , { title: "No" } ) ) ).toBe( "read_only" );
		// Out of it, they are who they are.
		await page.goto( `${host.address}/test` );
		expect( await listed( await frameOf( page ) ) ).toContain( "private" );
		await page.close();
	} );

	test( "a link goes on after somebody is taken off" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , "Uma" , async ( { page: theirPage , mine , theirs , other } ) => {
			await make( mine , "kept" );
			await answering( owner , "yes" , () => share( mine , "kept" , [ { account: other , can: "change" } ] ) );
			const { address } = await answering( owner , "yes" , () => makeLink( mine , { collection: "cards" , id: "kept" } ) );
			// They see that there is one, and cannot make or stop one.
			const [ shown ] = await run( theirs , () => host.links.list( { collection: "cards" , id: "kept" } ) );
			expect( shown.name ).toBe( "Sam" );
			expect( await run( theirs , ( id ) => host.links.stop( id ) , shown.id ) ).toBe( "not_allowed" );
			expect( await makeLink( theirs , { collection: "cards" , id: "kept" } ) ).toBe( "not_allowed" );
			await visit( browser , address , async ( _ , frame ) => {
				expect( await run( theirs , () => host.docs.set( "cards" , "kept" , { title: "Theirs" } ).then( () => "" ) ) ).toBe( "" );
				expect( await read( frame , "kept" ) ).toBe( "Theirs" );
				await run( mine , ( account ) => host.docs.unshare( "cards" , "kept" , { account } ).then( () => "" ) , other );
				await run( mine , () => host.docs.set( "cards" , "kept" , { title: "Without them" } ).then( () => "" ) );
				await expect.poll( () => read( frame , "kept" ) , { timeout: 15_000 } ).toBe( "Without them" );
			} );
			await theirPage.close();
		} );
	} );

	test( "a drop box takes what somebody sends, and shows them nothing" , async ( { owner , browser , host } ) => {
		const mine = await start( owner , host , isReadable );
		await make( mine , "party" );
		const on = { collection: "cards" , id: "party" };
		const box = await run( mine , () => host.boxes.make( "cards" , "party" , { most: 3 } ) );
		expect( await run( mine , ( box ) => host.entries.add( { from: "me" } , { collection: "cards" , doc: "party" , box } ).then( () => "" ) , box ) ).toBe( "" );
		const { address } = await answering( owner , "yes" , () => makeLink( mine , { ...on , box } ) );
		const list = () => run( mine , ( box ) => host.entries.list( "cards" , "party" , box ) , box );
		await visit( browser , address , async ( page , frame ) => {
			expect( await frame.evaluate( () => host.link.kind ) ).toBe( "send" );
			expect( await run( frame , () => host.entries.add( { name: "Ünal 🎉" } ).then( () => "" ) ) ).toBe( "" );
			expect( await run( frame , () => host.entries.add( "x".repeat( 70_000 ) ) ) ).toBe( "too_big" );
			for ( const verb of [ "docs.list" , "entries.list" , "boxes.list" , "files.list" ] ) expect( [ "read_only" , "not_allowed" ] ).toContain( await run( frame , ( [ verb , box ] ) => host.send( verb , { collection: "cards" , doc: "party" , box } ) , [ verb , box ] ) );
			const entries = await list();
			expect( entries.map( ( { data } ) => data ) ).toEqual( expect.arrayContaining( [ { from: "me" } , { name: "Ünal 🎉" } ] ) );
			expect( entries.map( ( { by } ) => by === null ).sort() ).toEqual( [ false , true ] );
			expect( await run( frame , () => host.entries.add( 3 ).then( () => "" ) ) ).toBe( "" );
			expect( await run( frame , () => host.entries.add( 4 ) ) ).toBe( "not_allowed" );
			await run( mine , ( [ box , id ] ) => host.entries.delete( box , id ) , [ box , entries[ 0 ].id ] );
			expect( ( await list() ).length ).toBe( 2 );

			// The doc changed since, and the box still opens.
			await run( mine , () => host.docs.set( "cards" , "party" , { title: "Soon" } ).then( () => "" ) );
			expect( ( await list() ).length ).toBe( 2 );
			await run( mine , ( box ) => host.boxes.close( box ) , box );
			await run( frame , () => host.entries.add( 5 ) ).catch( () => {} );
			await isEnded( page );
			expect( await run( mine , () => host.boxes.list( "cards" , "party" ).then( ( [ { is_open , count } ] ) => [ is_open , count ] ) ) ).toEqual( [ false , 2 ] );
		} );
	} );

	test( "the panel of a doc makes and stops links" , async ( { owner , browser , host } ) => {
		const mine = await start( owner , host , isReadable );
		await make( mine , "panel" );
		run( mine , () => host.share( "cards" , "panel" ) ).catch( () => {} );
		const panel = owner.locator( "#sharing" );
		await panel.getByText( "Make a view link" ).click();
		await panel.getByRole( "button" , { name: "Make the link" } ).click();
		const address = await panel.locator( "#links-address" ).inputValue();
		await visit( browser , address , async ( page , frame ) => {
			expect( await listed( frame ) ).toEqual( [ "panel" ] );
			await panel.getByRole( "button" , { name: "Stop the link that Sam made" } ).click();
			await expect( panel.getByRole( "button" , { name: "Stop the link that Sam made" } ) ).toHaveCount( 0 );
			await page.reload();
			await isEnded( page );
		} );
		await owner.keyboard.press( "Escape" );
	} );
}

