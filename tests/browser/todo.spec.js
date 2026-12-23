// The small TodoBoard of test-apps/.
import { breakCalls , callsOf , expect , frameOf , mendCalls , openBoard , test } from "./fixtures.js";

const SIZES = { computer: { width: 1280 , height: 800 } , phone: { width: 375 , height: 667 } };

const listOf = ( frame , id ) => frame.locator( `.list[data-list="${id}"]` );
const titles = ( frame , id ) => listOf( frame , id ).locator( ".face-title" );
const panelOf = ( frame ) => frame.locator( "#panel" );
const docs = ( frame ) => frame.evaluate( () => host.docs.list( "cards" ).then( ( all ) => all.map( ( doc ) => doc.data ) ) );

async function reload( page ) {
	await page.reload();
	return frameOf( page );
}

for ( const [ name , size ] of Object.entries( SIZES ) ) {
	test.describe( `on a ${name}` , () => {
		test.use( { viewport: size } );

		test( "add, edit and tick off a card" , async ( { owner } ) => {
			let { frame } = await openBoard( owner );
			const field = frame.getByRole( "textbox" , { name: "Add a card to To do" } );
			await field.fill( "Milk" );
			await field.press( "Enter" );
			await expect( field ).toBeFocused();
			await field.fill( "Bread" );
			await field.press( "Enter" );
			await expect( titles( frame , "todo" ) ).toHaveText( [ "Milk" , "Bread" ] );
			await expect( listOf( frame , "todo" ).locator( ".list-count" ) ).toHaveText( "2" );

			const tick = frame.getByRole( "button" , { name: "Done: Milk" } );
			await tick.click();
			await expect( tick ).toHaveAttribute( "aria-pressed" , "true" );

			await frame.getByRole( "button" , { name: "Bread" , exact: true } ).click();
			await expect( owner ).toHaveURL( /\/todo\/card\/[0-9a-f]{24}$/ );
			await frame.getByLabel( "Title" ).fill( "Rye bread" );
			await frame.getByLabel( "Note" ).fill( "Two\nloaves" );
			await frame.getByRole( "button" , { name: "Close" , exact: true } ).click();
			await expect( panelOf( frame ) ).toBeHidden();
			await expect( owner ).toHaveURL( "/todo" );

			await expect.poll( async () => ( await docs( frame ) ).find( ( card ) => card.title === "Rye bread" )?.note ).toBe( "Two\nloaves" );
			frame = await reload( owner );
			await expect( titles( frame , "todo" ) ).toHaveText( [ "Milk" , "Rye bread" ] );
			await expect( frame.getByRole( "button" , { name: "Done: Milk" } ) ).toHaveAttribute( "aria-pressed" , "true" );
		} );

		test( "move a card by dragging it" , async ( { owner } ) => {
			let { frame } = await openBoard( owner , [ { title: "Milk" } , { title: "Bread" } , { title: "Eggs" , list: "doing" } ] );
			await drag( owner , titles( frame , "todo" ).first() , titles( frame , "todo" ).last() );
			await expect( titles( frame , "todo" ) ).toHaveText( [ "Bread" , "Milk" ] );
			if ( name === "computer" ) {
				await drag( owner , titles( frame , "todo" ).last() , titles( frame , "doing" ).last() );
				await expect( titles( frame , "doing" ) ).toHaveText( [ /Milk|Eggs/ , /Milk|Eggs/ ] );
				await expect( titles( frame , "todo" ) ).toHaveText( [ "Bread" ] );
			}
			const before = await titles( frame , "doing" ).allTextContents();
			await saved( frame );
			frame = await reload( owner );
			await expect( titles( frame , "doing" ) ).toHaveText( before );
			await expect( titles( frame , "todo" ) ).toHaveText( name === "computer" ? [ "Bread" ] : [ "Bread" , "Milk" ] );
		} );

		test( "sort a list" , async ( { owner } ) => {
			let { frame } = await openBoard( owner , [ { title: "pears" , done: true } , { title: "Apples" } , { title: "milk" } , { title: "Aa" , list: "done" } ] );
			const sort = async ( by ) => {
				await listOf( frame , "todo" ).locator( "summary" ).click();
				await frame.getByRole( "button" , { name: by } ).click();
			};
			await sort( "By title" );
			await expect( titles( frame , "todo" ) ).toHaveText( [ "Apples" , "milk" , "pears" ] );
			await frame.getByRole( "button" , { name: "Done: Apples" } ).click();
			await sort( "Finished last" );
			await expect( titles( frame , "todo" ) ).toHaveText( [ "milk" , "Apples" , "pears" ] );
			frame = await reload( owner );
			await expect( titles( frame , "todo" ) ).toHaveText( [ "milk" , "Apples" , "pears" ] );
			await expect( titles( frame , "done" ) ).toHaveText( [ "Aa" ] );
		} );
	} );
}

// saved waits until the last change is written.
async function saved( frame ) {
	const order = () => frame.evaluate( async () => {
		const seen = [ ...document.querySelectorAll( ".list" ) ].map( ( list ) => [ list.dataset.list , [ ...list.querySelectorAll( ".face" ) ].map( ( face ) => face.dataset.card ) ] );
		const all = ( await host.docs.list( "cards" ) ).sort( ( a , b ) => a.data.order - b.data.order );
		return seen.every( ( [ list , ids ] ) => all.filter( ( doc ) => doc.data.list === list ).map( ( doc ) => doc.id ).join() === ids.join() );
	} );
	await expect.poll( order ).toBe( true );
}

const handleBeside = async ( title ) => {
	const box = await title.locator( "xpath=.." ).locator( ".face-handle" ).boundingBox();
	return { x: box.x + box.width / 2 , y: box.y + box.height / 2 };
};

// The points of a drag from one card to just past the middle of another.
async function pathOf( from , to ) {
	const start = await handleBeside( from );
	const box = await to.locator( "xpath=.." ).boundingBox();
	const end = { x: box.x + box.width - 20 , y: box.y + box.height * 0.8 };
	return Array.from( { length: 21 } , ( _ , step ) => ( { x: start.x + ( end.x - start.x ) * step / 20 , y: start.y + ( end.y - start.y ) * step / 20 } ) );
}

async function drag( page , from , to ) {
	const points = await pathOf( from , to );
	await page.mouse.move( points[ 0 ].x , points[ 0 ].y );
	await page.mouse.down();
	for ( const { x , y } of points ) {
		await page.mouse.move( x , y );
		await page.waitForTimeout( 15 );
	}
	await page.waitForTimeout( 200 );
	await page.mouse.up();
}

test.describe( "by touch" , () => {
	test.use( { viewport: SIZES.phone , hasTouch: true } );

	test( "a card is dragged to the next list" , async ( { owner , browserName } ) => {
		test.skip( browserName !== "chromium" , "Playwright makes real touches only in Chromium" );
		const { frame } = await openBoard( owner , [ { title: "Milk" } , { title: "Bread" } , { title: "Eggs" , list: "doing" } ] );
		const devtools = await owner.context().newCDPSession( owner );
		const touch = ( type , points ) => devtools.send( "Input.dispatchTouchEvent" , { type , touchPoints: points } );
		const start = await handleBeside( titles( frame , "todo" ).first() );
		await touch( "touchStart" , [ start ] );
		for ( let step = 1; step <= 10; step++ ) await touch( "touchMove" , [ { x: start.x + step * 3 , y: start.y + step } ] );
		// Held at the edge, the next list comes along.
		const eggs = titles( frame , "doing" ).first();
		await expect.poll( async () => {
			await touch( "touchMove" , [ { x: 368 + Math.random() , y: start.y + 10 } ] );
			return ( await eggs.boundingBox() ).x;
		} , { intervals: [ 30 ] } ).toBeLessThan( 100 );
		const box = await eggs.boundingBox();
		for ( let step = 0; step < 10; step++ ) {
			await touch( "touchMove" , [ { x: 180 , y: box.y + box.height * 0.8 + step / 2 } ] );
			await owner.waitForTimeout( 20 );
		}
		await touch( "touchEnd" , [] );
		await expect( titles( frame , "todo" ) ).toHaveText( [ "Bread" ] );
		await expect( titles( frame , "doing" ) ).toHaveCount( 2 );
		await saved( frame );
	} );
} );

test( "the panel moves and deletes a card" , async ( { owner } ) => {
	let { frame } = await openBoard( owner , [ { title: "Milk" } , { title: "Eggs" , list: "doing" } ] , "/card/ID" );
	await frame.getByLabel( "List" , { exact: true } ).selectOption( "Doing" );
	await expect( titles( frame , "doing" ) ).toHaveText( [ "Eggs" , "Milk" ] );
	await frame.getByRole( "button" , { name: "Delete card" } ).click();
	await frame.getByRole( "button" , { name: "Keep" } ).click();
	await expect( frame.getByRole( "button" , { name: "Delete card" } ) ).toBeFocused();
	await frame.getByRole( "button" , { name: "Delete card" } ).click();
	await frame.getByRole( "button" , { name: "Delete" , exact: true } ).click();
	await expect( panelOf( frame ) ).toBeHidden();
	await expect( owner ).toHaveURL( "/todo" );
	await expect( titles( frame , "doing" ) ).toHaveText( [ "Eggs" ] );
	await saved( frame );
	frame = await reload( owner );
	await expect( titles( frame , "doing" ) ).toHaveText( [ "Eggs" ] );
} );

test( "back and Escape close the panel and keep what was typed" , async ( { owner } ) => {
	const { frame } = await openBoard( owner , [ { title: "Milk" } ] );
	await titles( frame , "todo" ).click();
	await frame.getByLabel( "Title" ).fill( "Oat milk" );
	await owner.goBack();
	await expect( panelOf( frame ) ).toBeHidden();
	await expect( owner ).toHaveURL( "/todo" );
	await expect( titles( frame , "todo" ) ).toHaveText( [ "Oat milk" ] );
	await owner.goForward();
	await expect( frame.getByLabel( "Title" ) ).toHaveValue( "Oat milk" );
	// A title cannot be empty.
	await frame.getByLabel( "Title" ).fill( " " );
	await frame.getByLabel( "Note" ).fill( "Two" );
	await owner.keyboard.press( "Escape" );
	await expect( panelOf( frame ) ).toBeHidden();
	await expect( owner ).toHaveURL( "/todo" );
	await expect.poll( () => docs( frame ) ).toEqual( [ { title: "Oat milk" , note: "Two" , list: "todo" , order: 1024 , done: false } ] );
} );

test( "all of a long title shows in the panel, and it stays one line" , async ( { owner } ) => {
	const long = "A title that is much longer than one line of the panel ".repeat( 3 ).trim();
	const { frame } = await openBoard( owner , [ { title: long } ] );
	await titles( frame , "todo" ).click();
	const field = frame.getByLabel( "Title" , { exact: true } );
	await expect( field ).toHaveValue( long );
	expect( await field.evaluate( ( one ) => one.scrollHeight - one.clientHeight ) ).toBeLessThanOrEqual( 1 );
	await field.fill( "Milk\n  and bread\n" );
	await field.press( "Enter" );
	await expect( panelOf( frame ) ).toBeHidden();
	await expect.poll( async () => ( await docs( frame ) )[ 0 ].title ).toBe( "Milk and bread" );
} );

test( "closing the panel undoes the step that opened it" , async ( { owner } ) => {
	const { ids } = await openBoard( owner , [ { title: "Milk" } , { title: "Bread" } ] );
	await owner.goto( "/" );
	await owner.getByRole( "link" , { name: "Todo" } ).click();
	let frame = await frameOf( owner );
	for ( const title of [ "Milk" , "Bread" ] ) {
		await frame.getByRole( "button" , { name: title , exact: true } ).click();
		await expect( owner ).toHaveURL( /card/ );
		await frame.getByRole( "button" , { name: "Close" , exact: true } ).click();
		await expect( owner ).toHaveURL( "/todo" );
	}
	// Opened and closed at once, the address ends at the board as well.
	await frame.evaluate( () => {
		document.querySelector( ".face-title" ).click();
		document.getElementById( "panel-close" ).click();
		document.querySelector( ".face-title" ).click();
		document.getElementById( "panel-close" ).click();
	} );
	await frame.evaluate( () => host.go( "/" ) );
	await expect( owner ).toHaveURL( "/todo" );
	await expect( panelOf( frame ) ).toBeHidden();
	await owner.goBack();
	await expect( owner ).toHaveURL( "/" );

	// The address of a card was opened by itself, so there is no step to undo.
	await owner.goto( `/todo/card/${ids[ 0 ]}` );
	frame = await frameOf( owner );
	await owner.keyboard.press( "Escape" );
	await expect( owner ).toHaveURL( "/todo" );
	await owner.goBack();
	await expect( owner ).toHaveURL( "/" );
} );

test( "the address of a card opens it in another tab" , async ( { owner , context } ) => {
	const { frame } = await openBoard( owner , [ { title: "Milk" } , { title: "Bread" } ] , "/card/ID" );
	await expect( frame.getByLabel( "Title" ) ).toHaveValue( "Milk" );
	const copy = await context.newPage();
	await copy.goto( owner.url() );
	const other = await frameOf( copy );
	await expect( other.getByLabel( "Title" ) ).toHaveValue( "Milk" );

	await copy.goto( "/todo/card/none" );
	const missing = await frameOf( copy );
	await expect( missing.getByText( "This card is not here any more." ) ).toBeVisible();
	await expect( missing.getByLabel( "Title" ) ).toBeHidden();
	await missing.getByRole( "button" , { name: "Show the board" } ).click();
	await expect( copy ).toHaveURL( "/todo" );
	await expect( panelOf( missing ) ).toBeHidden();
} );

test( "a title that is HTML is shown as text" , async ( { owner } ) => {
	const title = "<img src=x onerror=alert(1)><b>Milk</b>";
	const { frame } = await openBoard( owner , [ { title } ] );
	await expect( titles( frame , "todo" ) ).toHaveText( [ title ] );
	await expect( frame.locator( "#lists img, #lists b" ) ).toHaveCount( 0 );
} );

test( "a card that is not saved goes away again, with a message" , async ( { owner } ) => {
	const { frame } = await openBoard( owner , [ { title: "Milk" } ] );
	await breakCalls( owner , "^docs\\.(put|batch)$" );
	const field = frame.getByRole( "textbox" , { name: "Add a card to To do" } );
	await field.fill( "Bread" );
	await field.press( "Enter" );
	await expect( frame.getByRole( "alert" ) ).toContainText( "That was not saved." );
	await expect( titles( frame , "todo" ) ).toHaveText( [ "Milk" ] );
	await frame.getByRole( "button" , { name: "Close message" } ).click();

	// In the panel the message can be pressed too.
	await titles( frame , "todo" ).click();
	await frame.getByLabel( "Done" , { exact: true } ).check();
	await expect( frame.getByRole( "alert" ) ).toContainText( "That was not saved." );
	await expect( frame.getByLabel( "Done" , { exact: true } ) ).not.toBeChecked();
	await frame.getByRole( "button" , { name: "Close message" } ).click();
	await expect( frame.getByRole( "alert" ) ).toBeHidden();
} );

test( "nothing is made of a card that was never saved" , async ( { owner } ) => {
	const { frame } = await openBoard( owner , [ { title: "Milk" } ] );
	await owner.route( "**/_host/sealed" , ( route ) => route.abort() );
	const field = frame.getByRole( "textbox" , { name: "Add a card to To do" } );
	await field.fill( "Bread" );
	await field.press( "Enter" );
	await expect( frame.getByRole( "alert" ) ).toContainText( "That was not saved, and the board cannot be read" );
	await expect( titles( frame , "todo" ) ).toHaveText( [ "Milk" , "Bread" ] );
	await owner.unroute( "**/_host/sealed" );
	await frame.getByRole( "button" , { name: "Done: Bread" } ).click();
	await expect( titles( frame , "todo" ) ).toHaveText( [ "Milk" ] );
	await expect( frame.getByRole( "alert" ) ).toContainText( "That was not saved. The board shows" );
	expect( ( await docs( frame ) ).map( ( card ) => card.title ) ).toEqual( [ "Milk" ] );
} );

test( "the message goes away once the board is read again" , async ( { owner } ) => {
	const { frame } = await openBoard( owner , [ { title: "Milk" } ] );
	const comeBack = () => frame.evaluate( () => document.dispatchEvent( new Event( "visibilitychange" ) ) );
	await owner.route( "**/_host/sealed" , ( route ) => route.abort() );
	await comeBack();
	await expect( frame.getByRole( "alert" ) ).toContainText( "cannot be read" );
	await owner.unroute( "**/_host/sealed" );
	await comeBack();
	await expect( frame.getByRole( "alert" ) ).toBeHidden();
} );

test( "a board that cannot be read can be tried again" , async ( { owner } ) => {
	await openBoard( owner , [ { title: "Milk" } ] );
	await breakCalls( owner , "^docs\\." );
	await owner.goto( "/todo" );
	const frame = owner.frameLocator( "#frame-place iframe" );
	await expect( frame.getByRole( "alert" ) ).toContainText( "cannot be read" );
	await mendCalls( owner );
	await frame.getByRole( "button" , { name: "Try again" } ).click();
	await expect( frame.locator( ".face-title" ) ).toHaveText( [ "Milk" ] );
} );

test( "a list is numbered again when there is no room between two cards" , async ( { owner } ) => {
	const { frame } = await openBoard( owner , [ { title: "Milk" , order: 1 } , { title: "Bread" , order: 1.0000001 } , { title: "Eggs" , order: 5 } ] );
	const calls = await callsOf( owner );
	await drag( owner , titles( frame , "todo" ).last() , titles( frame , "todo" ).nth( 1 ) );
	await expect( titles( frame , "todo" ) ).toHaveText( [ "Milk" , "Eggs" , "Bread" ] );
	await saved( frame );
	expect( calls.filter( ( call ) => call.verb === "docs.batch" ) ).toHaveLength( 1 );
	expect( ( await docs( frame ) ).map( ( card ) => [ card.title , card.order ] ).sort() ).toEqual( [ [ "Bread" , 3072 ] , [ "Eggs" , 2048 ] , [ "Milk" , 1024 ] ] );
} );

test( "a change made elsewhere shows when the tab comes back, and stays" , async ( { owner } ) => {
	const { frame , ids } = await openBoard( owner , [ { title: "Milk" } ] , "/card/ID" );
	await frame.getByLabel( "Title" ).focus();
	await frame.evaluate( async ( id ) => {
		await host.docs.set( "cards" , id , { title: "Oat milk" , list: "doing" } );
		document.dispatchEvent( new Event( "visibilitychange" ) );
	} , ids[ 0 ] );
	await expect( titles( frame , "doing" ) ).toHaveText( [ "Oat milk" ] );
	// The field was only looked at, so closing the panel writes nothing.
	const calls = await callsOf( owner );
	await owner.keyboard.press( "Escape" );
	await expect( owner ).toHaveURL( "/todo" );
	expect( calls ).toEqual( [] );
} );

test.describe( "search" , () => {
	const CARDS = [
		{ title: "Éclairs from the bakery" },
		{ title: "Milk" , note: "The BAKERY has it too" },
		{ title: "Eggs" },
		{ title: "Bread" , list: "doing" , note: "bake it" },
		{ title: "Soap" , list: "done" },
	];
	const fieldOf = ( frame ) => frame.getByRole( "textbox" , { name: "Find cards" } );
	const all = ( frame ) => frame.locator( ".face-title" );
	const found = ( frame ) => frame.locator( "#search-found" );

	test( "it finds words in titles and notes, and is emptied" , async ( { owner } ) => {
		const { frame } = await openBoard( owner , CARDS );
		const field = fieldOf( frame );
		const cross = frame.getByRole( "button" , { name: "Show all cards" } );
		for ( const [ text , titles ] of [
			[ "bak" , [ CARDS[ 0 ].title , "Milk" , "Bread" ] ],
			[ "bakery" , [ CARDS[ 0 ].title , "Milk" ] ],
			[ "eclair" , [ CARDS[ 0 ].title ] ],
			[ "  ÉCLAIR   bak " , [ CARDS[ 0 ].title ] ],
			// Only the start of a word counts.
			[ "akery" , [] ],
		] ) {
			await field.fill( text );
			await expect( found( frame ) ).toHaveText( `Found: ${titles.length}` );
			await expect( all( frame ) ).toHaveText( titles );
		}
		await field.fill( "bakery" );
		await expect( listOf( frame , "todo" ).locator( ".list-count" ) ).toHaveText( "2" );
		await field.press( "Escape" );
		await expect( field ).toHaveValue( "" );
		await expect( all( frame ) ).toHaveCount( 5 );
		await expect( found( frame ) ).toHaveText( "" );
		await expect( cross ).toBeHidden();
		await field.fill( "soap" );
		await expect( all( frame ) ).toHaveText( [ "Soap" ] );
		await cross.click();
		await expect( all( frame ) ).toHaveCount( 5 );
		await expect( field ).toBeFocused();
	} );

	test( "cards change during a search, and are not dragged" , async ( { owner } ) => {
		const { frame } = await openBoard( owner , CARDS );
		await fieldOf( frame ).fill( "bakery" );
		await expect( all( frame ) ).toHaveCount( 2 );
		await expect( frame.locator( ".face-handle" ).first() ).toBeHidden();
		await drag( owner , titles( frame , "todo" ).first() , titles( frame , "todo" ).last() );
		await expect( titles( frame , "todo" ) ).toHaveText( [ CARDS[ 0 ].title , "Milk" ] );

		// The panel moves a card, behind all the cards there and not only those shown.
		await frame.getByRole( "button" , { name: "Milk" , exact: true } ).click();
		await frame.getByLabel( "List" , { exact: true } ).selectOption( { label: "Done" } );
		await frame.getByRole( "button" , { name: "Close" , exact: true } ).click();
		await expect( titles( frame , "done" ) ).toHaveText( [ "Milk" ] );
		await frame.getByRole( "button" , { name: "Done: Milk" } ).click();
		await expect( frame.getByRole( "button" , { name: "Done: Milk" } ) ).toHaveAttribute( "aria-pressed" , "true" );

		// One that no longer has the words goes.
		await frame.getByRole( "button" , { name: "Milk" , exact: true } ).click();
		await frame.getByLabel( "Note" ).fill( "" );
		await frame.getByRole( "button" , { name: "Close" , exact: true } ).click();
		await expect( all( frame ) ).toHaveText( [ CARDS[ 0 ].title ] );

		// A new card is always seen.
		const add = frame.getByRole( "textbox" , { name: "Add a card to Doing" } );
		await add.fill( "Butter" );
		await add.press( "Enter" );
		await expect( fieldOf( frame ) ).toHaveValue( "" );
		await expect( titles( frame , "doing" ) ).toHaveText( [ "Bread" , "Butter" ] );
		await expect( titles( frame , "done" ) ).toHaveText( [ "Soap" , "Milk" ] );
		await saved( frame );
		await drag( owner , titles( frame , "doing" ).first() , titles( frame , "doing" ).last() );
		await expect( titles( frame , "doing" ) ).toHaveText( [ "Butter" , "Bread" ] );
	} );

	test( "a search that fails says so, and can be tried again" , async ( { owner } ) => {
		const { frame } = await openBoard( owner , CARDS );
		await breakCalls( owner , "^docs\\." );
		await fieldOf( frame ).fill( "soap" );
		await expect( frame.locator( "#message" ) ).toContainText( "could not be searched" );
		await mendCalls( owner );
		await frame.getByRole( "button" , { name: "Try again" } ).click();
		await expect( all( frame ) ).toHaveText( [ "Soap" ] );
		await expect( frame.locator( "#message" ) ).toBeHidden();
	} );

	test.describe( "on a phone" , () => {
		test.use( { viewport: SIZES.phone } );

		test( "the first list with a card that was found comes into view" , async ( { owner } ) => {
			const { frame } = await openBoard( owner , CARDS );
			await fieldOf( frame ).fill( "soap" );
			await expect( all( frame ) ).toHaveText( [ "Soap" ] );
			await expect.poll( async () => ( await all( frame ).boundingBox() ).x ).toBeLessThan( SIZES.phone.width / 2 );
		} );
	} );
} );
