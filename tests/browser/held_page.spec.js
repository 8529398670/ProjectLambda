// What somebody is typing in an app at its own address, when the keys of its docs have changed.
import { another , expect , frameOf , signIn , test as base } from "./fixtures.js";
import { MAIN , TEST , TestHost } from "./host.js";
const test = base.extend( {
	named: async ( {} , use ) => { const host = await TestHost.start( { hasNames: true } ); await use( host ); await host.stop(); },
	ignoreHTTPSErrors: true,
	proxy: async ( { named } , use ) => use( { server: named.tunnel.address } ),
	baseURL: MAIN,
	home: async ( { page , named } , use ) => { await named.client.Owner.catchUp(); await signIn( page , await named.link() ); await use( page ); },
});
test.slow();
async function linkFor( page , name ) {
	await page.goto( `${MAIN}/_host/account` );
	if ( name ) await page.locator( "#device-opens" ).selectOption( { label: `Only ${name}` } );
	await page.locator( "#device-button" ).click();
	await page.locator( "#device-qr" ).waitFor();
	return page.locator( "#device-link" ).inputValue();
}
for ( const way of [ "link" , "pass" ] ) test( `typed text stays after new keys: ${way}` , async ( { home , browser } ) => {
	const link = await linkFor( home , way === "link" ? "Test" : null );
	home.setDefaultTimeout( 15_000 );
	await another( browser , async ( device ) => {
		if ( way === "link" ) {
			await device.goto( link );
			await device.locator( "#sign-in-button" ).click();
		} else {
			await signIn( device , link );
			await device.goto( `${TEST}/` );
		}
		const frame = await frameOf( device );
		device.setDefaultTimeout( 15_000 );
		await frame.evaluate( () => host.docs.create( "cards" , { title: "Milk" } , { id: "milk" } ) );
		await frame.evaluate( () => {
			const area = document.createElement( "textarea" );
			area.id = "typed";
			document.body.prepend( area );
			area.addEventListener( "input" , () => host.unsaved( true ) );
			host.on( "leave" , async () => { await host.docs.set( "cards" , "milk" , { title: area.value } ); host.unsaved( false ); } );
			host.docs.watch( "cards" , "milk" , () => {} );
		});
		await frame.locator( "#typed" ).click();
		await frame.locator( "#typed" ).pressSequentially( "A long letter" );
		await expect.poll( () => home.evaluate( () => Owner.isOpen ) ).toBe( true );
		await home.evaluate( async () => { await Owner.open(); await Owner.renew( () => false , [] , true ); } );
		await home.goto( `${TEST}/` );
		await ( await frameOf( home ) ).evaluate( () => host.docs.set( "cards" , "milk" , { title: "Somebody else changed it" } ) );
		await expect( device.locator( "#held" ) ).toBeVisible( { timeout: 20_000 } );
		await expect( frame.locator( "#typed" ) ).toHaveValue( "A long letter" );
		// The library asked for the docs again meanwhile, and no question lies over the line.
		await device.waitForTimeout( 1500 );
		await expect( device.locator( "#ask" ) ).toBeHidden();
		// It cannot be saved, so the person is asked before it goes.
		await device.locator( "#held-go" ).click();
		await device.locator( "#ask-no" ).click();
		await expect( frame.locator( "#typed" ) ).toHaveValue( "A long letter" );
		await device.locator( "#held-go" ).click();
		await device.locator( "#ask-yes" ).click();
		if ( way === "link" ) await expect( device.locator( "#screen-pass" ) ).toBeVisible();
		else await expect.poll( () => frameOf( device ).then( ( now ) => now.evaluate( () => host.docs.get( "cards" , "milk" ).then( ( { data } ) => data.title ) ) ).catch( String ) , { timeout: 30_000 } ).toBe( "Somebody else changed it" );
		await expect( device.locator( "#held" ) ).toBeHidden();
	});
});

// An app that saves by itself and never says that something is not saved.
for ( const way of [ "link" , "pass" ] ) test( `a page that stays does so after its save has failed: ${way}` , async ( { home , browser } ) => {
	const link = await linkFor( home , way === "link" ? "Test" : null );
	await another( browser , async ( device ) => {
		if ( way === "link" ) {
			await device.goto( link );
			await device.locator( "#sign-in-button" ).click();
		} else {
			await signIn( device , link );
			await device.goto( `${TEST}/` );
		}
		const frame = await frameOf( device );
		await frame.evaluate( () => host.docs.create( "cards" , { title: "Milk" } , { id: "milk" } ) );
		await frame.evaluate( () => {
			const area = document.createElement( "textarea" );
			area.id = "typed";
			document.body.prepend( area );
		});
		await frame.locator( "#typed" ).fill( "A long letter" );
		await expect.poll( () => home.evaluate( () => Owner.isOpen ) ).toBe( true );
		await home.evaluate( async () => { await Owner.open(); await Owner.renew( () => false , [] , true ); } );
		await frame.evaluate( () => { host.docs.set( "cards" , "milk" , { title: document.getElementById( "typed" ).value } ).catch( () => {} ); } );
		await expect( device.locator( "#held" ) ).toBeVisible();
		await expect.poll( () => device.evaluate( () => Docs.writing ) ).toBe( 0 );
		// The shell needs the keys for its own work too, without anything from the app.
		expect( await device.evaluate( () => Sharing.keepUp( Page.current ).then( () => "" , ( { code } ) => code ) ) ).toBe( "docs_closed" );
		await frame.evaluate( () => { host.docs.list( "cards" ).catch( () => {} ); } );
		await device.waitForTimeout( 1500 );
		await expect( device.locator( "#held" ) ).toBeVisible();
		await expect( frame.locator( "#typed" ) ).toHaveValue( "A long letter" );
	});
});
