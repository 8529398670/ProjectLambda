// The devices part of My account: ending devices, new keys for everyone who stays, and
// signing out.
import { addPasskey , another , breakCalls , expect , fakePasskey , frameOf , holdersOf , isOpen , linkOf , mendCalls , setUp , signIn , test , typeKey } from "./fixtures.js";
import { TestHost } from "./host.js";

// Most of these start several browsers, one after the other.
test.slow();

const rowOf = ( page , name ) => page.locator( "#devices-list li" ).filter( { hasText: name } );

// press presses a button that asks to be pressed again.
async function press( button ) {
	await button.click();
	await expect( button ).toHaveText( "Press again" );
	await button.click();
}

async function openAccount( page , host ) {
	await page.goto( `${host.address}/_host/account` );
	await page.locator( "#account-devices" ).waitFor();
}

// enter signs in a new browser with a link that opens docs.
async function enter( device , page , host ) {
	await device.goto( await linkOf( page , host ) );
	await device.locator( "#sign-in-button" ).click();
	await device.locator( "#home-empty" ).waitFor();
	return isOpen( device );
}

const numbersOf = ( page ) => page.evaluate( async () => {
	const { accounts } = await Owner.read();
	return [ Owner.version.list.key_number , accounts.map( ( { number } ) => number ) ];
} );

// opensAccounts says whether every account's key opens with the secret of this browser.
const opensAccounts = ( page ) => page.evaluate( async () => {
	const { accounts } = await Owner.read();
	const key = Crypt.subkey( Owner.secret , "owner.accounts" );
	return accounts.every( ( { id , number , key: sealed } ) => Crypt.open( key , "account.key" , [ id , number ] , Crypt.fromBase64( sealed ) ).length === 32 );
} );

test( "a removed device is out, and nothing it has opens the new secret" , async ( { page , browser , fresh } ) => {
	const key = await setUp( page , fresh );
	const secret = await isOpen( page );
	await another( browser , async ( device ) => {
		expect( await enter( device , page , fresh ) ).toBe( secret );
		await openAccount( page , fresh );
		await expect( page.locator( "#devices-list li" ) ).toHaveCount( 3 );
		await expect( rowOf( page , "This device" ).getByRole( "button" ) ).toHaveCount( 0 );
		// One press does nothing yet.
		await rowOf( page , "Last used" ).getByRole( "button" ).click();
		expect( await holdersOf( page ) ).toEqual( [ "device" , "device" , "recovery" ] );
		await rowOf( page , "Last used" ).getByRole( "button" ).click();
		await expect( page.locator( "#devices-list li" ) ).toHaveCount( 2 );
		await expect( page.locator( "#devices-others" ) ).toBeHidden();

		// A line with this browser's key for signing, which others know, is not its own.
		expect( await page.evaluate( async () => {
			const { list } = Owner.version;
			const isOwn = await Owner.own();
			const own = list.holders.filter( isOwn );
			return [ own.length , isOwn( { ...own[ 0 ] , box: "A".repeat( 22 ) } ) , isOwn( { ...own[ 0 ] , sign: "A".repeat( 43 ) } ) ];
		} ) ).toEqual( [ 1 , false , false ] );
		const renewed = await isOpen( page );
		expect( renewed ).not.toBe( secret );
		expect( await holdersOf( page ) ).toEqual( [ "device" , "recovery" ] );
		expect( await numbersOf( page ) ).toEqual( [ 2 , [ 1 , 2 ] ] );
		expect( await opensAccounts( page ) ).toBe( true );

		// With everything that the host has, the old device still gets nowhere.
		const found = await page.evaluate( () => Owner.read( 1 ) );
		const opened = await device.evaluate( async ( { versions , accounts , holder } ) => {
			const works = async ( work ) => { try { await work(); return true; } catch { return false; } };
			const pair = await Crypt.deviceBox( await Device.read() );
			const list = JSON.parse( versions.at( -1 ).text );
			const newest = accounts.at( -1 );
			return [
				await works( () => Crypt.openBox( pair , "owner.key" , [ list.key_number , holder.id ] , Crypt.fromBase64( holder.key ) ) ),
				await works( () => Owner.checkSecret( { list } , Owner.secret ) ),
				await works( () => Crypt.open( Crypt.subkey( Owner.secret , "owner.accounts" ) , "account.key" , [ newest.id , newest.number ] , Crypt.fromBase64( newest.key ) ) ),
			];
		} , found );
		expect( opened ).toEqual( [ false , false , false ] );
		expect( await device.evaluate( () => Transport.send( "owner.read" ).catch( ( { code } ) => code ) ) ).toBe( "not_signed_in" );
		await device.reload();
		await expect( device.locator( "#screen-signed-out" ) ).toBeVisible();
	} );
	// Whoever stays gets in as before.
	const renewed = await isOpen( page );
	await page.reload();
	expect( await isOpen( page ) ).toBe( renewed );
	await another( browser , async ( device ) => {
		await typeKey( device , fresh.address , key );
		await device.locator( "#home-empty" ).waitFor();
		expect( await isOpen( device ) ).toBe( renewed );
	} );
} );

test( "a device goes off the list even if the host says nothing of it" , async ( { page , browser , fresh } ) => {
	await setUp( page , fresh );
	await another( browser , async ( device ) => {
		await enter( device , page , fresh );
		await page.addInitScript( () => addEventListener( "DOMContentLoaded" , () => {
			const send = Transport.send;
			Transport.send = async function ( verb , input ) {
				const result = await send.call( this , verb , input );
				if ( verb === "owner.read" ) {
					result.is_due = false;
					for ( const holder of result.holders ) holder.gone = false;
				}
				if ( verb === "devices.list" && window.hides ) result.devices = result.devices.filter( ( { is_this } ) => is_this );
				return result;
			};
		} ) );
		await openAccount( page , fresh );
		await isOpen( page );
		expect( await holdersOf( page ) ).toEqual( [ "device" , "device" , "recovery" ] );
		// The host cannot give the name of one device to another.
		const shown = await page.evaluate( async () => {
			const send = Transport.send;
			Transport.send = async function ( verb , input ) {
				const result = await send.call( this , verb , input );
				if ( verb === "devices.list" ) for ( const device of result.devices ) Object.assign( device , { name: "Wrong" , is_this: !device.is_this } );
				return result;
			};
			await Devices.show();
			Transport.send = send;
			const own = Crypt.base64( ( await Device.read() ).sign );
			return Devices.shown.map( ( { id , name , is_this } ) => [ name === "Wrong" , is_this === ( Owner.version.list.holders.find( ( holder ) => holder.id === id ).sign === own ) ] );
		} );
		expect( shown ).toEqual( [ [ false , true ] , [ false , true ] ] );
		// It is in the list, and its row still works.
		await page.evaluate( () => { window.hides = true; return Devices.show(); } );
		await expect( page.locator( "#devices-list li" ) ).toHaveCount( 3 );
		await page.evaluate( () => { window.hides = false; return Devices.show(); } );
		await press( page.locator( "#devices-list li" ).filter( { hasText: "Last used" } ).getByRole( "button" ) );
		await expect( page.locator( "#devices-list li" ) ).toHaveCount( 2 );
		expect( await holdersOf( page ) ).toEqual( [ "device" , "recovery" ] );
		expect( ( await numbersOf( page ) )[ 0 ] ).toBe( 2 );
	} );
} );

test( "the page of a removed device closes at its next call" , async ( { page , browser } ) => {
	// Its own host, because the owner's keys change too.
	const host = await TestHost.start();
	const context = await browser.newContext( { baseURL: host.address } );
	try {
		await signIn( page , await host.link() );
		const device = await context.newPage();
		await signIn( device , await host.link() );
		await device.goto( "/test" );
		const frame = await frameOf( device );
		await page.goto( `${host.address}/_host/account` );
		await press( page.locator( "#devices-others" ) );
		// Itself and the recovery key.
		await expect( page.locator( "#devices-list li" ) ).toHaveCount( 2 );
		await frame.evaluate( () => { host.docs.list( "cards" ).catch( () => {} ); } );
		await expect( device.locator( "#screen-signed-out" ) ).toBeVisible();
		await expect( device.locator( "iframe" ) ).toHaveCount( 0 );
	} finally {
		await context.close();
		await host.stop();
	}
} );

test( "a device that opens no docs can end another, and the next start makes new keys" , async ( { page , browser , fresh } ) => {
	await setUp( page , fresh );
	const secret = await isOpen( page );
	await another( browser , async ( lost ) => {
		await enter( lost , page , fresh );
		await another( browser , async ( closed ) => {
			await closed.goto( await fresh.link() );
			await closed.locator( "#sign-in-button" ).click();
			await closed.locator( "#home-closed" ).waitFor();
			await openAccount( closed , fresh );
			await expect( rowOf( closed , "This device" ) ).toContainText( "Does not open docs" );
			// The one used last comes first.
			await press( rowOf( closed , "Last used" ).first().getByRole( "button" ) );
			await expect( closed.locator( "#devices-list li" ) ).toHaveCount( 2 );
		} );
		await lost.reload();
		await expect( lost.locator( "#screen-signed-out" ) ).toBeVisible();
	} );
	// Two tabs start at the same moment, and one of them makes the keys.
	expect( await isOpen( page ) ).toBe( secret );
	const tab = await page.context().newPage();
	await Promise.all( [ page.goto( fresh.address ) , tab.goto( fresh.address ) ] );
	await expect( async () => {
		const both = [ await isOpen( page ) , await isOpen( tab ) ];
		expect( both[ 0 ] ).toBe( both[ 1 ] );
		expect( both[ 0 ] ).not.toBe( secret );
	} ).toPass();
	expect( await numbersOf( page ) ).toEqual( [ 2 , [ 1 , 2 ] ] );
	expect( await holdersOf( page ) ).toEqual( [ "device" , "recovery" ] );
} );

test( "a start at an app makes the new keys too" , async ( { page , browser } ) => {
	const host = await TestHost.start();
	try {
		await signIn( page , await host.link() );
		await page.goto( `${host.address}/` );
		await isOpen( page );
		await another( browser , async ( device ) => {
			await signIn( device , await host.link() );
			await device.goto( `${host.address}/` );
			await isOpen( device );
			// It ends, and nobody makes new keys for now.
			await device.evaluate( () => Transport.send( "session.sign_out" ) );
		} );
		await page.goto( `${host.address}/test` );
		await frameOf( page );
		await expect.poll( () => page.evaluate( () => Owner.version?.list.key_number ) ).toBe( 2 );
	} finally {
		await host.stop();
	}
} );

test( "a device follows a new secret that another one made" , async ( { page , browser , fresh } ) => {
	await fakePasskey( page );
	const key = await setUp( page , fresh );
	await addPasskey( page , fresh );
	await expect( rowOf( page , "Passkey" ) ).toHaveCount( 1 );
	await another( browser , async ( device ) => {
		await enter( device , page , fresh );
		// The passkey is removed there, while this one is open with the old secret.
		await openAccount( device , fresh );
		await press( rowOf( device , "Passkey" ).getByRole( "button" ) );
		await expect( rowOf( device , "Passkey" ) ).toHaveCount( 0 );
		const renewed = await isOpen( device );
		expect( await isOpen( page ) ).not.toBe( renewed );
		const link = await page.evaluate( async () => {
			await Account.makeLink( document.getElementById( "device-button" ) );
			return document.getElementById( "device-link" ).value;
		} );
		expect( await isOpen( page ) ).toBe( renewed );
		// It counts after a new start too, whatever the host says then.
		expect( await page.evaluate( async () => ( await Device.read() ).list.number === Owner.version.number ) ).toBe( true );
		await another( browser , async ( third ) => {
			await third.goto( link );
			await third.locator( "#sign-in-button" ).click();
			await third.locator( "#home-empty" ).waitFor();
			expect( await isOpen( third ) ).toBe( renewed );
		} );
	} );
	await another( browser , async ( device ) => {
		await fakePasskey( device );
		await device.goto( fresh.address );
		await device.locator( "#sign-in-passkey" ).click();
		await expect( device.locator( "#problem" ) ).toContainText( "does not know" );
		await typeKey( device , fresh.address , key );
		await device.locator( "#home-empty" ).waitFor();
	} );
} );

test( "a new recovery key ends the old one, and a passkey stays" , async ( { page , browser , fresh } ) => {
	await fakePasskey( page );
	const old = await setUp( page , fresh );
	const secret = await isOpen( page );
	await addPasskey( page , fresh );
	await expect( page.locator( "#devices-list li" ) ).toHaveCount( 3 );
	const replace = rowOf( page , "Recovery key" ).getByRole( "button" );
	await replace.click();
	await expect( page.locator( "#recovery-replaces" ) ).toBeVisible();
	await page.locator( "#recovery-keep" ).click();
	await expect( page.locator( "#devices-list li" ) ).toHaveCount( 3 );
	expect( await isOpen( page ) ).toBe( secret );

	await replace.click();
	const key = await page.evaluate( () => Recovery.shown );
	expect( key ).not.toBe( old );
	await page.locator( "#recovery-saved" ).click();
	await expect( page.locator( "#account-devices" ) ).toBeVisible();
	expect( await holdersOf( page ) ).toEqual( [ "device" , "passkey" , "recovery" ] );
	const renewed = await isOpen( page );
	expect( renewed ).not.toBe( secret );

	await another( browser , async ( device ) => {
		await typeKey( device , fresh.address , old );
		await expect( device.locator( "#problem" ) ).toContainText( "does not know" );
		await typeKey( device , fresh.address , key );
		await device.locator( "#home-empty" ).waitFor();
		expect( await isOpen( device ) ).toBe( renewed );
	} );
	await another( browser , async ( device ) => {
		await fakePasskey( device );
		await device.goto( fresh.address );
		await device.locator( "#sign-in-passkey" ).click();
		expect( await isOpen( device ) ).toBe( renewed );
	} );
} );

test( "new keys that break off leave the old state or the new one" , async ( { page , browser , fresh } ) => {
	const old = await setUp( page , fresh );
	const secret = await isOpen( page );
	await openAccount( page , fresh );
	await rowOf( page , "Recovery key" ).getByRole( "button" ).click();
	const key = await page.evaluate( () => Recovery.shown );
	const save = page.locator( "#recovery-saved" );

	// The change does not arrive.
	await breakCalls( page , "^owner.save$" );
	await save.click();
	await expect( page.locator( "#problem" ) ).toBeVisible();
	await mendCalls( page );
	expect( await isOpen( page ) ).toBe( secret );
	expect( await numbersOf( page ) ).toEqual( [ 1 , [ 1 ] ] );
	await another( browser , async ( device ) => {
		await typeKey( device , fresh.address , old );
		await device.locator( "#home-empty" ).waitFor();
		expect( await isOpen( device ) ).toBe( secret );
	} );

	// It arrives, and only the answer is lost.
	await page.evaluate( () => {
		const send = Transport.send;
		Transport.send = async function ( verb , input ) {
			const result = await send.call( this , verb , input );
			if ( verb !== "owner.save" ) return result;
			Transport.send = send;
			throw new HostError( 0 , { code: "offline" , message: "Lost." , source: "browser" } );
		};
	} );
	await save.click();
	await expect( page.locator( "#problem" ) ).toBeVisible();
	await expect( save ).toBeEnabled();
	await save.click();
	await expect( page.locator( "#devices-list" ) ).toBeVisible();
	expect( await opensAccounts( page ) ).toBe( true );
	const [ number , accounts ] = await numbersOf( page );
	expect( accounts.length ).toBe( number );
	const renewed = await isOpen( page );
	expect( renewed ).not.toBe( secret );
	await page.reload();
	expect( await isOpen( page ) ).toBe( renewed );
	await another( browser , async ( device ) => {
		await typeKey( device , fresh.address , key );
		await device.locator( "#home-empty" ).waitFor();
		expect( await isOpen( device ) ).toBe( renewed );
	} );
} );

test( "signing out leaves nothing in the browser and needs no new keys" , async ( { page , browser , fresh } ) => {
	await setUp( page , fresh );
	const secret = await isOpen( page );
	const left = ( device ) => device.evaluate( async () => {
		let count;
		await Device.change( ( store ) => { count = store.count(); } );
		return [ count.result , localStorage.length , sessionStorage.length ];
	} );
	for ( const isLost of [ false , true ] ) {
		await another( browser , async ( device ) => {
			await enter( device , page , fresh );
			await openAccount( device , fresh );
			// Without the first half, the next start of another device cleans up.
			if ( isLost ) await breakCalls( device , "^owner.save$" );
			await device.locator( "#sign-out-button" ).click();
			await expect( device.locator( "#screen-signed-out" ) ).toBeVisible();
			expect( await left( device ) ).toEqual( [ 0 , 0 , 0 ] );
		} );
		await page.reload();
		await isOpen( page );
		// New keys are made right after the start.
		await page.evaluate( () => Owner.open() );
		expect( await isOpen( page ) === secret ).toBe( !isLost );
		expect( await holdersOf( page ) ).toEqual( [ "device" , "recovery" ] );
	}
} );
