// How an app was after each action, and the way back to there, is the same for docs that the
// host can read and for those that it cannot.
import { callsOf , expect , frameOf , fromMenu , test } from "./fixtures.js";
import { get as getFile , newId , openTest , put } from "./files.js";
import { use } from "./trash.js";
import { randomly } from "./random.js";
import { ask , change , press } from "./undo.js";

const said = ( page ) => page.locator( "#manage-said .host-message" );
const panel = ( page ) => page.locator( "#history dialog" );
const rowOf = ( page , name ) => panel( page ).locator( ".shell-row" , { hasText: name } );
const past = ( page ) => page.locator( "#past" );

const open = ( page ) => fromMenu( page , "#bar-history" );

// look shows the app as it was after an action of the list.
async function look( page , name ) {
	await open( page );
	await rowOf( page , name ).first().getByRole( "button" , { name: /^Show how it was/ } ).click();
	await expect( past( page ) ).toBeVisible();
	await page.waitForFunction( () => !Frame.old && Frame.port );
	return frameOf( page );
}

// visit goes to an action without the panel and without loading the page again.
const visit = ( page , action ) => page.evaluate( ( action ) => {
	Past.current = { base: Page.current.base , instance: Page.current.instance.id , action , at: new Date().toISOString() , what: "" , states: new Map() };
	Past.join( Page.current );
} , action );

const newest = ( page ) => page.evaluate( async () => ( await Undo.ask( Page.current , "actions.list" , { limit: 1 } ) ).items[ 0 ].action );

// readAll gives everything that a page can read of the docs of a test.
async function readAll( page , prefix ) {
	const isOwn = ( { id } ) => id.startsWith( prefix );
	const { items } = await ask( page , "docs.list" , { collection: "cards" , limit: 500 } );
	const docs = items.filter( isOwn ).sort( ( one , other ) => ( one.id < other.id ? -1 : 1 ) );
	const ids = Array.from( { length: 5 } , ( _ , at ) => `${prefix}-${at}` );
	const got = await ask( page , "docs.get" , { collection: "cards" , ids } );
	const found = await ask( page , "docs.query" , { collection: "cards" , where: { field: "n" , op: "at_least" , value: 3 } , sort: [ { field: "n" , descending: true } ] , limit: 500 } );
	const files = {};
	for ( const { id } of docs ) files[ id ] = ( await ask( page , "files.list" , { collection: "cards" , doc: id } ) ).items.map( ( { id , name } ) => `${id} ${name}` );
	return { docs , got , found: found.items.filter( isOwn ) , files };
}

const contents = ( { docs , files } ) => ( { docs: docs.map( ( { id , uuid , data } ) => ( { id , uuid , data } ) ) , files } );

export function testHistory() {
	test( "every state of many changes, and the way back" , async ( { owner } ) => {
		test.setTimeout( 120_000 );
		const frame = await openTest( owner );
		const prefix = newId();
		const random = randomly( 11 );
		const states = [];
		let files = [];
		await use( frame , "docs" , "create" , "cards" , { title: "First" , n: 5 } , { id: `${prefix}-0` } );
		for ( let left = 75; left > 0; left-- ) {
			const now = Object.fromEntries( ( states.at( -1 )?.state.docs ?? [] ).map( ( { id , data } ) => [ id , data ] ) );
			const kind = random( 10 );
			if ( kind === 0 && Object.keys( now ).length > 0 ) files.push( ( await put( frame , Object.keys( now )[ 0 ] , "Kept" , { name: `f${left}.txt` } ) ).id );
			else if ( kind === 1 && files.length > 0 ) await use( frame , "files" , "rename" , files.at( -1 ) , `r${left}.txt` );
			else if ( kind === 2 && files.length > 0 ) await use( frame , "files" , "delete" , files.pop() );
			else if ( kind === 3 && Object.keys( now ).length < 5 ) await use( frame , "docs" , "restore" , "cards" , `${prefix}-${random( 5 )}` );
			else {
				const { verb , input } = change( random , prefix , now );
				await ask( owner , verb , input );
			}
			const [ action , state ] = [ await newest( owner ) , await readAll( owner , prefix ) ];
			if ( action !== states.at( -1 )?.action ) states.push( { action , state } );
		}
		expect( states.length ).toBeGreaterThan( 40 );
		for ( const [ at , { action , state } ] of states.entries() ) {
			await visit( owner , action );
			expect( await readAll( owner , prefix ) , `after change ${at}` ).toEqual( state );
		}
		await owner.evaluate( () => Past.forget() );

		const before = await readAll( owner , prefix );
		for ( const at of [ states.length - 4 , 12 ] ) {
			await visit( owner , states[ at ].action );
			const done = owner.evaluate( () => Past.goBack() );
			await owner.locator( "#ask-yes" ).click();
			await done;
			await expect( past( owner ) ).toBeHidden();
			expect( contents( await readAll( owner , prefix ) ) , `back to change ${at}` ).toEqual( contents( states[ at ].state ) );
			await press( owner );
			expect( contents( await readAll( owner , prefix ) ) ).toEqual( contents( before ) );
		}
	} );

	test( "a page in the past shows what was there and saves nothing" , async ( { owner } ) => {
		let frame = await openTest( owner );
		const id = newId();
		const other = newId();
		await frame.evaluate( ( id ) => host.group( "Add milk" , () => host.docs.create( "cards" , { title: "Milk" } , { id } ) ) , id );
		const file = await put( frame , id , "Kept" , { name: "one.txt" } );
		await use( frame , "docs" , "set" , "cards" , id , { title: "Bread" } );
		await use( frame , "docs" , "create" , "cards" , { title: "Later" } , { id: other } );
		await use( frame , "docs" , "delete" , "cards" , id );

		await open( owner );
		await expect( panel( owner ).locator( ".shell-row strong" ).first() ).toHaveText( "Bread" );
		// What was done is there in a word, unless the page has said it.
		const rows = panel( owner ).locator( ".shell-row" );
		await expect( rows.nth( 0 ) ).toContainText( "deleted" );
		await expect( rows.nth( 1 ) ).toContainText( "added" );
		await expect( rows.nth( 2 ) ).toContainText( "changed" );
		await owner.keyboard.press( "Escape" );
		frame = await look( owner , "Bread" );
		// The last one is that the doc was deleted.
		expect( await use( frame , "docs" , "get" , "cards" , id ) ).toBe( "not_found" );
		await owner.locator( "#past-older" ).click();
		await expect( owner.locator( "#past-text" ) ).toContainText( "Later" );
		await owner.locator( "#past-older" ).click();
		await expect( owner.locator( "#past-text" ) ).toContainText( "Bread" );
		await owner.waitForFunction( () => !Frame.old && Frame.port );
		frame = await frameOf( owner );
		expect( await use( frame , "docs" , "get" , "cards" , id ) ).toMatchObject( { data: { title: "Bread" } , revision: 2 } );
		expect( await use( frame , "docs" , "get" , "cards" , other ) ).toBe( "not_found" );
		// Also what is in a file of a doc that is in the trash now.
		expect( ( await getFile( frame , file.id ) ).text ).toBe( "Kept" );
		expect( await use( frame , "docs" , "trash" , "cards" ) ).toEqual( [] );

		const calls = await callsOf( owner );
		for ( const [ kind , name , ...given ] of [
			[ "docs" , "set" , "cards" , id , { title: "No" } ],
			[ "docs" , "create" , "cards" , { title: "No" } ],
			[ "docs" , "delete" , "cards" , id ],
			[ "docs" , "restore" , "cards" , id ],
			[ "docs" , "purge" , "cards" , id ],
			[ "files" , "rename" , file.id , "no.txt" ],
			[ "files" , "delete" , file.id ],
		] ) expect( await use( frame , kind , name , ...given ) , `${kind}.${name}` ).toBe( "in_the_past" );
		const code = ( work , ...given ) => frame.evaluate( `( ${work} )( ...${JSON.stringify( given )} ).then( () => "fine" , ( error ) => error.code )` );
		expect( await code( ( id ) => host.files.put( "cards" , id , new Blob( [ "x" ] ) , { name: "x.txt" } ) , id ) ).toBe( "in_the_past" );
		const saves = { requests: [ { verb: "docs.create" , input: { collection: "cards" , data: { title: "No" } } } ] };
		expect( await code( ( input ) => host.call( "lambdas/docs" , input ) , saves ) ).toBe( "in_the_past" );
		expect( await code( ( input , id ) => host.call( "lambdas/docs" , input , { docs: [ { collection: "cards" , ids: [ id ] , change: true } ] } ) , saves , id ) ).toBe( "in_the_past" );
		await press( owner );
		await expect( said( owner ) ).toContainText( "nothing can be changed" );
		expect( calls.map( ( { verb } ) => verb ).filter( ( verb ) => /create|set|put|batch|delete|undo|call|start|purge|restore|rename/.test( verb ) ) ).toEqual( [] );

		// Another page of the app would be there too. Whoever leaves sees how it is now.
		await owner.locator( "#past-leave" ).click();
		await expect( past( owner ) ).toBeHidden();
		await owner.waitForFunction( () => !Frame.old && Frame.port );
		frame = await frameOf( owner );
		expect( await use( frame , "docs" , "get" , "cards" , other ) ).toMatchObject( { data: { title: "Later" } } );
		expect( await use( frame , "docs" , "get" , "cards" , id ) ).toBe( "not_found" );

		// The way back, with the question before it.
		await look( owner , "Add milk" );
		await owner.locator( "#past-back" ).click();
		await expect( owner.locator( "#ask-text" ) ).toContainText( "change back to how they were" );
		await owner.locator( "#ask-yes" ).click();
		await expect( said( owner ) ).toContainText( "Back at" );
		const now = async ( id ) => ( await ask( owner , "docs.get" , { collection: "cards" , ids: [ id ] } ) ).items.map( ( { data } ) => data.title );
		expect( [ await now( id ) , await now( other ) ] ).toEqual( [ [ "Milk" ] , [] ] );
		expect( ( await ask( owner , "files.list" , { collection: "cards" , doc: id } ) ).items ).toEqual( [] );
		await said( owner ).getByRole( "button" , { name: "Undo" } ).click();
		await expect.poll( () => now( other ) ).toEqual( [ "Later" ] );
		expect( await now( id ) ).toEqual( [] );
		await open( owner );
		await expect( rowOf( owner , "Went back to" ).first() ).toBeVisible();
	} );

	test( "the list of what was done" , async ( { owner } ) => {
		const frame = await openTest( owner );
		const [ id , other ] = [ newId() , newId() ];
		await use( frame , "docs" , "create" , "cards" , { title: "Tea" } , { id } );
		await use( frame , "docs" , "create" , "cards" , { title: "Cake" } , { id: other } );
		await use( frame , "docs" , "set" , "cards" , id , { title: "Coffee" } );
		await press( owner );
		await frame.evaluate( () => host.showHistory() ).catch( () => {} );
		// The page that was asked can be gone by then, because the undo loads it again.
		if ( !await panel( owner ).waitFor( { timeout: 5000 } ).then( () => true , () => false ) ) await open( owner );
		const names = panel( owner ).locator( ".shell-row strong" );
		await expect( names.nth( 0 ) ).toHaveText( "Undone: Coffee" );
		await expect( names.nth( 1 ) ).toHaveText( "Coffee" );
		await expect( rowOf( owner , "Coffee" ).nth( 1 ) ).toContainText( "undone since" );
		await rowOf( owner , "Coffee" ).nth( 1 ).getByRole( "button" , { name: /^Only this/ } ).click();
		await expect( names ).toHaveText( [ "Undone: Coffee" , "Coffee" , "Tea" ] );
		await panel( owner ).getByRole( "button" , { name: "Everything" } ).click();
		await expect( names.nth( 2 ) ).toHaveText( "Cake" );
		await panel( owner ).locator( "input[type=date]" ).fill( "2020-01-01" );
		await expect( panel( owner ) ).toContainText( "Nothing was done here yet." );
	} );
}
