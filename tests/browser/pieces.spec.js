// The ready-made pieces, in a page as an app would use them, and the main tasks of the host with
// the keyboard alone.
import { mkdir , mkdtemp , rm , writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect , frameOf , signIn , test } from "./fixtures.js";
import { checkOf , LONG , SIZES } from "./fits.js";
import { TestHost } from "./host.js";

// openPieces puts the pieces into the page of the tests, with some HTML.
async function openPieces( owner , html ) {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await frame.evaluate( async ( html ) => {
		const put = ( tag , values ) => new Promise( ( resolve ) => {
			const element = Object.assign( document.createElement( tag ) , values );
			element.addEventListener( "load" , resolve );
			document.head.append( element );
		});
		await Promise.all( [ put( "link" , { rel: "stylesheet" , href: "/_host/lib/pieces.css" } ) , put( "script" , { src: "/_host/lib/pieces.js" } ) ] );
		const main = document.createElement( "main" );
		main.innerHTML = html;
		document.body.replaceChildren( main );
	} , html );
	return frame;
}

const LISTS = `
	<div class="d-flex gap-3">
		<host-list id="one" group="cards" aria-label="To do"><div>Milk</div><div>Eggs</div><div>Bread</div><div data-fixed><button class="btn btn-primary">Add</button></div></host-list>
		<host-list id="two" group="cards" aria-label="Done"><div>Tea</div></host-list>
		<host-list id="three" aria-label="Alone" across class="d-flex"><div>A</div><div>B</div></host-list>
	</div>`;

const ALL = `
	<host-tabs aria-label="Parts"><div><button>One</button><button>Two</button></div><div>First</div><div>Second</div></host-tabs>
	<host-menu><button class="btn btn-primary">More</button><div><button>Copy</button><button>Delete</button></div></host-menu>
	${LISTS}
	<host-field><label>Name</label><input><div data-help>As others see it.</div></host-field>
	<host-field error="This is not a day."><label>Day</label><host-date></host-date></host-field>
	<host-field><label>Kind</label><select><option>A</option></select></host-field>
	<host-file collection="cards" doc="x" multiple></host-file>
	<host-state state="empty"></host-state>
	<host-state state="loading"></host-state>
	<host-state state="error"></host-state>
	<host-message></host-message>
	<host-dialog id="dialog"><h2>Rename</h2><p>Text</p><button class="btn btn-primary" data-close="yes">Yes</button></host-dialog>
	<host-panel id="panel"><h2>Card</h2><p>Text</p><button class="btn btn-primary">Save</button></host-panel>`;

for ( const [ name , { touch , ...viewport } ] of Object.entries( SIZES ) ) {
	test.describe( `on ${name}` , () => {
		test.use( { viewport , hasTouch: touch , isMobile: ( { browserName } , use ) => use( touch && browserName !== "firefox" ) } );

		test( "every piece fits, and everyone can use it" , async ( { owner } , info ) => {
			const frame = await openPieces( owner , ALL );
			const check = checkOf( owner , info , touch , { menu: "[role=menu]" , also: "[role=tab], host-list > div" } );
			await expect( frame.getByText( "Loading" ) ).toBeVisible();
			await check( "all" );
			await frame.getByRole( "button" , { name: "More" } ).click();
			await check( "menu" );
			await owner.keyboard.press( "Escape" );
			await frame.getByRole( "button" , { name: "Move Eggs" } ).click();
			await check( "move" );
			await owner.keyboard.press( "Escape" );
			await frame.evaluate( ( long ) => { document.querySelector( "host-message" ).show( `${long} is deleted` , { button: "Undo" } ); } , LONG );
			await check( "message" );
			await frame.evaluate( () => { document.querySelector( "#dialog" ).show(); } );
			await check( "dialog" );
			await owner.keyboard.press( "Escape" );
			await frame.evaluate( () => { document.querySelector( "#panel" ).show(); } );
			await check( "panel" );
		});
	});
}

const texts = ( frame , id ) => frame.evaluate( ( id ) => document.getElementById( id ).items.map( ( item ) => item.firstChild.textContent ) , id );

test( "a dialog keeps the focus, closes with Escape and gives the focus back" , async ( { owner , browserName } ) => {
	test.skip( browserName === "webkit" , "Safari leaves out buttons with Tab, unless its settings say otherwise." );
	const frame = await openPieces( owner , `<button id="from">From</button>${ALL}` );
	await frame.locator( "#from" ).focus();
	const answer = frame.evaluate( () => document.querySelector( "#dialog" ).show() );
	await expect( frame.getByRole( "dialog" , { name: "Rename" } ) ).toBeVisible();
	await expect( frame.getByRole( "heading" , { name: "Rename" } ) ).toBeFocused();
	await owner.keyboard.press( "Tab" );
	await expect( frame.getByRole( "button" , { name: "Yes" } ) ).toBeFocused();
	// Tab goes round in it, and never out of it.
	for ( const key of [ "Tab" , "Tab" , "Shift+Tab" , "Shift+Tab" ] ) {
		await owner.keyboard.press( key );
		await expect( frame.getByRole( "button" , { name: "Yes" } ) , key ).toBeFocused();
	}
	await owner.keyboard.press( "Enter" );
	expect( await answer ).toBe( "yes" );
	await expect( frame.locator( "#from" ) ).toBeFocused();
	// However often it is opened and closed, whoever waits gets an answer.
	for ( let time = 0; time < 3; time++ ) {
		const answer = frame.evaluate( () => document.querySelector( "#dialog" ).show().then( ( said ) => said ?? "none" ) );
		await expect( frame.locator( "#dialog" ) ).toHaveAttribute( "open" , "" );
		await owner.keyboard.press( "Escape" );
		expect( await answer ).toBe( "none" );
	}
	await expect( frame.locator( "#from" ) ).toBeFocused();
});

test( "a panel can have an address, and back closes it" , async ( { owner } ) => {
	const frame = await openPieces( owner , ALL );
	const panel = frame.locator( "#panel" );
	const show = ( view ) => frame.evaluate( ( view ) => { document.querySelector( "#panel" ).show( view ); } , view );
	await show( "/card/1" );
	await expect( owner ).toHaveURL( "/test/card/1" );
	await frame.getByRole( "button" , { name: "Close" } ).click();
	await expect( owner ).toHaveURL( "/test" );
	await expect( panel ).toBeHidden();
	await show( "/card/1" );
	await expect( owner ).toHaveURL( "/test/card/1" );
	await show( "/card/2" );
	await expect( owner ).toHaveURL( "/test/card/2" );
	await expect( panel ).toBeVisible();
	await owner.keyboard.press( "Escape" );
	await expect( panel ).toBeHidden();
	await expect( owner ).toHaveURL( "/test" );
	await show( "/card/3" );
	await expect( owner ).toHaveURL( "/test/card/3" );
	await owner.evaluate( () => history.back() );
	await expect( panel ).toBeHidden();
	await expect.poll( () => frame.evaluate( () => host.view ) ).not.toBe( "/card/3" );
});

test( "tabs work with the arrow keys, and only the open one is in the Tab order" , async ( { owner } ) => {
	const frame = await openPieces( owner , ALL );
	const tab = ( name ) => frame.getByRole( "tab" , { name } );
	await frame.evaluate( () => { window.heard = []; document.querySelector( "host-tabs" ).addEventListener( "change" , ( { detail } ) => heard.push( detail ) ); } );
	await tab( "One" ).focus();
	await owner.keyboard.press( "ArrowRight" );
	await expect( tab( "Two" ) ).toBeFocused();
	await expect( frame.getByRole( "tabpanel" , { name: "Two" } ) ).toHaveText( "Second" );
	await expect( frame.getByText( "First" , { exact: true } ) ).toBeHidden();
	expect( await tab( "One" ).getAttribute( "tabindex" ) ).toBe( "-1" );
	await owner.keyboard.press( "ArrowRight" );
	await owner.keyboard.press( "End" );
	await expect( tab( "Two" ) ).toHaveAttribute( "aria-selected" , "true" );
	expect( await frame.evaluate( () => heard ) ).toEqual( [ 1 , 0 , 1 ] );
});

test( "items of a list move with the menu alone, and each move is said" , async ( { owner } ) => {
	const frame = await openPieces( owner , LISTS );
	const move = async ( item , way ) => {
		await frame.getByRole( "button" , { name: `Move ${item}` , exact: true } ).focus();
		await owner.keyboard.press( "Enter" );
		await frame.getByRole( "menuitem" , { name: way , exact: true } ).focus();
		await owner.keyboard.press( "Enter" );
	};
	await move( "Milk" , "Move down" );
	expect( await texts( frame , "one" ) ).toEqual( [ "Eggs" , "Milk" , "Bread" ] );
	await expect( owner.locator( "#announced" ) ).toHaveText( "Milk moved, 2 of 3" );
	await expect( frame.getByRole( "button" , { name: "Move Milk" } ) ).toBeFocused();
	await move( "Bread" , "Move to the top" );
	await move( "Eggs" , "Move down" );
	expect( await texts( frame , "one" ) ).toEqual( [ "Bread" , "Milk" , "Eggs" ] );
	await move( "Bread" , "Move to the bottom" );
	await move( "Bread" , "Move to the top" );
	// What is fixed stays behind them.
	expect( await frame.evaluate( () => document.getElementById( "one" ).lastElementChild.textContent ) ).toBe( "Add" );
	await move( "Milk" , "Move to Done" );
	expect( [ await texts( frame , "one" ) , await texts( frame , "two" ) ] ).toEqual( [ [ "Bread" , "Eggs" ] , [ "Tea" , "Milk" ] ] );
	await expect( owner.locator( "#announced" ) ).toHaveText( "Milk moved to Done, 2 of 2" );
	await move( "B" , "Move left" );
	expect( await texts( frame , "three" ) ).toEqual( [ "B" , "A" ] );
	// A list without a group has no others, and a page can say no.
	await frame.getByRole( "button" , { name: "Move A" , exact: true } ).click();
	expect( await frame.getByRole( "menuitem" ).allTextContents() ).toEqual( [ "Move left" ] );
	await owner.keyboard.press( "Escape" );
	await frame.evaluate( () => document.addEventListener( "move" , ( event ) => { window.asked = [ event.detail.to.id , event.detail.before?.firstChild.textContent ?? null ]; event.preventDefault(); } ) );
	await move( "Eggs" , "Move up" );
	expect( [ await texts( frame , "one" ) , await frame.evaluate( () => asked ) ] ).toEqual( [ [ "Bread" , "Eggs" ] , [ "one" , "Bread" ] ] );
	// Nothing can be moved in a list that is disabled.
	await frame.evaluate( () => { document.getElementById( "one" ).setAttribute( "disabled" , "" ); } );
	await expect( frame.getByRole( "button" , { name: "Move Eggs" } ) ).toBeHidden();
	const eggs = await frame.locator( "#one > *" , { hasText: "Eggs" } ).boundingBox();
	await owner.mouse.move( eggs.x + 5 , eggs.y + 5 );
	await owner.mouse.down();
	await owner.mouse.move( eggs.x + 5 , eggs.y - 40 , { steps: 5 } );
	await owner.waitForTimeout( 100 );
	await expect( frame.locator( ".host-list-picture" ) ).toHaveCount( 0 );
	await owner.mouse.up();
	await frame.evaluate( () => { document.getElementById( "one" ).removeAttribute( "disabled" ); } );
	// One that is added later has the menu too.
	await frame.evaluate( () => { document.getElementById( "two" ).append( Object.assign( document.createElement( "div" ) , { textContent: "Late" } ) ); } );
	await expect( frame.getByRole( "button" , { name: "Move Late" } ) ).toBeVisible();
});

test( "items of a list can be dragged with the mouse" , async ( { owner } ) => {
	const frame = await openPieces( owner , LISTS );
	const at = async ( text , part = 0.5 ) => {
		const box = await frame.getByText( text , { exact: true } ).boundingBox();
		return [ box.x + 5 , box.y + box.height * part ];
	};
	const drag = async ( from , to , end = () => owner.mouse.up() ) => {
		await owner.mouse.move( ...from );
		await owner.mouse.down();
		await owner.mouse.move( from[ 0 ] + 4 , from[ 1 ] + 10 , { steps: 3 } );
		await owner.mouse.move( ...to , { steps: 5 } );
		// It is marked with the next picture.
		await expect( frame.locator( ".host-list-mark" ) ).toBeVisible();
		await owner.waitForTimeout( 100 );
		await end();
	};
	await drag( await at( "Milk" ) , await at( "Bread" , 0.9 ) );
	expect( await texts( frame , "one" ) ).toEqual( [ "Eggs" , "Bread" , "Milk" ] );
	await drag( await at( "Milk" ) , await at( "Tea" , 0.1 ) );
	expect( [ await texts( frame , "one" ) , await texts( frame , "two" ) ] ).toEqual( [ [ "Eggs" , "Bread" ] , [ "Milk" , "Tea" ] ] );
	await drag( await at( "Milk" ) , await at( "Eggs" , 0.1 ) , () => owner.keyboard.press( "Escape" ) );
	await owner.mouse.up();
	expect( await texts( frame , "two" ) ).toEqual( [ "Milk" , "Tea" ] );
	expect( await frame.locator( ".host-list-picture, .host-list-mark, [data-piece-moving]" ).count() ).toBe( 0 );
});

test.describe( "with a finger" , () => {
	test.use( { hasTouch: true , viewport: { width: 390 , height: 664 } } );

	test( "a long press moves an item, and a quick one scrolls" , async ( { owner , browserName } ) => {
		test.skip( browserName !== "chromium" , "Only Chromium can be told where a finger is." );
		const frame = await openPieces( owner , LISTS );
		const client = await owner.context().newCDPSession( owner );
		const touch = ( type , point ) => client.send( "Input.dispatchTouchEvent" , { type , touchPoints: point ? [ { x: point[ 0 ] , y: point[ 1 ] } ] : [] } );
		const at = async ( text , part ) => {
			const box = await frame.getByText( text , { exact: true } ).boundingBox();
			return [ box.x + 5 , box.y + box.height * part ];
		};
		const drag = async ( wait ) => {
			const [ from , to ] = [ await at( "Milk" , 0.5 ) , await at( "Bread" , 0.9 ) ];
			await touch( "touchStart" , from );
			await owner.waitForTimeout( wait );
			for ( let step = 1; step <= 5; step++ ) await touch( "touchMove" , [ to[ 0 ] , from[ 1 ] + ( to[ 1 ] - from[ 1 ] ) * step / 5 ] );
			await owner.waitForTimeout( 100 );
			await touch( "touchEnd" );
		};
		await drag( 0 );
		expect( await texts( frame , "one" ) ).toEqual( [ "Milk" , "Eggs" , "Bread" ] );
		await drag( 600 );
		expect( await texts( frame , "one" ) ).toEqual( [ "Eggs" , "Bread" , "Milk" ] );
	});
});

test( "a field has its label, its help and its error" , async ( { owner } ) => {
	const frame = await openPieces( owner , ALL );
	const name = frame.getByLabel( "Name" );
	await expect( name ).toHaveAccessibleDescription( "As others see it." );
	await frame.evaluate( () => { document.querySelector( "host-field" ).error = "A name is missing."; } );
	await expect( name ).toHaveAccessibleDescription( "A name is missing. As others see it." );
	await expect( name ).toHaveAttribute( "aria-invalid" , "true" );
	await frame.evaluate( () => { document.querySelector( "host-field" ).error = ""; } );
	await expect( name ).not.toHaveAttribute( "aria-invalid" );
	await expect( frame.getByLabel( "Day" ) ).toHaveAccessibleDescription( "This is not a day." );
});

test( "a date has a value as in RFC 3339" , async ( { owner } ) => {
	const frame = await openPieces( owner , `<host-date id="day" aria-label="Day"></host-date><host-date id="both" kind="datetime" value="2026-12-24T08:30:00Z"></host-date><host-date id="time" kind="time" value="09:30"></host-date>` );
	const value = ( id ) => frame.evaluate( ( id ) => document.getElementById( id ).value , id );
	expect( [ await value( "day" ) , await value( "both" ) , await value( "time" ) ] ).toEqual( [ null , "2026-12-24T08:30:00Z" , "09:30" ] );
	await frame.locator( "#day input" ).fill( "2027-01-02" );
	expect( await value( "day" ) ).toBe( "2027-01-02" );
	await frame.locator( "#both input" ).fill( "2027-01-02T12:00" );
	expect( Date.parse( await value( "both" ) ) ).toBe( await frame.evaluate( () => new Date( 2027 , 0 , 2 , 12 ).getTime() ) );
});

test( "a file is attached, stopped, and tried again" , async ( { owner } ) => {
	const frame = await openPieces( owner , `<host-file collection="cards"></host-file>` );
	const files = () => frame.evaluate( () => host.files.list( "cards" , document.querySelector( "host-file" ).getAttribute( "doc" ) ).then( ( all ) => all.map( ( { name } ) => name ) ) );
	await frame.evaluate( async () => {
		const { id } = await host.docs.create( "cards" , { title: "With files" } );
		const place = document.querySelector( "host-file" );
		place.setAttribute( "doc" , id );
		window.made = [];
		place.addEventListener( "done" , ( { detail } ) => made.push( detail.name ) );
	});
	const choose = ( name , size ) => frame.locator( "host-file input" ).setInputFiles( { name , mimeType: "text/plain" , buffer: Buffer.alloc( size , "a" ) } );
	await choose( "small.txt" , 10 );
	await expect.poll( () => frame.evaluate( () => made ) ).toEqual( [ "small.txt" ] );
	await expect( frame.locator( ".host-file-row" ) ).toHaveCount( 0 );
	// Each piece waits until the test has pressed Cancel.
	await owner.evaluate( () => {
		const { ask } = Files;
		window.pass = null;
		const wait = new Promise( ( resolve ) => { window.pass = resolve; } );
		Files.ask = async function ( page , verb , ...rest ) {
			if ( verb === "files.send" ) await wait;
			return ask.call( this , page , verb , ...rest );
		};
	});
	await choose( "large.txt" , 9_000_000 );
	await frame.getByRole( "button" , { name: "Cancel large.txt" } ).click();
	await owner.evaluate( () => pass() );
	await expect( frame.locator( ".host-file-row" ) ).toHaveCount( 0 );
	expect( await files() ).toEqual( [ "small.txt" ] );
	await frame.evaluate( () => {
		const place = document.querySelector( "host-file" );
		let tried = 0;
		place.send = async ( { name } ) => { if ( tried++ === 0 ) throw new Error( "The disk is full." ); return { name }; };
	});
	await choose( "again.txt" , 10 );
	await expect( frame.getByText( "The disk is full." ) ).toBeVisible();
	await frame.getByRole( "button" , { name: "Try again" } ).click();
	await expect.poll( () => frame.evaluate( () => made ) ).toEqual( [ "small.txt" , "again.txt" ] );
});

test( "a message goes away by itself, but not from under the pointer" , async ( { owner } ) => {
	const frame = await openPieces( owner , ALL );
	await frame.evaluate( () => {
		const Message = customElements.get( "host-message" );
		Object.assign( Message , { STAYS: 600 , AFTER: 300 } );
		window.undone = 0;
		window.say = () => document.querySelector( "host-message" ).show( "Deleted." , { button: "Undo" , run: () => { undone++; } } );
		say();
	});
	const box = frame.locator( ".host-message" );
	await expect( box ).toBeVisible();
	await expect( owner.locator( "#announced" ) ).toHaveText( "Deleted." );
	await expect( box ).toHaveCount( 0 );
	await frame.evaluate( () => say() );
	await box.hover();
	await owner.waitForTimeout( 1000 );
	await expect( box ).toBeVisible();
	await owner.mouse.move( 5 , 60 );
	await expect( box ).toHaveCount( 0 );
	await frame.evaluate( () => say() );
	await frame.getByRole( "button" , { name: "Undo" } ).click();
	expect( await frame.evaluate( () => undone ) ).toBe( 1 );
	// Over a dialog it can be pressed too.
	await frame.evaluate( () => { document.querySelector( "#dialog" ).show(); say(); } );
	await frame.getByRole( "button" , { name: "Undo" } ).click();
	expect( await frame.evaluate( () => undone ) ).toBe( 2 );
});

test( "a state stands in for what is not there" , async ( { owner } ) => {
	const frame = await openPieces( owner , `<host-state><p>Content</p><p data-state="empty">No cards yet.</p></host-state>` );
	const set = ( state ) => frame.evaluate( ( state ) => { document.querySelector( "host-state" ).state = state; } , state );
	const seen = () => frame.evaluate( () => document.querySelector( "host-state" ).innerText.trim().split( /\n+/ ) );
	expect( await seen() ).toEqual( [ "Content" ] );
	await set( "empty" );
	expect( await seen() ).toEqual( [ "No cards yet." ] );
	await set( "loading" );
	await expect( frame.getByText( "Loading" ) ).toBeVisible();
	await frame.evaluate( () => {
		const place = document.querySelector( "host-state" );
		place.addEventListener( "retry" , () => { place.state = ""; } );
		place.fail( new Error( "No connection." ) );
	});
	expect( await seen() ).toEqual( [ "No connection." , "Try again" ] );
	await frame.getByRole( "button" , { name: "Try again" } ).click();
	expect( await seen() ).toEqual( [ "Content" ] );
});

// The main tasks, with the keyboard alone.

// tabTo presses Tab until something has the focus, as someone without a mouse does.
async function tabTo( page , target ) {
	for ( let pressed = 0; pressed < 80; pressed++ ) {
		if ( await target.evaluate( ( element ) => element === document.activeElement ).catch( () => false ) ) return;
		await page.keyboard.press( "Tab" );
	}
	throw new Error( `Tab never reaches ${target}` );
}

async function pressOn( page , target , key = "Enter" ) {
	await target.waitFor();
	await expect( target ).toBeEnabled();
	await tabTo( page , target );
	await page.keyboard.press( key );
}

// Nobody types this fast, so it waits until the buttons do something.
async function enter( page ) {
	await expect( page.locator( "button[data-rests]" ) ).toHaveCount( 0 );
	await page.keyboard.press( "Enter" );
}

test.describe( "with the keyboard alone" , () => {
	test.skip( ( { browserName } ) => browserName === "webkit" , "Safari leaves out buttons with Tab, unless its settings say otherwise." );

	test( "setting up, signing in and removing a device" , async ( { browser , fresh } ) => {
		const context = await browser.newContext( { baseURL: fresh.address } );
		const page = await context.newPage();
		await page.goto( await fresh.link() );
		await pressOn( page , page.locator( "#sign-in-button" ) );
		await page.locator( "#setup-name" ).waitFor();
		await tabTo( page , page.locator( "#setup-name" ) );
		await page.keyboard.type( "Ada" );
		await tabTo( page , page.locator( "#setup-instance" ) );
		await page.keyboard.press( "ControlOrMeta+a" );
		await page.keyboard.type( "Home" );
		await enter( page );
		await pressOn( page , page.locator( "#recovery-saved" ) );
		await pressOn( page , page.locator( "#passkey-later" ) );
		await page.locator( "#keys-code input" ).waitFor();
		await tabTo( page , page.locator( "#keys-code input" ) );
		await page.keyboard.type( await fresh.saveKeys() );
		await enter( page );
		await page.locator( "#home-empty" ).waitFor();

		const second = await browser.newContext( { baseURL: fresh.address } );
		const other = await second.newPage();
		await other.goto( await fresh.link() );
		await pressOn( other , other.locator( "#sign-in-button" ) );
		await other.locator( "#bar" ).waitFor();

		await pressOn( page , page.locator( "#bar-menu" ) );
		await page.keyboard.press( "End" );
		await page.keyboard.press( "Enter" );
		await expect( page ).toHaveURL( "/_host/account" );
		const remove = page.locator( "#devices-list button" , { hasText: /^(Remove|Press again)/ } ).first();
		const rows = page.locator( "#devices-list li" );
		await remove.waitFor();
		const before = await rows.count();
		await pressOn( page , remove );
		await page.keyboard.press( "Enter" );
		await expect( rows ).toHaveCount( before - 1 );
		await other.reload();
		await expect( other.locator( "#screen-removed" ) ).toBeVisible();
		await context.close();
		await second.close();
	});

	test( "adding an app" , async ( { owner } ) => {
		const body = owner.locator( "#manage-body" );
		await pressOn( owner , owner.locator( "#bar-menu" ) );
		await owner.keyboard.press( "s" );
		await owner.keyboard.press( "Enter" );
		await expect( owner ).toHaveURL( "/_host/apps" );
		await pressOn( owner , body.getByRole( "button" , { name: "Add an app" } ) );
		await body.getByLabel( "Name" ).waitFor();
		const tab = body.getByRole( "tab" , { name: "Form" } );
		await tabTo( owner , tab );
		await owner.keyboard.press( "ArrowRight" );
		await expect( body.getByRole( "tab" , { name: "Text" } ) ).toHaveAttribute( "aria-selected" , "true" );
		await tabTo( owner , body.locator( "textarea" ) );
		await owner.keyboard.type( "name: By keys\nslug: by-keys\npages: {/: test/pages/start}\ninstances: [home]\n" );
		await pressOn( owner , body.getByRole( "button" , { name: "Save" , exact: true } ) );
		await expect( body.locator( "button.shell-row" , { hasText: "By keys" } ) ).toBeVisible();
	});

	test( "going back to an older release" , async ( { browser } ) => {
		const folder = await mkdtemp( path.join( tmpdir() , "repo-" ) );
		const write = ( text ) => writeFile( path.join( folder , "pages/own/index.html" ) , `<p>${text}</p>` );
		await mkdir( path.join( folder , "pages/own" ) , { recursive: true } );
		await write( "First" );
		const host = await TestHost.start( { more: { name: "own" , folder } } );
		const context = await browser.newContext( { baseURL: host.address } );
		try {
			const page = await context.newPage();
			await signIn( page , await host.link() );
			const body = page.locator( "#manage-body" );
			await write( "Second" );
			await page.goto( "/_host/repos" );
			await pressOn( page , body.getByRole( "button" , { name: "Look for new commits" } ) );
			await expect( page.locator( "#manage-said" ) ).toHaveText( "Everything is up to date." , { timeout: 30_000 } );
			const own = body.locator( "button.shell-row" , { hasText: "own/pages/own" } );
			const before = await own.innerText();
			await pressOn( page , own );
			await pressOn( page , body.getByRole( "button" , { name: "Go back" } ).first() );
			await expect( page.locator( "#manage-said" ) ).toContainText( "Done" , { timeout: 30_000 } );
			expect( await own.innerText() ).not.toBe( before );
		} finally {
			await context.close();
			await host.stop();
			await rm( folder , { recursive: true } );
		}
	});
});

test( "two texts are put together and nothing of them is lost" , async ( { owner } ) => {
	await owner.goto( "/notes" );
	const frame = await frameOf( owner );
	const merge = ( ...texts ) => frame.evaluate( ( texts ) => host.mergeText( ...texts ) , texts );
	const cases = [
		[ "a b c" , "a b c" , "a x c" , "a x c" ],
		[ "a b c" , "a y c" , "a b c" , "a y c" ],
		[ "one two three four" , "ONE two three four" , "one two three FOUR" , "ONE two three FOUR" ],
		// Both went on at the same place.
		[ "Buy" , "Buy milk" , "Buy bread" , "Buy bread milk" ],
		[ "Buy mi" , "Buy milk" , "Buy mi and bread" , "Buy milk and bread" ],
		[ "" , "mine" , "theirs" , "theirs mine" ],
		[ "a\nb\n" , "a\nmine\nb\n" , "a\nb\ntheirs\n" , "a\nmine\nb\ntheirs\n" ],
		// One wrote something else altogether, and the other one a word more.
		[ "from another device" , "typed here" , "again from another device" , "again from another device typed here" ],
		[ "old text" , "old text and more" , "new" , "new and more" ],
		// What one of them deleted is gone, unless the other one changed it.
		[ "keep drop" , "keep" , "keep drop" , "keep" ],
	];
	for ( const [ before , mine , theirs , both ] of cases ) expect( await merge( before , mine , theirs ) , JSON.stringify( [ before , mine , theirs ] ) ).toBe( both );
	// At random, every new word of both is in it, also in one so long that lines are compared.
	const lost = await frame.evaluate( () => {
		const bad = [];
		for ( let turn = 0; turn < 300; turn++ ) {
			const words = Array.from( { length: turn % 50 === 0 ? 4000 : turn % 12 } , ( _ , at ) => `w${at}` );
			const change = ( name ) => {
				const own = [ ...words ];
				for ( let n = 0; n < 4; n++ ) own.splice( Math.floor( Math.random() * ( own.length + 1 ) ) , Math.floor( Math.random() * 2 ) , `${name}${n}` );
				return own;
			};
			const [ mine , theirs ] = [ change( "m" ) , change( "t" ) ];
			const both = host.mergeText( words.join( " " ) , mine.join( " " ) , theirs.join( " " ) ).split( /\s+/ );
			for ( const word of [ ...mine , ...theirs ] ) if ( !word.startsWith( "w" ) && !both.includes( word ) ) bad.push( [ words.length , word ] );
		}
		return bad;
	});
	expect( lost ).toEqual( [] );
});
