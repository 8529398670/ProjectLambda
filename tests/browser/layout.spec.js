// The layout of every screen at the sizes of phones, a tablet and a computer, so
// that nobody has to look at each device after a change. Each test also leaves a
// picture of every screen in test-results/.
import { expect , frameOf , openBoard , startSetup , test } from "./fixtures.js";

const SIZES = {
	"a small phone": { width: 320 , height: 568 , touch: true },
	"a phone": { width: 390 , height: 664 , touch: true },
	"a phone on its side": { width: 750 , height: 342 , touch: true },
	"a tablet": { width: 768 , height: 1024 , touch: true },
	"a computer": { width: 1280 , height: 800 , touch: false },
};
const LONG = "Donaudampfschifffahrtsgesellschaftskapitänsmützenabzeichen";

// problemsIn runs inside a page and gives a line for everything that does not fit.
function problemsIn( touch ) {
	const problems = [];
	const wide = document.documentElement.clientWidth;
	if ( document.documentElement.scrollWidth > wide ) problems.push( `it scrolls sideways, ${document.documentElement.scrollWidth} in ${wide}` );
	const dialog = document.querySelector( "dialog[open]" );
	for ( const element of ( dialog ?? document ).querySelectorAll( "a, button, summary, input, select, textarea, canvas, h1, h2, p, .face" ) ) {
		const box = element.getBoundingClientRect();
		if ( !element.checkVisibility() || !box.width ) continue;
		const name = `${element.tagName.toLowerCase()} ${element.id || element.className} "${( element.getAttribute( "aria-label" ) ?? element.textContent ).trim().slice( 0 , 30 )}"`;
		// The lists are beside each other and scroll, so there the list is the limit.
		const list = element.closest( ".list" )?.getBoundingClientRect() ?? { left: 0 , right: wide };
		if ( !element.closest( ".list-sort-menu" ) && ( box.left < list.left - 0.5 || box.right > list.right + 0.5 ) ) problems.push( `${name} sticks out, ${box.left} to ${box.right}` );
		if ( element.closest( ".list-sort-menu" ) && ( box.left < 0 || box.right > wide ) ) problems.push( `${name} is outside the window` );
		if ( !element.matches( "input, textarea, canvas" ) && element.scrollWidth > element.clientWidth + 1 && element.clientWidth ) problems.push( `${name} is cut off` );
		if ( !element.matches( "a, button, summary, input, select, textarea" ) ) continue;
		if ( touch && element.matches( "input:not([type=checkbox]), select, textarea" ) && parseFloat( getComputedStyle( element ).fontSize ) < 16 ) problems.push( `${name} makes an iPhone zoom in` );
		const target = element.matches( "[type=checkbox]" ) ? element.parentElement.getBoundingClientRect() : box;
		if ( touch && ( target.height < 24 || target.width < 24 ) ) problems.push( `${name} is too small for a finger, ${target.width} by ${target.height}` );
		const [ x , y ] = [ box.left + box.width / 2 , box.top + box.height / 2 ];
		const cards = element.closest( ".list-cards" )?.getBoundingClientRect() ?? { top: 0 , bottom: innerHeight };
		if ( x < 0 || x >= wide || y < Math.max( 0 , cards.top ) || y >= Math.min( innerHeight , cards.bottom ) ) continue;
		const top = document.elementFromPoint( x , y );
		// An open menu covers what is below it on purpose.
		if ( top && !element.contains( top ) && !top.contains( element ) && !top.closest( ".list-sort-menu" ) ) problems.push( `${name} is covered by ${top.tagName.toLowerCase()} ${top.id || top.className}` );
	}
	return problems;
}

for ( const [ name , { touch , ...viewport } ] of Object.entries( SIZES ) ) {
	test.describe( `on ${name}` , () => {
		test.use( { viewport , hasTouch: touch , isMobile: ( { browserName } , use ) => use( touch && browserName !== "firefox" ) } );

		// checkOf looks at the shell and at the page in its frame.
		const checkOf = ( page , info ) => async ( screen ) => {
			await page.screenshot( { path: info.outputPath( `${screen}.png` ) } );
			for ( const frame of page.frames() ) {
				expect.soft( await frame.evaluate( problemsIn , touch ) , `${screen}, ${frame === page.mainFrame() ? "the shell" : "the page"}` ).toEqual( [] );
			}
		};

		test( "the screens of the shell fit" , async ( { owner , browser , host } , info ) => {
			const check = checkOf( owner , info );
			await owner.goto( "/" );
			await owner.locator( ".shell-app" ).first().waitFor();
			await check( "home" );
			await owner.goto( "/_host/account" );
			await owner.locator( "#device-button" ).click();
			await owner.locator( "#device-qr" ).waitFor();
			// No app of this host has an address of its own, so their names are put in.
			await owner.evaluate( ( name ) => {
				document.getElementById( "device-opens" ).add( new Option( Text.get( "account.device_app" , { name } ) , "x" , true , true ) );
				document.getElementById( "device-choice" ).hidden = false;
				const line = document.querySelector( "#devices-list p:last-child" );
				line.textContent = Text.get( "devices.also" , { names: `${name}, ${name}, Todo` } );
			} , LONG );
			await check( "account" );
			await owner.goto( "/nothing-here" );
			await owner.locator( "#screen-nothing" ).waitFor();
			await check( "nothing" );
			await owner.goto( "/test" );
			await frameOf( owner );
			await owner.evaluate( ( name ) => {
				Ask.show( Text.get( "ask.mode_heading" ) , Text.get( "ask.mode" , { name , app: "Test" } ) , Text.get( "ask.allow" ) , Text.get( "ask.not_now" ) );
			} , LONG );
			await owner.locator( "#ask" ).waitFor();
			await check( "ask" );
			await owner.goto( "/nothing-here" );
			await owner.locator( "#screen-nothing" ).waitFor();
			// The host of the tests is set up already, so these two are only shown.
			for ( const screen of [ "setup" , "not-set-up" , "sign-in" ] ) {
				await owner.evaluate( ( screen ) => {
					for ( const section of document.querySelectorAll( "#main > section" ) ) section.hidden = section.id !== `screen-${screen}`;
				} , screen );
				await check( screen );
			}
			for ( const why of [ "signed_out" , "closed" , "link" ] ) {
				await owner.evaluate( ( [ why , name ] ) => {
					Shell.main = `https://${name.toLowerCase()}.example.com`;
					Pass.show( why );
				} , [ why , LONG ] );
				await check( `pass-${why}` );
			}
			const context = await browser.newContext( { viewport , hasTouch: touch , baseURL: host.address } );
			const visitor = await context.newPage();
			await visitor.goto( "/" );
			await visitor.locator( "#screen-signed-out" ).waitFor();
			await checkOf( visitor , info )( "signed-out" );
			await context.close();
		} );

		test( "the screens of the owner key fit" , async ( { page , browser , fresh } , info ) => {
			const check = checkOf( page , info );
			await startSetup( page , fresh );
			await check( "recovery" );
			await page.locator( "#recovery-saved" ).click();
			await page.locator( "#passkey-button" ).waitFor();
			for ( const step of [ "make" , "first" , "second" , "cannot" ] ) {
				await page.evaluate( ( step ) => Passkey.go( step ) , step );
				await check( `passkey-${step}` );
			}
			await page.goto( `${fresh.address}/_host/account` );
			await page.locator( "#account-passkey" ).waitFor();
			await page.locator( "#account-devices" ).waitFor();
			await check( "account-open" );
			await page.getByRole( "button" , { name: "Replace" } ).click();
			await page.locator( "#recovery-keep" ).waitFor();
			await check( "recovery-replace" );

			const context = await browser.newContext( { viewport , hasTouch: touch } );
			const closed = await context.newPage();
			await closed.goto( await fresh.link() );
			await closed.locator( "#sign-in-closed" ).waitFor();
			await checkOf( closed , info )( "sign-in-closed" );
			await closed.locator( "#sign-in-button" ).click();
			await closed.locator( "#home-closed" ).waitFor();
			await checkOf( closed , info )( "home-closed" );
			await closed.locator( "#home-closed a" ).click();
			await closed.locator( "#ways-account #ways" ).waitFor();
			await closed.locator( "#devices-others" ).waitFor();
			await checkOf( closed , info )( "account-closed" );
			await page.goto( `${fresh.address}/_host/account` );
			await page.locator( "#devices-others" ).click();
			// A name can be this long.
			await page.locator( "#devices-list p" ).nth( 3 ).evaluate( ( line , long ) => { line.textContent = long; } , LONG );
			await check( "account-devices" );
			await context.close();
		} );

		test( "the screens of the board fit" , async ( { owner } , info ) => {
			const check = checkOf( owner , info );
			const cards = Array.from( { length: 15 } , ( _ , at ) => ( { title: at === 1 ? LONG : `Card ${at + 1}, with a title that takes more than one line` , done: at === 2 } ) );
			const { frame } = await openBoard( owner , cards );
			await frame.locator( ".face" ).first().waitFor();
			await check( "board" );
			await frame.locator( ".list-sort summary" ).first().click();
			await check( "sort-menu" );
			await frame.locator( ".list-sort summary" ).first().click();
			await frame.locator( "#search-field" ).fill( "title" );
			await frame.locator( "#search-empty" ).waitFor();
			await check( "search" );
			await frame.locator( "#search-empty" ).click();
			await frame.locator( ".list" ).last().evaluate( ( list ) => list.scrollIntoView() );
			await check( "last-list" );
			await frame.locator( ".list" ).first().evaluate( ( list ) => list.scrollIntoView() );
			await frame.locator( ".face-title" ).first().click();
			await frame.locator( "#panel" ).waitFor();
			await check( "panel" );
			await frame.locator( "#panel-delete" ).click();
			await check( "panel-delete" );
		} );
	} );
}
