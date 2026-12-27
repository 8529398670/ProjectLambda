// Themes, shortcuts and the bar.
import { callsOf , expect , frameOf , fromMenu , linkOf , signIn , test } from "./fixtures.js";

const colorOf = ( where , name ) => where.evaluate( ( name ) => getComputedStyle( document.documentElement ).getPropertyValue( name ).trim() , name );
const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );

async function choose( page , name ) {
	await page.goto( "/_host/look" );
	await button( page , name ).click();
	await expect( button( page , name ) ).toHaveAttribute( "aria-pressed" , "true" );
	await expect( button( page , name ) ).toBeEnabled();
}

// openTest opens the page of the tests and gives it two shortcuts, which write down that they ran.
async function openTest( page ) {
	await page.goto( "/test" );
	const frame = await frameOf( page );
	await frame.evaluate( async () => {
		window.ran = [];
		for ( const [ id , keys ] of [ [ "add" , "n" ] , [ "search" , [ "/" , "Mod+j" ] ] ] ) await host.shortcuts.add( { id , keys , run: () => ran.push( id ) } );
		const field = document.createElement( "input" );
		field.id = "field";
		document.body.append( field );
	} );
	return frame;
}

const ran = ( frame ) => frame.evaluate( () => ran.splice( 0 ) );
const mod = ( page ) => page.evaluate( () => Strokes.isMac ? "Meta" : "Control" );
const list = ( page ) => page.locator( "#shortcuts" );
const row = ( page , id ) => page.locator( `[data-shortcut="${id}"]` );

test( "every color of every built-in theme stands out, and each theme has a name" , async ( { owner } ) => {
	const found = await owner.evaluate( () => Themes.BUILT_IN.map( ( theme ) => [ theme.id , Themes.check( theme ).length , Themes.name( theme ) !== "" ] ) );
	expect( found ).toHaveLength( 11 );
	expect( found.filter( ( [ , close , hasName ] ) => close > 0 || !hasName ) ).toEqual( [] );
	// Each of them is one that the check would find.
	expect( await owner.evaluate( () => Themes.check( { mode: "light" , accent: "#777777" , second: "#777777" , background: "#000000" , surface: "#ffffff" } ).length ) ).toBeGreaterThan( 5 );
} );

test( "the stylesheet has the colors of the usual theme" , async ( { owner } ) => {
	const found = await owner.evaluate( () => {
		const root = document.documentElement;
		const colors = Object.entries( Themes.colors( Themes.BUILT_IN[ 0 ] ) );
		root.removeAttribute( "style" );
		return colors.map( ( [ name , color ] ) => [ name , color , getComputedStyle( root ).getPropertyValue( `--host-${name.replaceAll( "_" , "-" )}` ).trim() ] );
	} );
	expect( found.filter( ( [ , want , is ] ) => want !== is ) ).toEqual( [] );
} );

test( "a theme that is chosen in one browser is there in another, and in a page" , async ( { owner , browser , host } ) => {
	await choose( owner , "Midnight" );
	expect( await colorOf( owner , "--host-background" ) ).toBe( await owner.evaluate( () => Themes.colors( Themes.find( "midnight" ) ).background ) );
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	const seen = await frame.evaluate( () => [ host.theme.mode , host.theme.colors.text , getComputedStyle( document.body ).color , document.documentElement.dataset.bsTheme ] );
	expect( seen.slice( 0 , 1 ) ).toEqual( [ "dark" ] );
	expect( seen[ 3 ] ).toBe( "dark" );
	const [ , ...parts ] = /^#(..)(..)(..)$/.exec( seen[ 1 ] );
	expect( seen[ 2 ] ).toBe( `rgb(${parts.map( ( part ) => parseInt( part , 16 ) ).join( ", " )})` );

	const context = await browser.newContext( { baseURL: host.address } );
	const other = await context.newPage();
	await signIn( other , await linkOf( owner , host ) );
	await expect.poll( () => colorOf( other , "--host-accent" ) ).toBe( "#8c7cff" );
	await choose( other , "Default" );
	// The first browser gets it the next time that it asks who is there.
	await owner.goto( "/" );
	await owner.locator( ".shell-app" ).first().waitFor();
	expect( await colorOf( owner , "--host-accent" ) ).toBe( "#1f5fd6" );
	await context.close();
} );

test( "a change reaches a page that is open, and another tab" , async ( { owner , context } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await frame.evaluate( () => { window.heard = []; host.onTheme( ( { mode } ) => heard.push( mode ) ); } );
	const tab = await context.newPage();
	await choose( tab , "Slate" );
	await expect.poll( () => frame.evaluate( () => heard ) ).toEqual( [ "dark" ] );
	expect( await colorOf( frame , "--host-accent" ) ).toBe( "#4fb3a9" );
	await choose( tab , "Default" );
	await expect.poll( () => frame.evaluate( () => [ heard , document.documentElement.dataset.bsTheme ] ) ).toEqual( [ [ "dark" , "light" ] , undefined ] );
} );

for ( const [ start , wait ] of [ [ "fast" , 0 ] , [ "slow" , 1600 ] ] ) {
	test( `a page never shows another theme's background, at a ${start} start` , async ( { owner } ) => {
		await choose( owner , "Midnight" );
		await owner.goto( "/" );
		// The stylesheet is there at once, and the library comes later.
		await owner.route( "**/_host/lib/host.js" , async ( route ) => {
			await new Promise( ( resolve ) => { setTimeout( resolve , wait ); } );
			await route.continue();
		} );
		await owner.locator( ".shell-app" , { hasText: "Test" } ).first().waitFor();
		// A corner that is empty on both screens.
		const { width , height } = owner.viewportSize();
		const corner = () => owner.screenshot( { clip: { x: width - 12 , y: height - 12 , width: 4 , height: 4 } } );
		const right = await corner();
		await owner.getByRole( "link" , { name: "Test" , exact: true } ).click();
		const pictures = [];
		const isStarted = () => owner.frames().some( ( frame ) => frame.parentFrame() ) && owner.frames().at( -1 ).evaluate( () => document.documentElement.dataset.started === "yes" ).catch( () => false );
		let left = 3;
		while ( left > 0 ) {
			pictures.push( await corner() );
			if ( await Promise.race( [ isStarted() , new Promise( ( resolve ) => { setTimeout( resolve , 30 , false ); } ) ] ) ) left--;
		}
		expect( pictures.filter( ( picture ) => !picture.equals( right ) ) ).toHaveLength( 0 );
		await expect( owner.locator( "iframe" ) ).not.toHaveClass( /is-covered/ );
		await owner.unroute( "**/_host/lib/host.js" );
		await choose( owner , "Default" );
	} );
}

test( "the shell has its colors before anyone is known" , async ( { owner } ) => {
	await choose( owner , "Cerise" );
	let release;
	const released = new Promise( ( resolve ) => { release = resolve; } );
	// The browser has the texts of the shell itself, unless it keeps nothing.
	await owner.evaluate( () => SavedPages.forget() );
	await owner.route( "**/language.json*" , async ( route ) => { await released; await route.continue(); } );
	await owner.goto( "/" , { waitUntil: "commit" } );
	await expect.poll( () => colorOf( owner , "--host-accent" ) ).toBe( "#f06595" );
	expect( await owner.locator( "#bar" ).isVisible() ).toBe( false );
	release();
	await owner.locator( ".shell-app" ).first().waitFor();
	await choose( owner , "Default" );
} );

test( "a theme of one's own is made, changed and deleted, and never saved with colors too close" , async ( { owner } ) => {
	await choose( owner , "Ocean" );
	await button( owner , "Make my own" ).click();
	await body( owner ).getByLabel( "Name" ).fill( "Mine" );
	await body( owner ).getByLabel( "Buttons and links" ).fill( "#aa3366" );
	await expect( body( owner ).getByRole( "status" ) ).toHaveText( "All colors stand out well enough." );
	await body( owner ).getByLabel( "Background" ).fill( "#000000" );
	await expect( body( owner ).getByRole( "status" ) ).toContainText( "is too hard to read" );
	await expect( button( owner , "Save" ) ).toBeDisabled();
	await body( owner ).getByLabel( "Background" ).fill( "#fff5fa" );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "#manage-said" ) ).toHaveText( "Saved." );
	await expect( button( owner , "Mine" ) ).toHaveAttribute( "aria-pressed" , "true" );
	await owner.reload();
	await expect( button( owner , "Mine" ) ).toHaveAttribute( "aria-pressed" , "true" );
	expect( await colorOf( owner , "--host-accent" ) ).toBe( "#aa3366" );

	await button( owner , "Change" ).click();
	await body( owner ).getByLabel( "Kind" ).selectOption( "Dark" );
	await expect( body( owner ).getByRole( "status" ) ).toHaveText( "All colors stand out well enough." );
	await button( owner , "Save" ).click();
	await expect( owner.locator( "html" ) ).toHaveAttribute( "data-bs-theme" , "dark" );
	await button( owner , "Delete" ).click();
	await expect( button( owner , "Mine" ) ).toHaveCount( 0 );
	await expect( button( owner , "Default" ) ).toHaveAttribute( "aria-pressed" , "true" );
} );

test( "shortcuts work from the page, the bar and a field" , async ( { owner } ) => {
	const frame = await openTest( owner );
	await frame.locator( "h1" ).click();
	await owner.keyboard.press( "n" );
	await owner.keyboard.press( "/" );
	expect( await ran( frame ) ).toEqual( [ "add" , "search" ] );
	// In a field, a letter is only a letter.
	await frame.locator( "#field" ).click();
	await owner.keyboard.press( "n" );
	await owner.keyboard.press( "?" );
	await owner.keyboard.press( `${await mod( owner )}+j` );
	expect( await frame.locator( "#field" ).inputValue() ).toBe( "n?" );
	expect( await ran( frame ) ).toEqual( [ "search" ] );

	// To the bar and back.
	await owner.keyboard.press( `${await mod( owner )}+/` );
	await expect( owner.locator( "#bar-home" ) ).toBeFocused();
	await owner.keyboard.press( `${await mod( owner )}+/` );
	await expect( owner.locator( "iframe" ) ).toBeFocused();
	await owner.locator( "#bar-forward" ).focus();
	await owner.keyboard.press( "n" );
	await expect.poll( () => ran( frame ) ).toEqual( [ "add" ] );
	// What it opens in the page can have the keys.
	await expect( owner.locator( "iframe" ) ).toBeFocused();

	for ( const from of [ frame.locator( "h1" ) , owner.locator( "#bar-app" ) ] ) {
		await from.click();
		await owner.keyboard.press( "?" );
		await expect( list( owner ).getByRole( "heading" , { name: "Shortcuts" } ) ).toBeVisible();
		await expect( row( owner , "page-search" ) ).toContainText( "Search" );
		await expect( row( owner , "host-list" ) ).toContainText( "Show all shortcuts" );
		// Nothing of the page runs under it.
		await owner.keyboard.press( "n" );
		await owner.keyboard.press( "Escape" );
		await expect( list( owner ) ).toBeHidden();
	}
	expect( await ran( frame ) ).toEqual( [] );
	// One that the page took away does nothing any more.
	await frame.evaluate( () => host.shortcuts.remove( "add" ) );
	await frame.locator( "h1" ).click();
	await owner.keyboard.press( "n" );
	expect( [ await ran( frame ) , await frame.evaluate( () => host.shortcuts.list() ) ] ).toEqual( [ [] , [ { id: "search" , name: "Search" , keys: [ "/" , "Mod+j" ] } ] ] );
} );

test( "a page cannot take keys that belong to the host or to another of its own" , async ( { owner } ) => {
	const frame = await openTest( owner );
	const add = ( id , keys ) => frame.evaluate( ( shortcut ) => host.shortcuts.add( { ...shortcut , run: () => {} } ).then( () => "fine" , ( { code , details } ) => [ code , details.name ] ) , { id , keys } );
	expect( await add( "mine" , "?" ) ).toEqual( [ "shortcut_taken" , "Show all shortcuts" ] );
	expect( await add( "mine" , [ "x" , "Mod+/" ] ) ).toEqual( [ "shortcut_taken" , "Go to the bar and back" ] );
	expect( await add( "mine" , "N" ) ).toEqual( [ "shortcut_taken" , "add" ] );
	for ( const keys of [ "" , "Tab" , "Enter" , "Shift+Space" , "Hyper+k" , "Mod+" , [] , [ "a" , "b" , "c" , "d" , "e" ] , 7 , null ] ) expect( [ keys , ( await add( "mine" , keys ) )[ 0 ] ] ).toEqual( [ keys , "bad_input" ] );
	for ( const id of [ "" , "a b" , "a".repeat( 61 ) , 7 ] ) expect( ( await add( id , "x" ) )[ 0 ] ).toBe( "bad_input" );
	// The same one again, with other keys, is no clash with itself.
	expect( await add( "add" , [ "n" , "Shift+m" ] ) ).toBe( "fine" );
	expect( await add( "__proto__" , "y" ) ).toBe( "fine" );
	expect( await add( "constructor" , "z" ) ).toBe( "fine" );
	expect( await frame.evaluate( () => host.shortcuts.list().map( ( { keys } ) => keys ) ) ).toEqual( [ [ "n" , "Shift+m" ] , [ "/" , "Mod+j" ] , [ "y" ] , [ "z" ] ] );
} );

test( "the shell hears nothing of what is typed in a page" , async ( { owner } ) => {
	const calls = await callsOf( owner );
	const frame = await openTest( owner );
	await owner.evaluate( () => {
		window.heard = [];
		const { onmessage } = Frame.port;
		// That a page has drawn something can come at any time.
		Frame.port.onmessage = ( event ) => { if ( !event.data.drawn ) heard.push( event.data ); return onmessage( event ); };
		addEventListener( "message" , ( event ) => heard.push( event.data ) );
		addEventListener( "keydown" , ( event ) => heard.push( event.key ) , true );
	} );
	await frame.locator( "#field" ).click();
	calls.length = 0;
	await owner.keyboard.type( "my secret?" );
	await frame.locator( "h1" ).click();
	for ( const keys of [ "s" , "n" , "Escape" , "Control+Alt+k" ] ) await owner.keyboard.press( keys );
	expect( await owner.evaluate( () => heard ) ).toEqual( [] );
	await owner.keyboard.press( "?" );
	await expect.poll( () => owner.evaluate( () => heard ) ).toEqual( [ { shortcut: "list" } ] );
	expect( calls ).toEqual( [] );
} );

test( "each person can choose other keys, on every device" , async ( { owner } ) => {
	let frame = await openTest( owner );
	const keysOf = ( id ) => frame.evaluate( ( id ) => host.shortcuts.list().find( ( shortcut ) => shortcut.id === id ).keys , id );
	await fromMenu( owner , "#bar-shortcuts" );
	const press = async ( id , keys ) => {
		await row( owner , id ).getByRole( "button" , { name: "Change" } ).click();
		await expect( row( owner , id ).getByRole( "textbox" ) ).toBeFocused();
		await owner.keyboard.press( keys );
	};
	await press( "page-add" , "?" );
	await expect( list( owner ).getByRole( "alert" ) ).toContainText( "already belongs to “Show all shortcuts”" );
	await owner.keyboard.press( "a" );
	await expect( row( owner , "page-add" ).locator( "kbd" ) ).toHaveText( "A" );
	await expect( list( owner ).getByRole( "alert" ) ).toHaveText( "" );
	await expect.poll( () => keysOf( "add" ) ).toEqual( [ "a" ] );
	await press( "page-search" , "Escape" );
	await expect( row( owner , "page-search" ).locator( "kbd" ) ).toHaveCount( 2 );
	await row( owner , "page-search" ).getByRole( "button" , { name: "Switch off" } ).click();
	await expect( row( owner , "page-search" ) ).toContainText( "Off" );
	// One of the host can be changed too.
	await press( "host-list" , "g" );
	await expect( row( owner , "host-list" ).locator( "kbd" ) ).toHaveText( "G" );
	await owner.keyboard.press( "Escape" );

	frame = await openTest( owner );
	expect( [ await keysOf( "add" ) , await keysOf( "search" ) ] ).toEqual( [ [ "a" ] , [] ] );
	await frame.locator( "h1" ).click();
	for ( const keys of [ "a" , "n" , "/" ] ) await owner.keyboard.press( keys );
	expect( await ran( frame ) ).toEqual( [ "add" ] );
	// The page's own keys are used already, so it has none, and the list says why.
	await frame.evaluate( () => host.shortcuts.add( { id: "again" , keys: "a" , run: () => ran.push( "again" ) } ) );
	expect( await keysOf( "again" ) ).toEqual( [] );
	await owner.keyboard.press( "g" );
	await expect( row( owner , "page-again" ) ).toContainText( "Its usual keys now belong to “Add a card”." );
	for ( const id of [ "page-add" , "page-search" , "host-list" ] ) {
		await row( owner , id ).getByRole( "button" , { name: "Usual keys" } ).click();
		await expect( row( owner , id ).getByRole( "button" , { name: "Usual keys" } ) ).toHaveCount( 0 );
	}
	await expect.poll( async () => [ await keysOf( "add" ) , await keysOf( "search" ) , await keysOf( "again" ) ] ).toEqual( [ [ "n" ] , [ "/" , "Mod+j" ] , [ "a" ] ] );
} );

test( "the menu of the bar works with the keys alone" , async ( { owner } ) => {
	await owner.goto( "/" );
	const menu = owner.locator( "#bar-menu" );
	await expect.poll( () => owner.evaluate( () => document.getElementById( "bar-manage" ).hidden ) ).toBe( false );
	// Whether something needs the owner depends on the machine of the tests.
	await owner.evaluate( () => Attention.count( 0 ) );
	await menu.focus();
	await owner.keyboard.press( "ArrowDown" );
	await expect( menu ).toHaveAttribute( "aria-expanded" , "true" );
	await expect( owner.getByRole( "menuitem" , { name: "Settings" } ) ).toBeFocused();
	await owner.keyboard.press( "End" );
	await expect( owner.getByRole( "menuitem" , { name: "My account" } ) ).toBeFocused();
	await owner.keyboard.press( "l" );
	await expect( owner.getByRole( "menuitem" , { name: "Look" } ) ).toBeFocused();
	await owner.keyboard.press( "Escape" );
	await expect( menu ).toBeFocused();
	await expect( owner.getByRole( "menu" ) ).toBeHidden();
	await owner.keyboard.press( "Enter" );
	await owner.keyboard.press( "l" );
	await owner.keyboard.press( "Enter" );
	await expect( owner ).toHaveURL( "/_host/look" );
	await expect( owner.locator( "#manage-nav" ) ).toBeHidden();
	// A press in a page closes it too.
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await menu.click();
	await expect( owner.getByRole( "menu" ) ).toBeVisible();
	await frame.locator( "h1" ).click();
	await expect( owner.getByRole( "menu" ) ).toBeHidden();
} );

test( "a page can take the bar away, go back and forward, and say something" , async ( { owner } ) => {
	const frame = await openTest( owner );
	await frame.evaluate( () => host.bar.hide() );
	await expect( owner.locator( "#bar" ) ).toBeHidden();
	// The keys still lead there.
	await frame.locator( "h1" ).click();
	await owner.keyboard.press( `${await mod( owner )}+/` );
	await expect( owner.locator( "#bar-home" ) ).toBeFocused();
	await owner.keyboard.press( `${await mod( owner )}+/` );
	await expect( owner.locator( "#bar" ) ).toBeHidden();
	await frame.evaluate( () => host.go( "/card/k7" ) );
	await frame.evaluate( () => {
		for ( const way of [ "back" , "forward" ] ) {
			const button = Object.assign( document.createElement( "button" ) , { id: way , textContent: way } );
			button.addEventListener( "click" , () => host[ way ]() );
			document.body.append( button );
		}
	} );
	await frame.locator( "#back" ).click();
	await expect( owner ).toHaveURL( "/test" );
	await frame.locator( "#forward" ).click();
	await expect( owner ).toHaveURL( "/test/card/k7" );
	await frame.evaluate( () => host.announce( "3 cards found" ) );
	await expect( owner.locator( "#announced" ) ).toHaveText( "3 cards found" );
	await frame.evaluate( () => host.bar.show() );
	await owner.locator( "#bar-back" ).click();
	await expect( owner ).toHaveURL( "/test" );
	// The next page has the bar again.
	await frame.evaluate( () => host.bar.hide() );
	await owner.evaluate( () => Shell.visit( "/" ) );
	await expect( owner.locator( "#bar" ) ).toBeVisible();
} );

test( "nobody signed in means the usual theme, also after signing out" , async ( { owner , host } ) => {
	await choose( owner , "Slate" );
	expect( await owner.evaluate( () => Object.keys( localStorage ) ) ).toEqual( [ "theme" ] );
	await owner.goto( "/_host/account" );
	await owner.locator( "#sign-out-button" ).click();
	await expect( owner.locator( "#screen-signed-out" ) ).toBeVisible();
	await expect( owner.locator( "html" ) ).not.toHaveAttribute( "data-bs-theme" );
	expect( await owner.evaluate( () => localStorage.length ) ).toBe( 0 );
	// The tests after this one have the same host.
	await signIn( owner , await host.link() );
	await choose( owner , "Default" );
} );
