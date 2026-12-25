// What undo and redo do is the same for docs that the host can read and for those that it
// cannot.
import { another , callsOf , expect , frameOf , signIn , test } from "./fixtures.js";
import { get as getFile , newId , openTest , put } from "./files.js";
import { randomly } from "./random.js";
import { use } from "./trash.js";

const said = ( page ) => page.locator( "#manage-said .host-message" );

// press uses the button in the bar and waits until it is done.
export async function press( page , direction = "undo" ) {
	await page.locator( `#bar-${direction}` ).click();
	await page.evaluate( () => Undo.turn );
}

// ask uses a verb as the page that is open does. The frame is another one after an undo.
export const ask = ( page , verb , input ) => page.evaluate( async ( [ verb , input ] ) => {
	const { result , error } = await Page.answer( Page.current , { verb , input } , () => {} , new AbortController().signal );
	return error ? error.code : JSON.parse( JSON.stringify( result ) );
} , [ verb , input ] );

// stateOf gives the data of all docs that a test made, by their ID.
const stateOf = async ( page , prefix ) => {
	const { items } = await ask( page , "docs.list" , { collection: "cards" , limit: 500 } );
	return Object.fromEntries( items.filter( ( { id } ) => id.startsWith( prefix ) ).map( ( { id , data } ) => [ id , data ] ).sort() );
};

// change makes up one change of one of five docs.
export function change( random , prefix , state ) {
	const id = `${prefix}-${random( 5 )}`;
	const input = { collection: "cards" , id };
	const pick = ( ...all ) => all[ random( all.length ) ];
	const field = pick( "a" , "b" , "/deep/one" , "/deep/two" );
	if ( !state[ id ] ) return { verb: "docs.set" , input: { ...input , fields: { title: `T${random( 9 )}` , n: random( 99 ) , l: [ 1 , 2 ] } , create: true } };
	const kinds = [
		{ verb: "docs.set" , input: { ...input , fields: { [ field ]: pick( 1.5 , "x" , null , [ 1 ] ) , title: `T${random( 9 )}` } } },
		{ verb: "docs.replace" , input: { ...input , data: { title: `R${random( 9 )}` , n: random( 9 ) , l: [ random( 3 ) ] } } },
		{ verb: "docs.remove" , input: { ...input , fields: [ field ] } },
		{ verb: "docs.add_to_number" , input: { ...input , field: "n" , by: pick( 0.1 , -3 , 7 ) } },
		{ verb: "docs.add_to_list" , input: { ...input , field: "l" , items: [ random( 3 ) , random( 3 ) ] } },
		{ verb: "docs.remove_from_list" , input: { ...input , field: "l" , items: [ random( 3 ) ] } },
		{ verb: "docs.delete" , input },
	];
	return kinds[ random( kinds.length ) ];
}

export function testUndo( { isReadable } ) {
	test( "what two browsers did goes back to the start, and again to the end" , async ( { owner , browser , host } ) => {
		test.setTimeout( 90_000 );
		await openTest( owner );
		await another( browser , async ( page ) => {
			await signIn( page , await host.link() );
			await openTest( page , host.address );
			const prefix = newId();
			const random = randomly( 7 );
			const states = [ {} ];
			for ( let left = 40; left > 0; left-- ) {
				const { verb , input } = change( random , prefix , states.at( -1 ) );
				const from = random( 2 ) ? owner : page;
				// Some of them are one step of two changes.
				if ( left % 9 === 0 ) await ask( from , "docs.batch" , { changes: [ { verb , input } , { verb: "docs.create" , input: { collection: "cards" , id: `${prefix}-x${left}` , data: { title: "Both" } } } ] } );
				else await ask( from , verb , input );
				const state = await stateOf( from , prefix );
				// A change that changes nothing is no step.
				if ( JSON.stringify( state ) !== JSON.stringify( states.at( -1 ) ) ) states.push( state );
			}
			expect( states.length ).toBeGreaterThan( 25 );
			const go = async ( direction , wanted ) => {
				const from = random( 2 ) ? owner : page;
				expect( await from.evaluate( ( direction ) => Undo.press( direction ) , direction ) , await said( from ).textContent() ).toBe( true );
				expect( await stateOf( from , prefix ) ).toEqual( wanted );
			};
			for ( const state of states.slice( 0 , -1 ).reverse() ) await go( "undo" , state );
			for ( const state of states.slice( 1 ) ) await go( "redo" , state );
			expect( await page.evaluate( () => Undo.press( "redo" ) ) ).toBe( false );
			await expect( said( page ) ).toContainText( "There is nothing to redo" );
		} );
	} );

	test( "a clash in one of three docs" , async ( { owner } ) => {
		const frame = await openTest( owner );
		const ids = [ newId() , newId() , newId() ];
		for ( const id of ids ) await use( frame , "docs" , "create" , "cards" , { title: "Milk" , n: 1 } , { id } );
		await frame.evaluate( ( ids ) => host.group( "Count up" , async () => { for ( const id of ids ) await host.docs.set( "cards" , id , { n: 2 } ); } ) , ids );
		const numbers = async () => ( await ask( owner , "docs.get" , { collection: "cards" , ids } ) ).items.map( ( { data } ) => data.n );
		// A lambda that said it did something outside cannot be undone. What it saved stays.
		await frame.evaluate( ( id ) => host.call( "lambdas/docs" , { requests: [ { verb: "run.outside" , input: {} } , { verb: "docs.set" , input: { collection: "cards" , id , fields: { n: 9 } } } ] } , { docs: [ { collection: "cards" , ids: [ id ] , change: true } ] } ) , ids[ 1 ] );
		await press( owner );
		await expect( said( owner ) ).toContainText( "cannot be taken back" );
		expect( await numbers() ).toEqual( [ 2 , 9 , 2 ] );
		// What came before that is next.
		const done = owner.evaluate( () => Undo.press( "undo" ) );
		await expect( owner.locator( "#ask-text" ) ).toContainText( "Milk" );
		await owner.locator( "#ask-no" ).click();
		expect( await done ).toBe( false );
		expect( await numbers() ).toEqual( [ 2 , 9 , 2 ] );
		await owner.locator( "#bar-undo" ).click();
		await owner.locator( "#ask-yes" ).click();
		await expect( said( owner ) ).toContainText( "Undone: Count up" );
		expect( await numbers() ).toEqual( [ 1 , 9 , 1 ] );
		await press( owner , "redo" );
		expect( await numbers() ).toEqual( [ 2 , 9 , 2 ] );
		// The next change has nothing to do with that, and what the page says of it is seen.
		await use( await frameOf( owner ) , "docs" , "create" , "cards" , { title: "New" } , { id: newId() } );
		await expect( said( owner ) ).toBeHidden( { timeout: 1000 } );
	} );

	test( "files are taken back too" , async ( { owner } ) => {
		const frame = await openTest( owner );
		const id = newId();
		await use( frame , "docs" , "create" , "cards" , { title: "Milk" } , { id } );
		const file = await put( frame , id , "Kept" , { name: "one.txt" } );
		await use( frame , "files" , "rename" , file.id , "two.txt" );
		await use( frame , "files" , "delete" , file.id );
		const names = async () => ( await ask( owner , "files.list" , { collection: "cards" , doc: id } ) ).items.map( ( { name } ) => name );
		const wanted = [ [] , [ "one.txt" ] , [ "two.txt" ] , [] ];
		for ( const one of wanted.slice( 0 , -1 ).reverse() ) {
			await press( owner );
			expect( await names() ).toEqual( one );
		}
		for ( const one of wanted.slice( 1 , -1 ) ) {
			await press( owner , "redo" );
			expect( await names() ).toEqual( one );
		}
		expect( ( await getFile( await frameOf( owner ) , file.id ) ).text ).toBe( "Kept" );
	} );

	test( "the page is loaded again where it was, unless it listens" , async ( { owner } ) => {
		let frame = await openTest( owner );
		const id = newId();
		await use( frame , "docs" , "create" , "cards" , { title: "Milk" } , { id } );
		await frame.evaluate( () => host.go( "/lists/7" ) );
		await use( frame , "docs" , "set" , "cards" , id , { title: "Bread" } );
		await frame.evaluate( () => host.go( "/" ) );
		await frame.evaluate( () => {
			window.isOld = true;
			window.heard = null;
		} );
		await press( owner );
		await expect( said( owner ) ).toContainText( "Undone: Bread" );
		await expect( owner ).toHaveURL( "/test/lists/7" );
		await expect( owner.locator( "iframe" ) ).toHaveCount( 1 );
		frame = await frameOf( owner );
		expect( await frame.evaluate( () => [ window.isOld , host.view ] ) ).toEqual( [ undefined , "/lists/7" ] );
		expect( ( await use( frame , "docs" , "get" , "cards" , id ) ).data ).toEqual( { title: "Milk" } );

		await frame.evaluate( () => {
			window.isOld = true;
			host.onChange( ( docs ) => { window.heard = docs; } );
		} );
		await said( owner ).getByRole( "button" , { name: "Redo" } ).click();
		await expect.poll( () => frame.evaluate( () => window.heard ) ).toEqual( [ { collection: "cards" , id , deleted: false } ] );
		expect( await frame.evaluate( () => window.isOld ) ).toBe( true );
		expect( ( await use( frame , "docs" , "get" , "cards" , id ) ).data ).toEqual( { title: "Bread" } );
	} );

	test( "where the page is scrolled to and the focus stay" , async ( { owner } ) => {
		let frame = await openTest( owner );
		// The page draws this each time, a moment after it is ready.
		await owner.route( "**/js/view.js" , ( route ) => route.fulfill( { contentType: "text/javascript" , body: `
			export function show() {}
			setTimeout( () => {
				document.body.insertAdjacentHTML( "beforeend" , "<div id=box>" + "<p>One<br>Two</p>".repeat( 200 ) + "</div><button>First</button><button>Second</button>" );
				document.body.append( document.createElement( "hr" ) );
			} , 200 );` , headers: { "Access-Control-Allow-Origin": "*" } } ) );
		await owner.reload();
		frame = await frameOf( owner );
		const id = newId();
		await use( frame , "docs" , "create" , "cards" , { title: "Milk" } , { id } );
		await frame.locator( "button" , { hasText: "Second" } ).focus();
		// The stylesheet has the browser go there slowly, and then it is still on its way.
		await frame.evaluate( () => scrollTo( { top: 3000 , behavior: "instant" } ) );
		// What still gets its size above moves it a little.
		await owner.waitForTimeout( 500 );
		const place = await frame.evaluate( () => Math.round( scrollY ) );
		expect( Math.abs( place - 3000 ) ).toBeLessThan( 20 );
		await owner.evaluate( () => Undo.press( "undo" ) );
		frame = await frameOf( owner );
		await expect.poll( () => frame.evaluate( () => [ Math.round( scrollY ) , document.activeElement.textContent ] ) ).toEqual( [ place , "Second" ] );
		// What comes above it a moment later does not move it.
		await frame.evaluate( () => { document.body.insertAdjacentHTML( "afterbegin" , "<div style='height: 150px'></div>" ); } );
		await expect.poll( () => frame.evaluate( () => Math.round( scrollY ) ) ).toBe( place );
		// Whoever scrolls on is left alone.
		await frame.evaluate( () => {
			dispatchEvent( new WheelEvent( "wheel" ) );
			scrollTo( { top: 100 , behavior: "instant" } );
		} );
		await owner.waitForTimeout( 200 );
		expect( await frame.evaluate( () => scrollY ) ).toBe( 100 );
	} );

	test( "quick changes of one field are one step, and steps on the screen have their place" , async ( { owner } ) => {
		const frame = await openTest( owner );
		const id = newId();
		await use( frame , "docs" , "create" , "cards" , { title: "Milk" } , { id } );
		await frame.evaluate( () => { host.onChange( () => {} ); } );
		await frame.evaluate( async ( id ) => {
			window.did = [];
			for ( const title of [ "M" , "Mi" , "Mil" ] ) await host.docs.set( "cards" , id , { title } );
			await host.steps.add( { label: "Pick a card" , undo: () => did.push( "undo" ) , redo: () => did.push( "redo" ) } );
			await host.docs.set( "cards" , id , { done: true } );
		} , id );
		const now = async () => [ ( await ask( owner , "docs.get" , { collection: "cards" , id } ) ).data , await frame.evaluate( () => window.did.join() ) ];
		const wanted = [
			[ { title: "Mil" } , "" ],
			[ { title: "Mil" } , "undo" ],
			[ { title: "Milk" } , "undo" ],
		];
		for ( const one of wanted ) {
			expect( await frame.evaluate( () => host.undo() ) ).toBe( true );
			expect( await now() ).toEqual( one );
		}
		for ( const one of [ [ { title: "Mil" } , "undo" ] , [ { title: "Mil" } , "undo,redo" ] , [ { title: "Mil" , done: true } , "undo,redo" ] ] ) {
			expect( await frame.evaluate( () => host.redo() ) ).toBe( true );
			expect( await now() ).toEqual( one );
		}
		expect( await frame.evaluate( async () => [ await host.canUndo( "docs.delete" ) , await host.canUndo( "docs.purge" ) ] ) ).toEqual( [ true , false ] );
	} );

	test( "the keys, in a field and outside of one" , async ( { owner } ) => {
		const frame = await openTest( owner );
		const id = newId();
		await use( frame , "docs" , "create" , "cards" , { title: "Milk" } , { id } );
		await frame.evaluate( () => {
			host.onChange( () => {} );
			document.body.insertAdjacentHTML( "beforeend" , "<input id=field><button id=other>x</button>" );
		} );
		await frame.locator( "#field" ).focus();
		await owner.keyboard.type( "abc" );
		await owner.keyboard.press( "ControlOrMeta+z" );
		await owner.evaluate( () => Undo.turn );
		expect( await ask( owner , "docs.get" , { collection: "cards" , id } ) ).toMatchObject( { data: { title: "Milk" } } );
		await frame.locator( "#other" ).focus();
		await owner.keyboard.press( "ControlOrMeta+z" );
		await expect.poll( () => ask( owner , "docs.get" , { collection: "cards" , id } ) ).toBe( "not_found" );
		await owner.keyboard.press( "ControlOrMeta+Shift+z" );
		await expect.poll( () => ask( owner , "docs.get" , { collection: "cards" , id } ) ).toMatchObject( { data: { title: "Milk" } } );
	} );

	test( "what the host hears of it" , async ( { owner } ) => {
		const frame = await openTest( owner );
		const id = newId();
		await use( frame , "docs" , "create" , "cards" , { title: "Marked milk" } , { id } );
		const calls = await callsOf( owner );
		await frame.evaluate( ( id ) => host.group( "Marked label" , () => host.docs.set( "cards" , id , { title: "Marked bread" } ) ) , id );
		await press( owner );
		await expect( said( owner ) ).toContainText( "Undone: Marked label" );
		await press( owner , "redo" );
		expect( calls.some( ( { verb } ) => verb.startsWith( "actions." ) ) ).toBe( true );
		expect( JSON.stringify( calls ).includes( "Marked" ) ).toBe( isReadable );
	} );
}
