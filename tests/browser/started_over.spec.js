// The owner starts over with `host start-over`, in a browser that knew the lists from before. Later the session
// ends, and the owner signs in there with the new recovery key.
import { expect , isOpen , signIn , test , typeKey } from "./fixtures.js";
import { make , openApp , read } from "./share.js";

test.use( { isAlone: "started_over" } );
test.slow();

test( "a browser that started over knows the new list only" , async ( { page , host } ) => {
	await signIn( page , await host.link() );
	await isOpen( page );
	const known = () => page.evaluate( () => Firsts.of( "devices" , "owner" ) );
	const before = await known();
	await host.command( "start-over" );
	await page.goto( await host.command( "owner-link" ) );
	await page.locator( "#sign-in-button" ).click();
	// Only a browser that knows nothing takes that on the word of the host.
	await expect( page.locator( "#ask-text" ) ).toContainText( "host start-over" );
	await page.locator( "#ask-yes" ).click();
	await page.locator( "#recovery-saved" ).waitFor();
	const key = await page.evaluate( () => Recovery.shown );
	await page.locator( "#recovery-saved" ).click();
	await page.locator( "#passkey-later" ).click();
	await page.locator( ".shell-app" ).first().waitFor();
	await isOpen( page );
	expect( await make( await openApp( page , host ) , "after" ) ).toBe( "" );
	const { number } = await known();
	expect( number ).toBeLessThan( before.number );
	await page.context().clearCookies();
	await typeKey( page , host.address , key );
	await page.locator( ".shell-app" ).first().waitFor();
	await isOpen( page );
	expect( await read( await openApp( page , host ) , "after" ) ).toBe( "after" );
	// What one person picked about names does not count for the next one.
	await page.evaluate( () => Firsts.keep( "tells_names" , "here" , true ) );
	await page.context().clearCookies();
	await typeKey( page , host.address , key );
	await page.locator( ".shell-app" ).first().waitFor();
	expect( await page.evaluate( () => Firsts.of( "tells_names" , "here" ) ) ).toBeNull();
});
