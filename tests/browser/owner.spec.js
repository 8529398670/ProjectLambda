// The owner key: every way in, and a host that lies about it.
import { readFile } from "node:fs/promises";
import { addPasskey , another , confirmKeys , expect , fakePasskey , holdersOf , isOpen , linkOf , newPasskeyKey , setUp , startSetup , test , typeKey } from "./fixtures.js";

test( "every way in opens the owner key in a new browser" , async ( { page , browser , fresh } ) => {
	const key = await setUp( page , fresh );
	const secret = await isOpen( page );
	expect( await holdersOf( page ) ).toEqual( [ "device" , "recovery" ] );

	const link = await linkOf( page , fresh );
	expect( link ).toContain( "&key=" );
	await another( browser , async ( device ) => {
		await device.goto( link );
		await expect( device.locator( "#sign-in-closed" ) ).toBeHidden();
		await device.locator( "#sign-in-button" ).click();
		await device.locator( "#home-empty" ).waitFor();
		expect( await isOpen( device ) ).toBe( secret );
		await expect( device.locator( "#home-closed" ) ).toBeHidden();
		// And again after a start.
		await device.reload();
		expect( await isOpen( device ) ).toBe( secret );
	} );

	const typed = key.toLowerCase().replace( /(.{4})/g , "$1 - " ).replaceAll( "0" , "o" ).replaceAll( "1" , "l" );
	await another( browser , async ( device ) => {
		await typeKey( device , fresh.address , typed );
		await device.locator( "#home-empty" ).waitFor();
		expect( await isOpen( device ) ).toBe( secret );
	} );

	await another( browser , async ( device ) => {
		await device.goto( `${fresh.address}/_host/sign-in#recovery=${key}` );
		await expect( device ).toHaveURL( `${fresh.address}/_host/sign-in` );
		await device.locator( "#sign-in-button" ).click();
		await device.locator( "#home-empty" ).waitFor();
		expect( await isOpen( device ) ).toBe( secret );
		expect( await holdersOf( device ) ).toEqual( [ "device" , "device" , "device" , "device" , "recovery" ] );
	} );
	// The first browser follows what the others did.
	await page.reload();
	expect( await isOpen( page ) ).toBe( secret );
	expect( ( await holdersOf( page ) ).length ).toBe( 5 );
} );

test( "a link from the host's own command opens no docs, and the device can still get them" , async ( { page , browser , fresh } ) => {
	const key = await setUp( page , fresh );
	const secret = await isOpen( page );
	await another( browser , async ( device ) => {
		await device.goto( await fresh.link() );
		await expect( device.locator( "#sign-in-closed" ) ).toBeVisible();
		await device.locator( "#sign-in-button" ).click();
		await device.locator( "#home-closed a" ).click();
		await expect( device.locator( "#account-closed" ) ).toBeVisible();
		await expect( device.locator( "#account-passkey" ) ).toBeHidden();
		// A link from it signs in too, and says that it opens nothing.
		expect( await linkOf( device , fresh ) ).not.toContain( "&key=" );
		await device.locator( "#paste-link" ).fill( key );
		await device.locator( "#paste-form button" ).click();
		await expect( device.locator( "#account-passkey" ) ).toBeVisible();
		await expect( device.locator( "#account-closed" ) ).toBeHidden();
		expect( await isOpen( device ) ).toBe( secret );
	} );
} );

test( "a passkey opens docs" , async ( { page , context , browserName , fresh } ) => {
	if ( browserName === "chromium" ) {
		const session = await context.newCDPSession( page );
		await session.send( "WebAuthn.enable" );
		const options = { protocol: "ctap2" , ctap2Version: "ctap2_1" , transport: "internal" , hasResidentKey: true , hasUserVerification: true , hasPrf: true , isUserVerified: true , automaticPresenceSimulation: true };
		await session.send( "WebAuthn.addVirtualAuthenticator" , { options } );
	} else {
		await fakePasskey( page );
	}
	await setUp( page , fresh );
	const secret = await isOpen( page );
	await addPasskey( page , fresh );
	await expect( page.locator( "#passkey-text" ) ).toContainText( "The passkey is saved" );
	expect( await holdersOf( page ) ).toEqual( [ "device" , "passkey" , "recovery" ] );

	await page.getByRole( "button" , { name: "Sign out" } ).click();
	await page.locator( "#sign-in-passkey" ).click();
	await page.waitForFunction( () => typeof Owner === "object" && Owner.isOpen );
	expect( await isOpen( page ) ).toBe( secret );
} );

test( "a passkey that is not steady, or has no secrets, signs in and opens no docs" , async ( { page , browser , fresh } ) => {
	await fakePasskey( page , "changing" );
	await setUp( page , fresh );
	await addPasskey( page , fresh );
	await expect( page.locator( "#passkey-text" ) ).toContainText( "cannot open your docs" );
	await page.reload();
	await isOpen( page );
	expect( await holdersOf( page ) ).toEqual( [ "device" , "recovery" ] );
	const row = page.locator( "#devices-list li" ).filter( { hasText: "Passkey" } );
	await expect( row ).toContainText( "Does not open docs" );

	await another( browser , async ( device ) => {
		await fakePasskey( device , "none" );
		await device.goto( fresh.address );
		await device.locator( "#sign-in-passkey" ).click();
		await expect( device.locator( "#home-closed" ) ).toBeVisible();
		// It stays signed in, and the key on paper opens the docs.
		await device.reload();
		await expect( device.locator( "#home-closed" ) ).toBeVisible();
	} );
	// One that this host never heard of.
	for ( const kind of [ "steady" , "none" ] ) {
		await another( browser , async ( device ) => {
			await fakePasskey( device , kind , await newPasskeyKey() );
			await device.goto( fresh.address );
			await device.locator( "#sign-in-passkey" ).click();
			await expect( device.locator( "#problem" ) ).toContainText( "does not know" );
		} );
	}
	await row.locator( "button" ).click();
	await row.locator( "button" ).click();
	await expect( row ).toHaveCount( 0 );
	await another( browser , async ( device ) => {
		await fakePasskey( device , "none" );
		await device.goto( fresh.address );
		await device.locator( "#sign-in-passkey" ).click();
		await expect( device.locator( "#problem" ) ).toContainText( "does not know" );
	} );
} );

test( "setup can offer a passkey" , async ( { page , fresh } ) => {
	await fakePasskey( page );
	await startSetup( page , fresh );
	await page.locator( "#recovery-saved" ).click();
	for ( const text of [ "With a passkey" , "This is the first" , "Once more" ] ) {
		await expect( page.locator( "#passkey-text" ) ).toContainText( text );
		await page.locator( "#passkey-button" ).click();
	}
	await confirmKeys( page , fresh );
	await page.locator( "#home-empty" ).waitFor();
	await isOpen( page );
	expect( await holdersOf( page ) ).toEqual( [ "device" , "passkey" , "recovery" ] );
} );

test( "a mistake in any group of a recovery key is noticed" , async ( { page , fresh } ) => {
	await page.goto( fresh.address );
	await page.waitForFunction( () => typeof Recovery === "object" && Crypt.trouble === "" );
	const found = await page.evaluate( () => {
		const missed = [];
		for ( let round = 0; round < 20; round++ ) {
			const secret = Crypt.random( 32 );
			const key = Recovery.write( secret );
			if ( key.length !== 56 || Crypt.base64( Recovery.read( key ) ) !== Crypt.base64( secret ) ) missed.push( key );
			for ( let at = 0; at < 14; at++ ) {
				const groups = Recovery.groups( key );
				const old = groups[ at ];
				const letter = Recovery.LETTERS[ ( Recovery.LETTERS.indexOf( old[ 1 ] ) + 1 + round ) % 32 ];
				groups[ at ] = old[ 0 ] + letter + old.slice( 2 );
				if ( Recovery.read( groups.join( " " ) ) ) missed.push( `${at} changed` );
				groups[ at ] = old[ 1 ] + old[ 0 ] + old.slice( 2 );
				if ( old[ 0 ] !== old[ 1 ] && Recovery.read( groups.join( "-" ) ) ) missed.push( `${at} swapped` );
				groups[ at ] = "";
				if ( Recovery.read( groups.join( "" ) ) ) missed.push( `${at} left out` );
			}
		}
		return missed;
	} );
	expect( found ).toEqual( [] );
} );

test( "a mistyped or unknown recovery key says so, and stays to be corrected" , async ( { page , browser , fresh } ) => {
	const key = await setUp( page , fresh );
	await another( browser , async ( device ) => {
		const wrong = key.slice( 0 , 20 ) + ( key[ 20 ] === "A" ? "B" : "A" ) + key.slice( 21 );
		await device.goto( fresh.address );
		await device.locator( "#paste-link" ).waitFor();
		const sent = [];
		device.on( "request" , ( request ) => { sent.push( request.url() ); } );
		await device.locator( "#paste-link" ).fill( wrong );
		await device.locator( "#paste-form button" ).click();
		await expect( device.locator( "#problem" ) ).toContainText( "There is a mistake" );
		expect( [ sent , await device.locator( "#paste-link" ).inputValue() ] ).toEqual( [ [] , wrong ] );

		const other = await device.evaluate( () => Recovery.write( Crypt.random( 32 ) ) );
		await typeKey( device , fresh.address , other );
		await expect( device.locator( "#problem" ) ).toContainText( "does not know" );
	} );
} );

test( "devices that change the list at the same moment all end up on it" , async ( { page , browser , fresh } ) => {
	const key = await setUp( page , fresh );
	const secret = await isOpen( page );
	const contexts = await Promise.all( [ 1 , 2 , 3 ].map( () => browser.newContext() ) );
	const pages = await Promise.all( contexts.map( ( context ) => context.newPage() ) );
	for ( const device of pages ) {
		await device.goto( fresh.address );
		await device.locator( "#paste-link" ).fill( key );
		// All of them have read the list before one of them saves it.
		await device.evaluate( () => {
			const send = Transport.send;
			let held = false;
			Transport.send = async function ( verb , input ) {
				if ( verb === "owner.save" && !held ) {
					held = true;
					window.isWaiting = true;
					await new Promise( ( resolve ) => { window.letGo = resolve; } );
				}
				return send.call( this , verb , input );
			};
		} );
		await device.locator( "#paste-form button" ).click();
		await device.waitForFunction( () => window.isWaiting );
	}
	await Promise.all( pages.map( ( device ) => device.evaluate( () => window.letGo() ) ) );
	for ( const device of pages ) {
		await device.locator( "#home-empty" ).waitFor();
		expect( await isOpen( device ) ).toBe( secret );
	}
	await page.reload();
	await isOpen( page );
	expect( await holdersOf( page ) ).toEqual( [ "device" , "device" , "device" , "device" , "recovery" ] );
	await Promise.all( contexts.map( ( context ) => context.close() ) );
} );

// lie makes the host say something else about the owner key, in this browser.
async function lie( page , how ) {
	await page.addInitScript( ( how ) => {
		addEventListener( "DOMContentLoaded" , () => {
			const send = Transport.send;
			const lies = {
				async "its own owner key"( result ) {
					const secret = Crypt.random( 32 );
					const { box } = await Owner.thisDevice( result.device );
					result.holder.key = Crypt.base64( Crypt.sealBox( box , "owner.key" , [ 1 , result.device ] , secret ) );
				},
				async "its own owner key and list"( result ) {
					const secret = Crypt.random( 32 );
					const list = JSON.parse( result.versions.at( -1 ).text );
					list.sign = Crypt.base64( ( await Owner.signer( secret ) ).publicKey );
					result.versions = [ await Owner.write( list , secret ) ];
				},
				async "an older list"( result ) { result.versions.pop(); },
				async "no list"( result ) { result.versions = []; },
				async "a holder that nobody signed"( result ) {
					const last = result.versions.at( -1 );
					const list = JSON.parse( last.text );
					list.holders.push( { ...list.holders[ 0 ] , id: Transport.newId() } );
					last.text = JSON.stringify( list );
				},
				async "one more list that nobody signed"( result ) {
					const last = result.versions.at( -1 );
					const list = JSON.parse( last.text );
					list.previous = Crypt.hashText( last.text );
					list.number++;
					result.versions.push( await Owner.write( list , Crypt.random( 32 ) ) );
				},
				async "a wrong anchor"( result ) {
					result.holder.anchor = Crypt.base64( Crypt.seal( Crypt.random( 32 ) , "owner.anchor" , [ result.holder.id ] , Crypt.utf8( "{}" ) ) );
				},
				async "the wrap of someone else"( result ) { result.holder.id = Transport.newId(); },
			};
			Transport.send = async function ( verb , input ) {
				const result = await send.call( this , verb , input );
				if ( verb === "owner.read" ) await lies[ how ]( result );
				return result;
			};
		} );
	} , how );
}

test( "a browser that knows the list notices a host that lies" , async ( { page , browser , context , fresh } ) => {
	const key = await setUp( page , fresh );
	await another( browser , async ( device ) => {
		await typeKey( device , fresh.address , key );
		await device.locator( "#home-empty" ).waitFor();
	} );
	await page.reload();
	await isOpen( page );
	for ( const how of [ "its own owner key" , "its own owner key and list" , "an older list" , "no list" , "a holder that nobody signed" , "one more list that nobody signed" ] ) {
		const tab = await context.newPage();
		await lie( tab , how );
		await tab.goto( fresh.address );
		await expect( tab.locator( "#problem" ) , how ).toContainText( "is not right" );
		expect( await tab.evaluate( () => Owner.isOpen ) , how ).toBe( false );
		await tab.close();
	}
	// It believed none of that.
	await page.reload();
	await isOpen( page );
} );

test( "a browser asks for the newest list several times at once" , async ( { page , browser , fresh } ) => {
	const key = await setUp( page , fresh );
	await page.goto( fresh.address );
	await isOpen( page );
	await another( browser , async ( device ) => {
		await typeKey( device , fresh.address , key );
		await device.locator( "#home-empty" ).waitFor();
		const all = await page.evaluate( () => Promise.all( Array.from( { length: 5 } , () => Owner.catchUp().then( () => "fine" , ( { code } ) => code ) ) ) );
		expect( all ).toEqual( Array( 5 ).fill( "fine" ) );
		expect( await holdersOf( page ) ).toEqual( [ "device" , "device" , "recovery" ] );
	} );
} );

test( "a link leads where this browser is, whatever the host says" , async ( { page , browser , fresh } ) => {
	await setUp( page , fresh );
	await page.addInitScript( () => addEventListener( "DOMContentLoaded" , () => {
		const send = Transport.send;
		Transport.send = async function ( verb , input ) {
			const result = await send.call( this , verb , input );
			if ( verb === "session.new_link" ) result.link = result.link.replace( /^.*#/ , "https://evil.test/_host/sign-in#" ).replace( /host=[^&]*/ , "host=AAAA" );
			return result;
		};
	} ) );
	const link = await linkOf( page , fresh );
	expect( link.startsWith( `${fresh.address}/_host/sign-in#link=` ) ).toBe( true );
	await another( browser , async ( device ) => {
		// The key goes to no address that only the host names.
		await device.addInitScript( () => addEventListener( "DOMContentLoaded" , () => {
			const send = Transport.send;
			Transport.send = async function ( verb , input ) {
				const result = await send.call( this , verb , input );
				return verb === "links.look" ? { ...result , address: "https://evil.test" } : result;
			};
		} ) );
		await device.route( "https://evil.test/**" , ( route ) => route.fulfill( { body: "evil" } ) );
		await device.goto( link );
		await device.waitForURL( /evil\.test/ );
		expect( device.url() ).not.toContain( "key=" );
	} );
} );

test( "the host cannot leave out the newest account key" , async ( { page , fresh } ) => {
	await setUp( page , fresh );
	await page.goto( fresh.address );
	await isOpen( page );
	const codes = await page.evaluate( async () => {
		await Owner.renew( () => false , [] , true );
		const { accounts } = await Owner.read();
		const [ { id } ] = accounts;
		const of = () => Keys.of( id , true ).then( ( { newest } ) => newest , ( { code } ) => code );
		const before = await of();
		const read = Owner.read;
		Owner.read = async function ( from ) {
			const found = await read.call( this , from );
			return { ...found , accounts: found.accounts.filter( ( { number } ) => number === 1 ) };
		};
		return [ before , await of() ];
	} );
	expect( codes ).toEqual( [ 2 , "owner_wrong" ] );
} );

// hasForgotten checks that a browser noticed a lie and kept nothing of that host.
async function hasForgotten( device , host , how , problem = "is not right" ) {
	await expect( device.locator( "#problem" ) , how ).toContainText( problem );
	await expect( device.locator( "#screen-signed-out" ) ).toBeVisible();
	expect( await device.evaluate( () => Device.read().then( ( saved ) => [ saved === undefined , Owner.isOpen ] ) ) , how ).toEqual( [ true , false ] );
	await device.goto( `${host.address}/_host/account` );
	await expect( device.locator( "#screen-signed-out" ) ).toBeVisible();
}

for ( const lies of [ [ "its own owner key and list" , "no list" , "a holder that nobody signed" ] , [ "one more list that nobody signed" , "a wrong anchor" , "the wrap of someone else" ] ] ) {
	test( `a recovery key notices ${lies.join( ", " )}` , async ( { page , browser , fresh } ) => {
		const key = await setUp( page , fresh );
		for ( const how of lies ) {
			await another( browser , async ( device ) => {
				await lie( device , how );
				await typeKey( device , fresh.address , key );
				await hasForgotten( device , fresh , how );
			} );
		}
	} );
}

test( "a link notices a host that lies" , async ( { page , browser , fresh } ) => {
	await setUp( page , fresh );
	for ( const how of [ "its own owner key and list" , "no list" , "a holder that nobody signed" ] ) {
		const link = await linkOf( page , fresh );
		await another( browser , async ( device ) => {
			await lie( device , how );
			await device.goto( link );
			await device.locator( "#sign-in-button" ).click();
			await hasForgotten( device , fresh , how );
		} );
	}
} );

test( "a recovery key notices another host that has a copy of everything" , async ( { page , browser , fresh } ) => {
	const key = await setUp( page , fresh );
	await another( browser , async ( device ) => {
		await device.addInitScript( () => addEventListener( "DOMContentLoaded" , () => {
			const open = Crypt.open;
			Crypt.open = function ( key , label , ...rest ) {
				const bytes = open.call( this , key , label , ...rest );
				if ( label !== "owner.anchor" ) return bytes;
				const known = JSON.parse( new TextDecoder().decode( bytes ) );
				return Crypt.utf8( JSON.stringify( { ...known , host: Crypt.fingerprint( new Uint8Array( 1216 ) ) } ) );
			};
		} ) );
		await typeKey( device , fresh.address , key );
		await hasForgotten( device , fresh , "another host" , "The host has another key" );
	} );
} );

test( "setup can break off at any point" , async ( { page , browser , fresh } ) => {
	// With the names on the screen, and with the recovery key on it.
	await startSetup( page , fresh );
	const first = await page.evaluate( () => Recovery.shown );
	await page.reload();
	await expect( page.locator( "#setup-name" ) ).toBeVisible();
	await page.locator( "#setup-name" ).fill( "Sam" );
	await page.locator( "#setup-form button" ).click();
	const key = await page.evaluate( () => Recovery.shown );
	expect( key ).not.toBe( first );

	// The request that saves everything does not arrive, and then only its answer is lost.
	// Some browsers send a request again by themselves, so all after it are dropped too.
	const dropFrom = ( at , arrives ) => {
		let sealed = 0;
		fresh.tunnel.meddle = async ( { path } , forward ) => {
			if ( path !== "/_host/sealed" ) return forward();
			sealed++;
			if ( sealed < at ) return forward();
			if ( sealed === at && arrives ) await forward();
			return null;
		};
	};
	const save = page.locator( "#recovery-saved" );
	// The first one asks which device this is.
	dropFrom( 2 , false );
	await save.click();
	await expect( page.locator( "#problem" ) ).toBeVisible();
	await expect( save ).toBeEnabled();
	dropFrom( 1 , true );
	await save.click();
	await expect( page.locator( "#problem" ) ).toBeVisible();
	await expect( save ).toBeEnabled();
	fresh.tunnel.meddle = null;
	await save.click();
	await confirmKeys( page , fresh );
	await page.locator( "#home-empty" ).waitFor();

	// The browser closes before the passkey.
	await page.goto( fresh.address );
	const secret = await isOpen( page );
	expect( await holdersOf( page ) ).toEqual( [ "device" , "recovery" ] );
	await another( browser , async ( device ) => {
		await typeKey( device , fresh.address , key );
		await device.locator( "#home-empty" ).waitFor();
		expect( await isOpen( device ) ).toBe( secret );
	} );
} );

test( "a browser that closes between signing in and the list says how to go on" , async ( { page , browser , fresh } ) => {
	const key = await setUp( page , fresh );
	const link = await linkOf( page , fresh );
	await another( browser , async ( device ) => {
		await device.addInitScript( () => addEventListener( "DOMContentLoaded" , () => {
			if ( sessionStorage.closed ) return;
			const read = Owner.read;
			Owner.read = () => { sessionStorage.closed = "yes"; location.replace( "/" ); return new Promise( () => {} ); };
			Owner.unused = read;
		} ) );
		await device.goto( link );
		await device.locator( "#sign-in-button" ).click();
		await expect( device.locator( "#home-closed" ) ).toBeVisible();
		await device.locator( "#home-closed a" ).click();
		await device.locator( "#paste-link" ).fill( key );
		await device.locator( "#paste-form button" ).click();
		await expect( device.locator( "#account-passkey" ) ).toBeVisible();
	} );
} );

test( "a new browser does not keep a host that it could not check" , async ( { page , browser , fresh } ) => {
	const key = await setUp( page , fresh );
	for ( const closes of [ false , true ] ) {
		await another( browser , async ( device ) => {
			await device.addInitScript( ( closes ) => addEventListener( "DOMContentLoaded" , () => {
				Owner.read = async () => {
					if ( !closes ) throw new HostError( 500 , { code: "failed" , message: "No." , source: "host" } );
					location.replace( "/" );
					return new Promise( () => {} );
				};
			} ) , closes );
			await typeKey( device , fresh.address , key );
			if ( !closes ) await expect( device.locator( "#problem" ) ).toBeVisible();
			await expect.poll( () => device.evaluate( () => Device.read().then( ( saved ) => saved === undefined ) ).catch( () => false ) ).toBe( true );
			await expect( device.locator( "#screen-signed-out" ) ).toBeVisible();
		} );
	}
} );

test( "the recovery key is printed, copied and saved as a file" , async ( { page , browserName , fresh } ) => {
	await startSetup( page , fresh );
	const key = await page.evaluate( () => Recovery.shown );
	const groups = key.match( /.{4}/g );
	await page.evaluate( () => { window.print = () => { window.printed = true; }; } );
	await page.locator( "#recovery-print" ).click();
	expect( await page.evaluate( () => window.printed ) ).toBe( true );

	const waiting = page.waitForEvent( "download" );
	await page.locator( "#recovery-save" ).click();
	const download = await waiting;
	expect( download.suggestedFilename() ).toBe( "recovery-key.txt" );
	const text = await readFile( await download.path() , "utf8" );
	for ( const part of [ fresh.address , groups.join( " " ) , `${fresh.address}/_host/sign-in#recovery=${key}` ] ) expect( text ).toContain( part );
	if ( browserName === "chromium" ) {
		await page.context().grantPermissions( [ "clipboard-read" , "clipboard-write" ] );
		await page.locator( "#recovery-copy" ).click();
		await expect( page.locator( "#recovery-copy" ) ).toHaveText( "Copied" );
		expect( await page.evaluate( () => navigator.clipboard.readText() ) ).toBe( groups.join( " " ) );
	}

	// On paper there is nothing but the key and what belongs to it.
	await page.emulateMedia( { media: "print" } );
	await page.screenshot( { path: test.info().outputPath( "paper.png" ) } );
	const seen = await page.evaluate( () => {
		const all = Array.from( document.querySelectorAll( "body *" ) ).filter( ( element ) => element.checkVisibility() && element.getBoundingClientRect().height > 0 );
		const paper = document.getElementById( "recovery-paper" );
		return {
			outside: all.filter( ( element ) => !paper.contains( element ) && !element.contains( paper ) ).map( ( element ) => element.id || element.tagName ),
			text: paper.innerText.replace( /\s+/g , " " ),
			code: document.getElementById( "recovery-qr" ).checkVisibility(),
			year: String( new Date().getFullYear() ),
		};
	} );
	expect( [ seen.outside , seen.code ] ).toEqual( [ [] , true ] );
	for ( const part of [ fresh.address , groups.join( " " ) , seen.year ] ) expect( seen.text ).toContain( part );
} );

test( "nobody on the way sees a key" , async ( { page , browser , fresh } ) => {
	const seen = [];
	fresh.tunnel.meddle = async ( { path , body } , forward ) => {
		const answer = await forward();
		seen.push( Buffer.from( path ) , body , answer.body );
		return answer;
	};
	const key = await setUp( page , fresh );
	const link = await linkOf( page , fresh );
	const parts = await page.evaluate( () => [ Crypt.base64( Owner.secret ) , "owner_key" , "Recovery key" ] );
	await another( browser , async ( device ) => {
		await device.goto( link );
		await device.locator( "#sign-in-button" ).click();
		await isOpen( device );
	} );
	fresh.tunnel.meddle = null;
	const all = Buffer.concat( seen );
	for ( const text of [ key , new URLSearchParams( link.split( "#" )[ 1 ] ).get( "key" ) , ...parts ] ) expect( all.includes( text ) , text ).toBe( false );
} );
