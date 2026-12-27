// What the shell seals and signs, against the same known answers as the host.
import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect , test } from "./fixtures.js";

const known = JSON.parse( await readFile( path.join( import.meta.dirname , "../vectors.json" ) , "utf8" ) );

// opened gives a page whose shell has finished its checks.
async function opened( page ) {
	await page.goto( "/" );
	await page.waitForFunction( () => typeof Crypt === "object" );
	await page.evaluate( async () => { await Crypt.start(); } );
	return page;
}

// tryAll runs in the page and gives a line for each known answer that is wrong.
async function tryAll( known ) {
	const wrong = [];
	const hex = sodium.from_hex;
	const same = ( what , bytes , text ) => { if ( sodium.to_hex( bytes ) !== text ) wrong.push( what ); };
	// In the file, fields that are bytes are written in hex.
	const fields = ( types , values ) => {
		const wanted = types.filter( ( type ) => type !== "zero" );
		return values.map( ( value , at ) => [ "bytes" , "sized" , "hash" , "boxKey" , "signKey" ].includes( wanted[ at ] ) ? hex( value ) : value );
	};
	for ( const { label , parent , of , key } of known.subkeys ) same( `subkey ${label}` , Crypt.subkey( hex( parent ) , label , of ) , key );
	for ( const line of known.sealed ) {
		const { label } = line;
		const tied = fields( Crypt.sealed[ label ] , line.fields );
		const value = Crypt.utf8( line.value );
		same( `sealing ${label}` , Crypt.sealWith( hex( line.nonce ) , hex( line.key ) , label , tied , value ) , line.sealed );
		same( `opening ${label}` , Crypt.open( hex( line.key ) , label , tied , hex( line.sealed ) ) , sodium.to_hex( value ) );
	}
	for ( const line of known.boxes ) {
		const { label } = line;
		const tied = fields( Crypt.sealed[ label ] , line.fields );
		const value = Crypt.utf8( line.value );
		const pair = Crypt.boxPair( hex( line.secret ) );
		same( `pair for ${label}` , pair.publicKey , line.public );
		same( `box ${label}` , Crypt.sealBoxWith( hex( line.randomness ) , hex( line.nonce ) , pair.publicKey , label , tied , value ) , line.sealed );
		same( `opening box ${label}` , Crypt.openBox( pair , label , tied , hex( line.sealed ) ) , sodium.to_hex( value ) );
	}
	for ( const line of known.signatures ) {
		const { label } = line;
		const tied = fields( Crypt.signed[ label ] , line.fields );
		const signer = await Crypt.signer( hex( line.secret ) );
		same( `signer ${label}` , signer.publicKey , line.public );
		same( `bytes of ${label}` , Crypt.signedBytes( label , tied ) , sodium.to_hex( Crypt.utf8( label ) ) + "0081" + line.raw );
		if ( !await Crypt.check( signer.publicKey , label , tied , hex( line.signature ) ) ) wrong.push( `checking ${label}` );
		// Safari's signatures differ each time, so a new one is checked and not compared.
		if ( !await Crypt.check( signer.publicKey , label , tied , await Crypt.sign( signer.key , label , tied ) ) ) wrong.push( `signing ${label}` );
	}
	for ( const line of known.handshakes ) {
		const [ host , oneTime ] = [ line.host_secret , line.one_time_secret ].map( ( secret ) => Crypt.boxPair( hex( secret ) ) );
		const first = Crypt.shareFrom( hex( line.first_randomness ) , host.publicKey );
		const second = Crypt.shareFrom( hex( line.second_randomness ) , oneTime.publicKey );
		const sent = Crypt.join( Uint8Array.of( 1 ) , oneTime.publicKey , first.carrier );
		const answered = Crypt.join( Crypt.uuid( line.connection ) , second.carrier );
		same( "what the shell sends" , sent , line.sent );
		same( "what the host answers" , answered , line.answered );
		const keys = Crypt.connectionKeys( host.publicKey , sent , answered , first.secret , Crypt.receive( oneTime , second.carrier ) );
		same( "the hash of a connection" , keys.hash , line.hash );
		same( "the key to the host" , keys.toHost , line.to_host );
		same( "the key to the shell" , keys.toShell , line.to_shell );
	}
	return wrong;
}

test( "the shell gives every known answer" , async ( { page } ) => {
	await opened( page );
	expect( await page.evaluate( () => Crypt.trouble ) ).toBe( "" );
	await expect( page.locator( "#crypt-problem" ) ).toBeHidden();
	expect( known.subkeys.length + known.sealed.length + known.boxes.length + known.signatures.length + known.handshakes.length ).toBe( 77 );
	expect( await page.evaluate( tryAll , known ) ).toEqual( [] );
	const labels = await page.evaluate( () => [ Object.keys( Crypt.sealed ) , Object.keys( Crypt.signed ) ] );
	expect( new Set( labels[ 0 ] ) ).toEqual( new Set( [ ...known.sealed , ...known.boxes ].map( ( line ) => line.label ) ) );
	expect( new Set( labels[ 1 ] ) ).toEqual( new Set( known.signatures.map( ( line ) => line.label ) ) );
} );

test( "it also does without WebAssembly" , async ( { page } ) => {
	await page.addInitScript( () => { delete globalThis.WebAssembly; } );
	await opened( page );
	expect( await page.evaluate( () => [ typeof WebAssembly , Crypt.trouble ] ) ).toEqual( [ "undefined" , "" ] );
	expect( await page.evaluate( tryAll , known ) ).toEqual( [] );
} );

test( "the answers it tries at each start are the known ones" , async ( { page } ) => {
	await opened( page );
	const { subkey , sealed , box , signature } = await page.evaluate( () => KNOWN_ANSWERS );
	const { hash , ...rest } = box;
	expect( known.subkeys ).toContainEqual( subkey );
	expect( known.sealed ).toContainEqual( expect.objectContaining( sealed ) );
	expect( known.boxes ).toContainEqual( expect.objectContaining( { ...rest , hash } ) );
	expect( known.signatures ).toContainEqual( expect.objectContaining( signature ) );
} );

test( "nothing changed opens or holds" , async ( { page } ) => {
	await opened( page );
	const wrong = await page.evaluate( async () => {
		const wrong = [];
		const refuses = ( what , work ) => {
			try { work(); wrong.push( what ); } catch ( error ) { if ( !( error instanceof CannotOpen ) ) wrong.push( `${what}: ${error}` ); }
		};
		const turned = ( bytes , at ) => { const other = bytes.slice(); other[ at ] ^= 1 << at % 8; return other; };
		const [ doc , other ] = [ Transport.newId() , Transport.newId() ];
		const key = Crypt.random( 32 );
		const value = Crypt.utf8( "Milk" );

		const sealed = Crypt.seal( key , "doc.body" , [ doc , 1 ] , value );
		if ( new TextDecoder().decode( Crypt.open( key , "doc.body" , [ doc , 1 ] , sealed ) ) !== "Milk" ) wrong.push( "it does not open" );
		for ( let at = 0; at < sealed.length; at++ ) refuses( `byte ${at}` , () => Crypt.open( key , "doc.body" , [ doc , 1 ] , turned( sealed , at ) ) );
		for ( const size of [ 0 , 1 , 40 , sealed.length - 1 ] ) refuses( `${size} bytes` , () => Crypt.open( key , "doc.body" , [ doc , 1 ] , sealed.subarray( 0 , size ) ) );
		refuses( "another doc" , () => Crypt.open( key , "doc.body" , [ other , 1 ] , sealed ) );
		refuses( "another revision" , () => Crypt.open( key , "doc.body" , [ doc , 2 ] , sealed ) );
		// The same types of fields, so only the label differs.
		refuses( "another label" , () => Crypt.open( key , "account.key" , [ doc , 1 ] , sealed ) );
		refuses( "another key" , () => Crypt.open( Crypt.random( 32 ) , "doc.body" , [ doc , 1 ] , sealed ) );

		const pair = Crypt.boxPair( Crypt.random( 32 ) );
		const box = Crypt.sealBox( pair.publicKey , "owner.key" , [ 1 , doc ] , value );
		if ( new TextDecoder().decode( Crypt.openBox( pair , "owner.key" , [ 1 , doc ] , box ) ) !== "Milk" ) wrong.push( "the box does not open" );
		for ( let at = 0; at < box.length; at += at < 1088 ? 37 : 1 ) refuses( `box, byte ${at}` , () => Crypt.openBox( pair , "owner.key" , [ 1 , doc ] , turned( box , at ) ) );
		refuses( "a box of another number" , () => Crypt.openBox( pair , "owner.key" , [ 2 , doc ] , box ) );
		refuses( "a box for someone else" , () => Crypt.openBox( Crypt.boxPair( Crypt.random( 32 ) ) , "owner.key" , [ 1 , doc ] , box ) );
		refuses( "a box as a sealed value" , () => Crypt.open( key , "owner.link" , [ doc ] , box ) );
		const { carrier } = Crypt.share( pair.publicKey );
		refuses( "a secret that anyone knows" , () => Crypt.receive( pair , carrier.fill( 0 , 1088 ) ) );

		const signer = await Crypt.signer( Crypt.random( 32 ) );
		const signature = await Crypt.sign( signer.key , "owner.list" , [ "{}" ] );
		const holds = ( label , text , signature , publicKey = signer.publicKey ) => Crypt.check( publicKey , label , [ text ] , signature );
		if ( !await holds( "owner.list" , "{}" , signature ) ) wrong.push( "the signature does not hold" );
		for ( let at = 0; at < signature.length; at++ ) if ( await holds( "owner.list" , "{}" , turned( signature , at ) ) ) wrong.push( `signature, byte ${at}` );
		if ( await holds( "account.public" , "{}" , signature ) ) wrong.push( "another kind of text" );
		if ( await holds( "owner.list" , "{ }" , signature ) ) wrong.push( "another text" );
		if ( await holds( "owner.list" , "{}" , signature , ( await Crypt.signer( Crypt.random( 32 ) ) ).publicKey ) ) wrong.push( "another signer" );
		if ( signer.key.extractable ) wrong.push( "a script can read the key" );
		return wrong;
	} );
	expect( wrong ).toEqual( [] );
} );

test( "fields of the wrong kind are never sealed" , async ( { page } ) => {
	await opened( page );
	const passed = await page.evaluate( () => {
		const id = Transport.newId();
		const key = Crypt.random( 32 );
		const value = new Uint8Array( 1 );
		return [
			[ "doc.body" , [ id ] ],
			[ "doc.body" , [ id , 1 , 1 ] ],
			[ "doc.body" , [ id , -1 ] ],
			[ "doc.body" , [ id , 1.5 ] ],
			[ "doc.body" , [ id , 2 ** 53 ] ],
			[ "doc.body" , [ id , "1" ] ],
			[ "doc.body" , [ id.toUpperCase() + "0" , 1 ] ],
			[ "doc.bodies" , [ id , 1 ] ],
			[ "toString" , [] ],
			[ "record" , [ "a\ud800" , value ] ],
		].filter( ( [ label , fields ] ) => { try { Crypt.seal( key , label , fields , value ); return true; } catch ( error ) { return !( error instanceof TypeError ); } } );
	} );
	expect( passed ).toEqual( [] );
} );

// Each is the library or the browser with one thing wrong.
const BROKEN = {
	"hashes wrongly": "const hash = sodium.crypto_generichash; sodium.crypto_generichash = ( ...all ) => { const out = hash( ...all ); out[ 0 ] ^= 1; return out; };",
	"seals wrongly": "const seal = sodium.crypto_aead_xchacha20poly1305_ietf_encrypt; sodium.crypto_aead_xchacha20poly1305_ietf_encrypt = ( ...all ) => { const out = seal( ...all ); out[ 0 ] ^= 1; return out; };",
	"opens everything": "sodium.crypto_aead_xchacha20poly1305_ietf_decrypt = ( none , sealed ) => sealed.slice( 0 , -16 );",
	"shares wrongly": "const share = sodium.crypto_kem_xwing_enc_deterministic; sodium.crypto_kem_xwing_enc_deterministic = ( key , seed ) => share( key , seed.map( ( byte ) => byte ^ 1 ) );",
	"finds every signature good": "crypto.subtle.verify = async () => true;",
	"is missing": null,
};

for ( const [ name , change ] of Object.entries( BROKEN ) ) {
	test( `everything stays closed with a library that ${name}` , async ( { page } ) => {
		await page.route( "**/vendor/sodium.js*" , async ( route ) => {
			if ( change === null ) return route.abort();
			const answer = await route.fetch();
			const body = `${await answer.text()}\n;sodium.ready = sodium.ready.then( () => { ${change} } );`;
			await route.fulfill( { response: answer , body } );
		} );
		await opened( page );
		await expect( page.locator( "#crypt-problem" ) ).toContainText( "failed a check" );
		const passed = await page.evaluate( async () => {
			const key = new Uint8Array( 32 );
			const tries = {
				subkey: () => Crypt.subkey( key , "owner.sign" ),
				seal: () => Crypt.seal( key , "owner.link" , [ Transport.newId() ] , key ),
				open: () => Crypt.open( key , "owner.link" , [ Transport.newId() ] , key ),
				boxPair: () => Crypt.boxPair( key ),
				sealBox: () => Crypt.sealBox( key , "owner.key" , [ 1 , Transport.newId() ] , key ),
				openBox: () => Crypt.openBox( {} , "owner.key" , [ 1 , Transport.newId() ] , key ),
				share: () => Crypt.share( key ),
				receive: () => Crypt.receive( {} , key ),
				fingerprint: () => Crypt.fingerprint( key ),
				signer: () => Crypt.signer( key ),
				sign: () => Crypt.sign( {} , "owner.list" , [ "" ] ),
				check: () => Crypt.check( key , "owner.list" , [ "" ] , key ),
			};
			const passed = [];
			for ( const [ name , work ] of Object.entries( tries ) ) {
				try { await work(); passed.push( name ); } catch ( error ) { if ( !error.message.startsWith( "nothing can be sealed" ) ) passed.push( `${name}: ${error}` ); }
			}
			return passed;
		} );
		expect( passed ).toEqual( [] );
	} );
}

test( "a browser that is too old is told so" , async ( { page } , info ) => {
	await page.addInitScript( () => { delete JSON.rawJSON; } );
	await opened( page );
	await expect( page.locator( "#crypt-problem" ) ).toContainText( "too old" );
	expect( await page.evaluate( () => Crypt.trouble ) ).toBe( "old_browser" );
	await page.screenshot( { path: info.outputPath( "too-old.png" ) } );
} );
