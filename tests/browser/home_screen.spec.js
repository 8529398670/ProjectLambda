// The icon on a home screen: what its manifest says, and the app behind it, which starts with
// nothing of the browser that made it.
import { another , expect , frameOf , isOpen , signIn , test } from "./fixtures.js";
import { TEST , TestHost } from "./host.js";

const AN_IPHONE = "Mozilla/5.0 (iPhone; CPU iPhone OS 26_3 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.3 Mobile/15E148 Safari/604.1";
const steps = ( page ) => page.locator( "#manage-body" );

// manifestOf goes through the steps, and gives what the browser would read then.
async function manifestOf( page , origin ) {
	await page.goto( `${origin}/_host/home-screen` );
	await steps( page ).locator( "ol" ).waitFor();
	return page.evaluate( async () => {
		const answer = await fetch( document.querySelector( 'link[rel="manifest"]' ).href );
		const manifest = await answer.json();
		const picture = await createImageBitmap( await ( await fetch( manifest.icons[ 0 ].src ) ).blob() );
		return { ...manifest , size: `${picture.width}x${picture.height}` };
	});
}

// behindIcon runs with an app as an iPhone opens it.
const behindIcon = ( browser , work , options = {} ) => another( { newContext: () => browser.newContext( { userAgent: AN_IPHONE , ...options } ) } , async ( page , context ) => {
	await context.addInitScript( () => Object.defineProperty( Navigator.prototype , "standalone" , { get: () => true } ) );
	return work( page , context );
});

test( "an icon is signed in the first time, and opens docs with the link" , async ( { owner , host , browser } ) => {
	const { start_url , name , size , icons } = await manifestOf( owner , host.address );
	expect( [ name , size ] ).toEqual( [ "Lambda" , icons[ 0 ].sizes ] );
	const start = `${host.address}${start_url}`;
	const link = await steps( owner ).getByLabel( "Sign-in link" ).inputValue();

	// In a browser it signs nobody in, so nobody can send it to somebody.
	await another( browser , async ( page ) => {
		await page.goto( start );
		await page.locator( "#screen-signed-out" ).waitFor();
	});
	// It says nothing to whoever is here already.
	await owner.goto( start );
	await expect( owner ).toHaveURL( `${host.address}/` );
	await owner.locator( ".shell-app" ).first().waitFor();

	await behindIcon( browser , async ( page ) => {
		await page.goto( start );
		await page.locator( ".shell-app" ).first().waitFor();
		await expect( page ).toHaveURL( `${host.address}/` );
		// The icon starts with the same address each time.
		await page.goto( "about:blank" );
		await page.goto( start );
		await page.locator( ".shell-app" ).first().waitFor();
		await expect( page.locator( "#problem" ) ).toBeHidden();
		await expect( page.locator( "#home-closed" ) ).toBeVisible();
		await page.goto( `${host.address}/_host/account` );
		await expect( page.locator( "#devices-list" ) ).toContainText( "Home screen of iPhone" );

		// A link of another host stays out, and so does what is no link.
		const paste = async ( text ) => {
			await page.locator( "#paste-link" ).fill( text );
			await page.locator( "#paste-form button" ).click();
		};
		await paste( link.replace( /host=[^&]*/ , `host=${"A".repeat( 43 )}` ) );
		await expect( page.locator( "#problem, #crypt-problem" ).filter( { visible: true } ).first() ).toBeVisible();
		await expect( page.locator( "#screen-sign-in" ) ).toBeHidden();
		await page.goto( `${host.address}/_host/account` );
		await paste( "https://other.example.org/_doc/abc#secret" );
		await expect( page.locator( "#problem" ) ).toContainText( "not a sign-in link" );
		await paste( link );
		await page.locator( "#sign-in-button" ).click();
		await isOpen( page );
	});
	// It works once, and one that is spent says nothing.
	await behindIcon( browser , async ( page ) => {
		await page.goto( start );
		await page.locator( "#screen-signed-out" ).waitFor();
		await expect( page.locator( "#problem" ) ).toBeHidden();
	});
});

test( "an iPhone offers it until somebody says no" , async ( { host , browser } ) => {
	await another( { newContext: () => browser.newContext( { userAgent: AN_IPHONE } ) } , async ( page ) => {
		// Safari has it only behind an icon.
		await page.addInitScript( () => { delete window.PushManager; } );
		await signIn( page , await host.link() );
		const card = page.locator( "#home-icon" );
		await expect( card ).toBeVisible();
		await page.goto( `${host.address}/_host/notices` );
		await steps( page ).getByRole( "button" , { name: "What reaches me" } ).click();
		await expect( steps( page ).getByRole( "button" , { name: "Show me how" } ) ).toBeVisible();
		await page.goto( host.address );
		await card.getByRole( "link" ).click();
		await expect( steps( page ) ).toContainText( "Share button" );
		await page.goto( host.address );
		await card.getByRole( "button" ).click();
		await expect( card ).toBeHidden();
		await page.reload();
		await page.locator( ".shell-app" ).first().waitFor();
		await expect( card ).toBeHidden();
	});
});

test( "an app with its own address has its own icon" , async ( { browser } ) => {
	test.slow();
	const host = await TestHost.start( { hasNames: true } );
	const options = { proxy: { server: host.tunnel.address } , ignoreHTTPSErrors: true };
	try {
		const context = await browser.newContext( options );
		const page = await context.newPage();
		await signIn( page , await host.link() );
		await page.goto( TEST );
		const frame = await frameOf( page );
		expect( await frame.evaluate( () => host.docs.create( "cards" , { title: "Milk" } , { id: "k1" } ).then( () => "saved" , ( { code } ) => code ) ) ).toBe( "saved" );
		const { start_url , name , size } = await manifestOf( page , TEST );
		expect( name ).not.toBe( "Lambda" );
		expect( size ).toBe( "512x512" );
		const link = await steps( page ).getByLabel( "Sign-in link" ).inputValue();
		expect( new URL( link ).origin ).toBe( new URL( TEST ).origin );
		await context.close();

		await behindIcon( browser , async ( page ) => {
			await page.goto( `${new URL( TEST ).origin}${start_url}` );
			// It has no keys, and does not leave for the host's own address to get some.
			await page.locator( "#paste-link" ).fill( link );
			await page.locator( "#paste-form button" ).click();
			await page.locator( "#sign-in-button" ).click();
			const frame = await frameOf( page );
			await expect.poll( () => frame.evaluate( () => host.docs.get( "cards" , "k1" ).then( ( { data } ) => data.title , ( { code } ) => code ) ) ).toBe( "Milk" );
			expect( new URL( page.url() ).origin ).toBe( new URL( TEST ).origin );
		} , options );
	} finally {
		await host.stop();
	}
});
