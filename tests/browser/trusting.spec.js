// An owner who lost every key and started over. Afterwards nothing of the old one opens, so no
// other test can use this host.
import { another , expect , isOpen , test } from "./fixtures.js";

test.use( { isAlone: "trusting" } );

test( "nothing is sealed for an owner who started over before the person says yes" , async ( { owner , browser , host } ) => {
	const link = await host.command( "invite" , "home" );
	await isOpen( owner );
	await another( browser , ( page ) => another( browser , async ( device ) => {
		await page.goto( link );
		await page.locator( "#join-name" ).fill( "Toni" );
		await page.locator( "#join-form button" ).click();
		await page.locator( "#recovery-later" ).click();
		await page.locator( "#passkey-later" ).click();
		await page.locator( ".shell-app" ).first().waitFor();
		await isOpen( page );
		await host.command( "start-over" );
		await device.goto( await host.command( "owner-link" ) );
		await device.locator( "#sign-in-button" ).click();
		await device.locator( "#recovery-saved" ).click();
		await device.locator( "#passkey-later" ).click();
		await device.locator( ".shell-app" ).first().waitFor();
		await isOpen( device );
		await device.goto( `${host.address}/_host/people` );
		const card = device.locator( "#manage-body .card" , { hasText: "The fingerprint of your key" } );
		const fingerprint = ( await card.locator( "pre" ).textContent() ).trim();

		const wrap = () => page.evaluate( async () => ( await Transport.send( "owner.read" ) ).wrap?.owner ?? null );
		await page.goto( `${host.address}/_host/account` );
		await isOpen( page );
		const line = page.locator( "#notices" );
		await expect( line ).toContainText( "The owner of this host has a new key" );
		const before = await wrap();
		await line.getByRole( "button" ).click();
		await expect( page.locator( "#ask-text" ) ).toContainText( fingerprint );
		await page.locator( "#ask-no" ).click();
		expect( await wrap() ).toBe( before );
		await line.getByRole( "button" ).click();
		await page.locator( "#ask-yes" ).click();
		await expect( line ).toBeHidden();
		expect( await wrap() ).not.toBe( before );
		await page.reload();
		await isOpen( page );
		await page.locator( "#account-devices" ).waitFor();
		await expect( line ).toBeHidden();
	} ) );
} );
