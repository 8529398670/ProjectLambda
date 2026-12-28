// Signing in more safely: codes of an app, passwords, PINs, and a host that asks for a second step.
import { createHmac } from "node:crypto";
import { readFile , writeFile } from "node:fs/promises";
import path from "node:path";
import { addPasskey , another , confirmKeys , expect , fakePasskey , invite , isOpen , join , newPasskeyKey , signIn , startSetup , test } from "./fixtures.js";
import { TestHost } from "./host.js";

const PASSWORD = "four words in a row";

test.use( { isAlone: true , signingIn: "{passwords: true}" } );
test.describe.configure( { timeout: 90_000 } );

// codeOf is what an app for codes shows for a key, `steps` later than now.
function codeOf( secret , steps = 0 ) {
	const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
	const bits = Array.from( secret , ( letter ) => letters.indexOf( letter ).toString( 2 ).padStart( 5 , "0" ) ).join( "" );
	const key = Buffer.from( bits.match( /.{8}/g ).map( ( byte ) => parseInt( byte , 2 ) ) );
	const step = Buffer.alloc( 8 );
	step.writeBigUInt64BE( BigInt( Math.floor( Date.now() / 30_000 ) + steps ) );
	const hash = createHmac( "sha1" , key ).update( step ).digest();
	const at = hash.at( -1 ) & 15;
	return String( ( hash.readUInt32BE( at ) & 0x7fffffff ) % 1_000_000 ).padStart( 6 , "0" );
}

// switchOn sets codes up in a card, and gives the key and the emergency codes.
async function switchOn( page , card ) {
	await card.getByRole( "button" , { name: "Set up codes" } ).click();
	await expect( card.locator( "canvas" ) ).toBeVisible();
	const secret = ( await page.locator( "#second-secret" ).innerText() ).replace( /\s/g , "" );
	const address = await page.evaluate( ( secret ) => Second.address( secret ) , secret );
	expect( address ).toMatch( /^otpauth:\/\/totp\/[^/?]+:[^/?]+\?secret=[A-Z2-7]{32}&issuer=/ );
	await card.locator( "input" ).fill( "000000" );
	await card.getByRole( "button" , { name: "Switch codes on" } ).click();
	await expect( page.locator( "#problem" ) ).toContainText( "does not work" );
	// The one from before still counts, which leaves the one of now for the next time.
	await card.locator( "input" ).fill( codeOf( secret , -1 ) );
	await card.getByRole( "button" , { name: "Switch codes on" } ).click();
	await expect( card.locator( ".shell-codes li" ) ).toHaveCount( 10 );
	const codes = await card.locator( ".shell-codes li" ).allInnerTexts();
	await card.getByRole( "button" , { name: "I have saved it" } ).click();
	return { secret , codes };
}

const cardOf = ( page , heading ) => page.locator( "#screen-account .card" ).filter( { has: page.getByRole( "heading" , { name: heading , exact: true } ) } );

async function openAccount( page , host ) {
	await page.goto( `${host.address}/_host/account` );
	await page.locator( "#account-devices" ).waitFor();
}

test( "codes and a password of somebody" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await fakePasskey( page );
		await join( page , link , "Kim" );
		await openAccount( page , host );
		const [ codes , password ] = [ cardOf( page , "Codes for signing in" ) , cardOf( page , "Password" ) ];
		await expect( cardOf( page , "PIN for your group link" ) ).toHaveCount( 0 );
		await password.getByLabel( "New password" ).fill( PASSWORD );
		await password.getByRole( "button" , { name: "Save" } ).click();
		await expect( password ).toContainText( "You can sign in with a password since" );
		const { secret , codes: emergency } = await switchOn( page , codes );
		await expect( codes ).toContainText( "Emergency codes left: 10." );

		await another( browser , async ( device ) => {
			await device.goto( host.address );
			const enter = async ( password ) => {
				await device.locator( "#password-name" ).fill( "kim" );
				await device.locator( "#password-value" ).fill( password );
				await device.locator( "#password-form button" ).click();
			};
			await enter( "four other words now" );
			await expect( device.locator( "#problem" ) ).toContainText( "does not go with" );
			await enter( PASSWORD );
			// Going back leaves nothing.
			await device.locator( "#code-back" ).click();
			await expect( device.locator( "#screen-signed-out" ) ).toBeVisible();
			await enter( PASSWORD );
			await device.locator( "#code-value" ).fill( "123 456" );
			await device.locator( "#code-form button" ).click();
			await expect( device.locator( "#problem" ) ).toContainText( "does not work" );
			await device.locator( "#code-value" ).fill( codeOf( secret , 1 ) );
			await device.locator( "#code-form button" ).click();
			await expect( device.locator( "#home-closed" ) ).toBeVisible();
			await device.reload();
			await expect( device.locator( "#home-closed" ) ).toBeVisible();
			await expect( device.locator( "#bar-name" ) ).toHaveText( "Kim" );
		});

		// A link of an admin asks for one too, and so an emergency code is good.
		const given = await owner.evaluate( async () => {
			const { items: [ { instance } ] } = await Transport.send( "accounts.list" );
			const { items } = await Transport.send( "members.list" , { instance: instance.id } );
			const made = await Transport.send( "members.make_link" , { account: items.find( ( { name } ) => name === "Kim" ).id } );
			return SignIn.write( location.origin , made.link );
		});
		await another( browser , async ( device ) => {
			await device.goto( given );
			await device.locator( "#sign-in-button" ).click();
			await expect( device.locator( "#code-passkey" ) ).toBeHidden();
			await device.locator( "#code-value" ).fill( emergency[ 0 ] );
			await device.locator( "#code-form button" ).click();
			await expect( device.locator( "#home-closed" ) ).toBeVisible();
		});
		await page.reload();
		await expect( codes ).toContainText( "Emergency codes left: 9." );
		await expect( page.locator( "#notices" ) ).toContainText( "Sam made a link" );

		// With a passkey no code is needed.
		await addPasskey( page , host );
		await expect( page.locator( "#passkey-text" ) ).toContainText( "opens your docs" );
		// One that the host does not know changes nothing for the code after it.
		await another( browser , async ( device ) => {
			await fakePasskey( device , "none" , await newPasskeyKey() );
			await device.goto( host.address );
			await device.locator( "#password-name" ).fill( "Kim" );
			await device.locator( "#password-value" ).fill( PASSWORD );
			await device.locator( "#password-form button" ).click();
			await device.locator( "#code-passkey" ).click();
			await expect( device.locator( "#problem" ) ).toBeVisible();
			await device.locator( "#code-value" ).fill( emergency[ 2 ] );
			await device.locator( "#code-form button" ).click();
			await expect( device.locator( "#home-closed" ) ).toBeVisible();
			await device.reload();
			await expect( device.locator( "#bar-name" ) ).toHaveText( "Kim" );
		});
		await codes.locator( "input" ).fill( emergency[ 1 ] );
		await codes.getByRole( "button" , { name: "Switch codes off" } ).click();
		await expect( codes.getByRole( "button" , { name: "Set up codes" } ) ).toBeVisible();
	});
});

test( "a PIN brings somebody back through the group link" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host , "user" , { places: 1 } );
	await another( browser , ( page ) => join( page , link , "Alex" , "123456" ) );
	await another( browser , async ( page ) => {
		await page.goto( link );
		await expect( page.locator( "#join-body" ) ).toContainText( "All places of this link are taken" );
		await expect( page.locator( "#join-form" ) ).toBeHidden();
		const enter = async ( pin ) => {
			await page.locator( "#return-name" ).fill( "alex" );
			await page.locator( "#return-pin" ).fill( pin );
			await page.locator( "#return-form button" ).click();
		};
		for ( let left = 5; left > 0; left-- ) {
			await enter( "654321" );
			await expect( page.locator( "#problem" ) ).toContainText( "does not go with" );
			await expect( page.locator( "#return-form button" ) ).toBeEnabled();
		}
		await enter( "123456" );
		await expect( page.locator( "#problem" ) ).toContainText( "too many wrong tries" );

		// An admin sees that and ends the wait.
		await owner.goto( `${host.address}/_host/people` );
		await owner.locator( "#manage-body .shell-row" ).filter( { hasText: "Alex" } ).first().click();
		const card = owner.locator( ".card" ).filter( { hasText: "Signing in more safely" } );
		await expect( card ).toContainText( "wait after too many wrong tries" );
		for ( const name of [ "End the wait" , "Press again" ] ) await card.getByRole( "button" , { name } ).click();
		await expect( card ).not.toContainText( "wait after too many wrong tries" );

		await enter( "123456" );
		await expect( page.locator( "#home-closed" ) ).toBeVisible();
		await expect( page.locator( "#notices" ) ).toContainText( "Sam ended the wait" );
		await openAccount( page , host );
		await expect( cardOf( page , "PIN for your group link" ) ).toContainText( "Your name and this PIN" );
	});
});

test( "a host that asks everybody for a second step" , async ( { browser } ) => {
	const host = await TestHost.start();
	// The command below needs the key that this makes for people who come.
	await host.client.Letting.ownerHash();
	await host.halt();
	const settings = path.join( host.folder , "config/config.yaml" );
	await writeFile( settings , ( await readFile( settings , "utf8" ) ).replace( "signing_in: {" , "signing_in: {second: everyone, " ) );
	await host.relaunch();
	try {
		await another( browser , async ( page ) => {
			await fakePasskey( page , "none" );
			await page.goto( await host.command( "owner-link" ) );
			await page.locator( "#sign-in-button" ).click();
			await expect( page.locator( "#screen-second" ) ).toBeVisible();
			await page.goto( `${host.address}/test` );
			await expect( page.locator( "#screen-second" ) ).toBeVisible();
			await switchOn( page , page.locator( "#second-codes .card" ) );
			await expect( page.locator( "#screen-second" ) ).toBeHidden();
			await openAccount( page , host );
		});
		// Somebody new, with a passkey that can only sign in.
		await another( browser , async ( page ) => {
			await fakePasskey( page , "none" );
			const link = await host.command( "invite" , "home" );
			await page.goto( link );
			await page.locator( "#join-name" ).fill( "Kim" );
			await page.locator( "#join-form button" ).click();
			await page.locator( "#recovery-later" ).click();
			await page.locator( "#passkey-later" ).click();
			await expect( page.locator( "#screen-second" ) ).toBeVisible();
			await page.locator( "#passkey-button" ).click();
			await page.locator( ".shell-app" ).first().waitFor();
			await isOpen( page );
			// It was the only one, so removing it leads back to that screen.
			await openAccount( page , host );
			const row = page.locator( "#devices-list li" ).filter( { has: page.locator( ".bi-fingerprint" ) } );
			for ( const name of [ "Remove" , "Press again" ] ) await row.getByRole( "button" , { name } ).click();
			await expect( page.locator( "#screen-second" ) ).toBeVisible();
		});
		await host.command( "owner-link" , "--reset-2fa" );
		await another( browser , async ( page ) => {
			await page.goto( await host.command( "owner-link" ) );
			await page.locator( "#sign-in-button" ).click();
			await expect( page.locator( "#screen-second" ) ).toBeVisible();
		});
	} finally {
		await host.stop();
	}
});

test( "setup on such a host asks for the second step before the keys of the backups" , async ( { browser } ) => {
	const host = await TestHost.start( { isSetUp: false , signingIn: "{second: everyone}" } );
	try {
		await another( browser , async ( page ) => {
			await fakePasskey( page );
			await startSetup( page , host );
			await page.locator( "#recovery-saved" ).click();
			await page.locator( "#passkey-later" ).click();
			await expect( page.locator( "#screen-second" ) ).toBeVisible();
			await switchOn( page , page.locator( "#second-codes .card" ) );
			await confirmKeys( page , host );
			await page.locator( "#home-empty" ).waitFor();
		});
	} finally {
		await host.stop();
	}
});

test( "the owner without anything of it signs in as before" , async ( { page , host } ) => {
	await signIn( page , await host.link() );
});
