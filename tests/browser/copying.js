// What the tests of copies do in both browsers.
import { expect , frameOf , isOpen } from "./fixtures.js";

export const send = ( page , verb , input = {} ) => page.evaluate( ( [ verb , input ] ) => Transport.send( verb , input ).then( ( result ) => result ?? "" , ( { code } ) => code ) , [ verb , input ] );
export const offers = async ( page ) => ( await send( page , "copies.list" ) ).items;

// offer has a browser offer a copy and seal it, once somebody has said who the other one is.
export const offer = async ( page , from , to , what ) => {
	const found = ( await send( page , "copies.people" , { from } ) ).items.find( ( one ) => one.id === to );
	expect( found ).toBeTruthy();
	await page.evaluate( async ( [ from , to , what ] ) => {
		const { me , ask } = await Sharing.open( await Page.openAccount( from ) );
		const one = ( await Trust.of( me , ask , [ to.id ] ) ).get( to.id );
		if ( one.state === "new" ) Trust.accept( one );
		await Copies.offer( from , to , what , "" );
	} , [ from , found , what ] );
	await expect.poll( async () => ( await offers( page ) ).map( ( { state } ) => state ) ).toEqual( [ "ready" ] );
};

export const look = async ( page , host ) => {
	await page.goto( `${host.address}/_host/copies` );
	await page.locator( "#manage-body .card" ).first().getByRole( "button" , { name: "Look at it" } ).click();
};

// take looks at what was sent and takes it.
export const take = async ( page , host , ...texts ) => {
	// Whether the host can read what is saved here is asked once.
	await page.addLocatorHandler( page.locator( "#ask-yes" ) , ( yes ) => yes.click() );
	await look( page , host );
	for ( const text of texts ) await expect( page.locator( "#manage-body" ) ).toContainText( text );
	await page.getByRole( "button" , { name: "Take the copy" } ).click();
	await expect( page.locator( "#manage-said" ) ).toHaveText( /saved/i );
	await page.removeLocatorHandler( page.locator( "#ask-yes" ) );
};

export const openApp = async ( page , host , account ) => {
	await page.goto( host.address );
	await isOpen( page );
	await page.evaluate( ( account ) => { Switch.open( account , "/test" ); } , account );
	await page.waitForFunction( ( account ) => Page.current?.me.id === account , account );
	return frameOf( page );
};
