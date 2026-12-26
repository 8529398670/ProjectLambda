// Somebody who is not the owner: joining, their own devices and keys, a host that lies about
// them, and getting back in with a link of the owner.
import { addPasskey , another , expect , fakePasskey , frameOf , holdersOf , isOpen , linkOf , signIn , test , typeKey } from "./fixtures.js";

test.use( { isAlone: true } );

// invite makes one as the owner's browser does, and gives its link.
async function invite( owner , host , role = "user" ) {
	await owner.goto( `${host.address}/_host/account` );
	await isOpen( owner );
	return owner.evaluate( async ( role ) => {
		const { items } = await Transport.send( "accounts.list" );
		return ( await Letting.invite( items[ 0 ].id , role ) ).link;
	} , role );
}

// join goes through the screens, and puts off what can wait.
async function join( page , link , name ) {
	await page.goto( link );
	await page.locator( "#join-name" ).fill( name );
	await page.locator( "#join-form button" ).click();
	await page.locator( "#recovery-later" ).click();
	await page.locator( "#passkey-later" ).click();
	await page.locator( ".shell-app" ).first().waitFor();
	return isOpen( page );
}

const save = ( frame , id , title ) => frame.evaluate( ( [ id , title ] ) => host.docs.create( "cards" , { title } , { id } ).then( ( doc ) => doc.id , ( { code } ) => code ) , [ id , title ] );
const read = ( frame , id ) => frame.evaluate( ( id ) => host.docs.get( "cards" , id ).then( ( doc ) => doc?.data.title ?? null , ( { code } ) => code ) , id );
const waiting = ( page ) => page.evaluate( async () => ( await Transport.send( "invites.waiting" ) ).items.map( ( { name } ) => name ) );

async function openApp( page , host ) {
	await page.goto( `${host.address}/test` );
	return frameOf( page );
}

test( "an invite gives a person of their own with keys, and the owner's browser vouches" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	for ( const part of [ "/_host/join#invite=" , "&host=" , "&owner=" , "&key=" ] ) expect( link ).toContain( part );
	await another( browser , async ( page ) => {
		await page.goto( link );
		await expect( page ).toHaveURL( `${host.address}/_host/join` );
		await expect( page.locator( "#join-heading" ) ).toHaveText( "Join Home" );
		await expect( page.locator( "#join-body" ) ).toContainText( "Sam invites you" );
		await expect( page.locator( "#join-switch" ) ).toBeHidden();
		await page.locator( "#join-name" ).fill( "Alex" );
		await page.locator( "#join-form button" ).click();
		await page.locator( "#recovery-saved" ).waitFor();
		const key = await page.evaluate( () => Recovery.shown );
		await page.locator( "#recovery-saved" ).click();
		await page.locator( "#passkey-later" ).click();
		await page.locator( ".shell-app" ).first().waitFor();
		const secret = await isOpen( page );
		expect( await holdersOf( page ) ).toEqual( [ "device" , "recovery" ] );
		expect( secret ).not.toBe( await isOpen( owner ) );

		// They see nothing of the owner's, and the owner sees nothing of theirs.
		const frame = await openApp( page , host );
		expect( await save( frame , "of-alex" , "Alex" ) ).toBe( "of-alex" );
		expect( await read( await openApp( owner , host ) , "of-alex" ) ).toBe( "not_found" );

		// Every other way in is there as for the owner.
		await another( browser , async ( device ) => {
			await typeKey( device , host.address , key );
			await device.locator( ".shell-app" ).first().waitFor();
			expect( await isOpen( device ) ).toBe( secret );
			expect( await read( await openApp( device , host ) , "of-alex" ) ).toBe( "Alex" );
		} );
		const more = await linkOf( page , host );
		expect( more ).toContain( "&key=" );
		await another( browser , async ( device ) => {
			await signIn( device , more );
			expect( await isOpen( device ) ).toBe( secret );
			// Removing it makes new keys, and what was saved before still opens.
			await page.goto( `${host.address}/_host/account` );
			await page.reload();
			await isOpen( page );
			await page.evaluate( () => Devices.end( { others: true } ) );
			expect( await isOpen( page ) ).not.toBe( secret );
			await device.goto( host.address );
			await expect( device.locator( "#screen-signed-out" ) ).toBeVisible();
		} );
		expect( await read( await openApp( page , host ) , "of-alex" ) ).toBe( "Alex" );
	} );
	// The link worked once.
	await another( browser , async ( page ) => {
		await page.goto( link );
		await expect( page.locator( "#screen-signed-out" ) ).toBeVisible();
		await expect( page.locator( "body" ) ).toContainText( "This invite does not work any more" );
	} );
	expect( await waiting( owner ) ).toEqual( [ "Alex" ] );
	await owner.goto( host.address );
	await expect.poll( () => waiting( owner ) ).toEqual( [] );
	await expect( owner.locator( "#home-wrong" ) ).toBeHidden();
} );

test( "the recovery key and a passkey can wait, and My account reminds of them" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await fakePasskey( page );
		const secret = await join( page , link , "Kim" );
		expect( await holdersOf( page ) ).toEqual( [ "device" ] );
		await addPasskey( page , host );
		await expect( page.locator( "#account-recovery" ) ).toBeVisible();
		await page.locator( "#account-recovery-button" ).click();
		await expect( page.locator( "#recovery-replaces" ) ).toBeHidden();
		await page.locator( "#recovery-saved" ).click();
		await expect.poll( () => holdersOf( page ) ).toEqual( [ "device" , "passkey" , "recovery" ] );
		await page.locator( "#account-devices" ).waitFor();
		await expect( page.locator( "#account-recovery" ) ).toBeHidden();
		expect( await isOpen( page ) ).toBe( secret );
	} );
} );

test( "the command of the host invites too, and whoever is signed in is told" , async ( { browser , host , owner } ) => {
	await owner.goto( host.address );
	await isOpen( owner );
	const link = await host.command( "invite" , "home" , "--role" , "viewer" );
	expect( link ).not.toContain( "&key=" );
	await owner.goto( link );
	await expect( owner.locator( "#join-switch" ) ).toContainText( "You are signed in as Sam here" );
	await another( browser , async ( page ) => {
		await join( page , link , "Lee" );
		expect( await save( await openApp( page , host ) , "of-lee" , "Lee" ) ).toBe( "read_only" );
	} );
	await expect( host.command( "invite" , "nowhere" ) ).rejects.toThrow( "There is no such instance" );
} );

test( "a host that puts in keys of its own is noticed" , async ( { owner , browser , host } ) => {
	// The owner's key in an invite has to be the one that the link names.
	const link = await invite( owner , host );
	// Whoever joined in another test and still waits is not looked at here.
	await owner.evaluate( () => Letting.vouch() );
	await another( browser , async ( page ) => {
		await page.addInitScript( () => {
			addEventListener( "DOMContentLoaded" , () => {
				const send = Transport.send;
				Transport.send = async function lie( verb , input ) {
					const result = await send.call( this , verb , input );
					if ( verb === "invites.look" ) result.owner_texts = [ await OwnerKey.make( new Uint8Array( 32 ) , 1 ) ];
					return result;
				};
			} );
		} );
		await page.goto( link );
		await expect( page.locator( "body" ) ).toContainText( "is not right" );
		await expect( page.locator( "#screen-join" ) ).toBeHidden();
	} );
	await another( browser , ( page ) => join( page , link , "Robin" ) );

	// What the browser of whoever invited is told has to fit to the proof.
	const vouching = ( change ) => owner.evaluate( async ( change ) => {
		const send = Transport.send;
		const vouched = [];
		Transport.send = async function lie( verb , input ) {
			if ( verb === "person.vouch" ) return void vouched.push( input.person );
			const result = await send.call( this , verb , input );
			if ( verb === "invites.waiting" ) for ( const one of result.items ) {
				if ( change === "first" ) one.first = Crypt.hashText( "another list" );
				if ( change === "proof" ) one.proof = Crypt.base64( new Uint8Array( 32 ) );
				if ( change === "person" ) one.person = Transport.newId();
			}
			return result;
		};
		try { return [ await Letting.vouch() , vouched.length ]; } finally { Transport.send = send; }
	} , change );
	await owner.goto( `${host.address}/_host/account` );
	await isOpen( owner );
	for ( const change of [ "first" , "proof" , "person" ] ) expect( await vouching( change ) , change ).toEqual( [ [ "Robin" ] , 0 ] );
	expect( await vouching( "" ) ).toEqual( [ [] , 1 ] );
} );

test( "a person's browser notices an older list, and that of somebody else" , async ( { owner , browser , host } ) => {
	const links = [ await invite( owner , host ) , await invite( owner , host ) ];
	await another( browser , ( other ) => another( browser , async ( page ) => {
		await join( other , links[ 0 ] , "Ash" );
		await join( page , links[ 1 ] , "Bo" );
		await other.goto( `${host.address}/_host/account` );
		await isOpen( other );
		const theirs = await other.evaluate( () => Transport.send( "owner.read" , { from: 1 } ) );
		await page.goto( `${host.address}/_host/account` );
		await isOpen( page );
		await page.evaluate( () => Owner.renew( undefined , [] , true ) );
		const trying = ( versions ) => page.evaluate( async ( versions ) => {
			const send = Transport.send;
			Transport.send = async function lie( verb , input ) {
				const result = await send.call( this , verb , input );
				return verb === "owner.read" ? { ...result , versions: versions ?? ( await send.call( this , verb , { from: 1 } ) ).versions.slice( 0 , 1 ) } : result;
			};
			try { await Owner.catchUp(); return "it believes that"; } catch ( { code } ) { return code; } finally { Transport.send = send; }
		} , versions );
		expect( await trying( null ) ).toBe( "owner_wrong" );
		expect( await trying( theirs.versions ) ).toBe( "owner_wrong" );
		expect( await trying( [] ) ).toBe( "owner_wrong" );
	} ) );
} );

test( "a link of the owner opens everything again, and all old devices are out" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , ( old ) => another( browser , async ( page ) => {
		const secret = await join( old , link , "Jo" );
		const frame = await openApp( old , host );
		for ( const id of [ "one" , "two" ] ) expect( await save( frame , `jo-${id}` , id ) ).toBe( `jo-${id}` );
		await old.goto( `${host.address}/_host/account` );
		await isOpen( old );
		const person = await old.evaluate( () => Owner.version.list.person );

		// The owner has a new key while they are away, and helps them still.
		await owner.goto( `${host.address}/_host/account` );
		const before = await isOpen( owner );
		await owner.evaluate( () => Owner.renew( undefined , [] , true ) );
		expect( await isOpen( owner ) ).not.toBe( before );
		const made = await owner.evaluate( async ( person ) => ( await Letting.restore( person ) ).link , person );

		await page.goto( made );
		await expect( page.locator( "#sign-in-body" ) ).toContainText( "The owner of this host brings you back" );
		await page.locator( "#sign-in-button" ).click();
		await page.locator( "#recovery-saved" ).click();
		await page.locator( "#passkey-later" ).click();
		await page.locator( ".shell-app" ).first().waitFor();
		expect( await isOpen( page ) ).not.toBe( secret );
		expect( await holdersOf( page ) ).toEqual( [ "device" , "recovery" ] );
		const again = await openApp( page , host );
		for ( const id of [ "one" , "two" ] ) expect( await read( again , `jo-${id}` ) ).toBe( id );
		expect( await save( again , "jo-three" , "three" ) ).toBe( "jo-three" );
		await old.goto( host.address );
		await expect( old.locator( "#screen-signed-out" ) ).toBeVisible();
		await another( browser , async ( late ) => {
			await late.goto( made );
			await expect( late.locator( "#screen-signed-out" ) ).toBeVisible();
		} );
	} ) );
} );

test( "a link that brings somebody back needs the owner's own signature" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , "Max" );
		await page.goto( `${host.address}/_host/account` );
		await isOpen( page );
		const person = await page.evaluate( () => Owner.version.list.person );
		for ( const lie of [ "signature" , "ends" , "person" , "nothing" ] ) {
			await owner.goto( `${host.address}/_host/account` );
			const made = await owner.evaluate( async ( person ) => ( await Letting.restore( person ) ).link , person );
			await another( browser , async ( device ) => {
				await device.goto( made );
				await device.locator( "#sign-in-button" ).waitFor();
				await device.evaluate( ( lie ) => {
					const send = Transport.send;
					Transport.send = async function change( verb , input ) {
						const result = await send.call( this , verb , input );
						if ( verb === "links.use" && lie === "nothing" ) delete result.restores;
						else if ( verb === "links.use" ) result.restores[ lie ] = { signature: `gQ${"A".repeat( 85 )}` , ends: result.restores.ends + 1 , person: Transport.newId() }[ lie ];
						return result;
					};
				} , lie );
				await device.locator( "#sign-in-button" ).click();
				await expect( device.locator( "body" ) , lie ).toContainText( "is not right" );
				expect( await device.evaluate( () => Owner.isOpen ) , lie ).toBe( false );
			} );
		}
	} );
} );

test( "a person follows the owner's new key, and not one that somebody made up" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , "Toni" );
		await owner.goto( `${host.address}/_host/account` );
		await isOpen( owner );
		await owner.evaluate( () => Owner.renew( undefined , [] , true ) );
		await page.goto( `${host.address}/_host/account` );
		await isOpen( page );
		const known = () => page.evaluate( () => Owner.version.list.owner.number );
		const newest = await owner.evaluate( () => Owner.version.list.key_number );
		await expect.poll( known ).toBe( newest );
		const sealed = await page.evaluate( async () => {
			const send = Transport.send;
			const sent = [];
			Transport.send = async function lie( verb , input ) {
				if ( verb === "owner.save" ) sent.push( input.wrap );
				const result = await send.call( this , verb , input );
				if ( verb === "owner.read" ) result.owner_texts.push( await OwnerKey.make( new Uint8Array( 32 ) , 99 , { hash: OwnerKey.read( result.owner_texts.at( -1 ) ).hash , secret: new Uint8Array( 32 ).fill( 1 ) } ) );
				return result;
			};
			try { await Owner.renew( undefined , [] , true ); return sent; } finally { Transport.send = send; }
		} );
		expect( sealed ).toEqual( [ undefined ] );
		// The next start puts it right.
		await page.reload();
		await isOpen( page );
		await expect.poll( () => page.evaluate( async () => ( await Transport.send( "owner.read" ) ).wrap?.owner ) ).toBe( newest );

		// The host puts a key of its own beside the owner's, and fields that are not in the text.
		const tricked = await page.evaluate( async () => {
			const real = OwnerKey.read( ( await Transport.send( "owner.read" ) ).owner_texts.at( -1 ) );
			const { hash } = Owner.version.list.owner;
			const text = JSON.stringify( { number: 99 , previous: null , sign: real.sign , box: Crypt.base64( OwnerKey.pair( new Uint8Array( 32 ) ).publicKey ) } );
			const evil = { text , signature: real.signature , hash , sign: real.sign , box: real.box };
			const follows = await OwnerKey.follow( [ evil ] , hash ).then( () => true , () => false );
			return { follows , evil: OwnerKey.fingerprint( OwnerKey.newestOf( [ evil ] ) ) , real: OwnerKey.fingerprint( real ) };
		} );
		expect( tricked.follows ).toBe( false );
		expect( tricked.evil ).not.toBe( tricked.real );
		expect( await owner.evaluate( () => OwnerKey.ownFingerprint() ) ).toBe( tricked.real );
	} );
} );
