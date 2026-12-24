// The layout of every screen at the sizes of phones, a tablet and a computer, so
// that nobody has to look at each device after a change. Each test also leaves a
// picture of every screen in test-results/.
import { expect , frameOf , startSetup , test } from "./fixtures.js";
import { checkOf , LONG , SIZES } from "./fits.js";

for ( const [ name , { touch , ...viewport } ] of Object.entries( SIZES ) ) {
	test.describe( `on ${name}` , () => {
		test.use( { viewport , hasTouch: touch , isMobile: ( { browserName } , use ) => use( touch && browserName !== "firefox" ) } );

		test( "the screens of the shell fit" , async ( { owner , browser , host } , info ) => {
			const check = checkOf( owner , info , touch );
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
			await checkOf( visitor , info , touch )( "signed-out" );
			await context.close();
		} );

		test( "the screens of the owner key fit" , async ( { page , browser , fresh } , info ) => {
			const check = checkOf( page , info , touch );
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
			await checkOf( closed , info , touch )( "sign-in-closed" );
			await closed.locator( "#sign-in-button" ).click();
			await closed.locator( "#home-closed" ).waitFor();
			await checkOf( closed , info , touch )( "home-closed" );
			await closed.locator( "#home-closed a" ).click();
			await closed.locator( "#ways-account #ways" ).waitFor();
			await closed.locator( "#devices-others" ).waitFor();
			await checkOf( closed , info , touch )( "account-closed" );
			await page.goto( `${fresh.address}/_host/account` );
			await page.locator( "#devices-others" ).click();
			// A name can be this long.
			await page.locator( "#devices-list p" ).nth( 3 ).evaluate( ( line , long ) => { line.textContent = long; } , LONG );
			await check( "account-devices" );
			await context.close();
		} );
	} );
}
