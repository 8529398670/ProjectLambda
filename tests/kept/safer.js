// Somebody with everything that signs in without a link: codes, a password, a PIN and a passkey
// that opens no docs.
import { createHash , createHmac , createPrivateKey , generateKeyPairSync , sign } from "node:crypto";

const PASSWORD = "four words in a row";
const PIN = "123456";
const base64url = ( bytes ) => Buffer.from( bytes ).toString( "base64url" );
const sha256 = ( bytes ) => createHash( "sha256" ).update( bytes ).digest();

// codeOf is what an app for codes shows now for a key.
function codeOf( secret ) {
	const letters = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
	const bits = Array.from( secret , ( letter ) => letters.indexOf( letter ).toString( 2 ).padStart( 5 , "0" ) ).join( "" );
	const key = Buffer.from( bits.match( /.{8}/g ).map( ( byte ) => parseInt( byte , 2 ) ) );
	const step = Buffer.alloc( 8 );
	step.writeBigUInt64BE( BigInt( Math.floor( Date.now() / 30_000 ) ) );
	const hash = createHmac( "sha1" , key ).update( step ).digest();
	return String( ( hash.readUInt32BE( hash.at( -1 ) & 15 ) & 0x7fffffff ) % 1_000_000 ).padStart( 6 , "0" );
}

// said is what a passkey says about the connection of a client. `flags` are what it knows.
async function said( client , address , type , flags , more = [] ) {
	const challenge = base64url( await client.Transport.handshake() );
	const told = Buffer.from( JSON.stringify( { type , challenge , origin: address } ) );
	return { told , data: Buffer.concat( [ sha256( new URL( address ).hostname ) , Buffer.from( [ flags , 0 , 0 , 0 , 0 ] ) , ...more ] ) };
}

// makeSafer gives somebody who is signed in all of it, and what it takes to sign in with that.
export async function makeSafer( client , address , name , { invite , host } ) {
	await client.send( "passwords.set" , { name , password: PASSWORD } );
	const { privateKey , publicKey } = generateKeyPairSync( "ec" , { namedCurve: "P-256" } );
	const { x , y } = publicKey.export( { format: "jwk" } );
	const id = sha256( x ).subarray( 0 , 16 );
	const key = [ Buffer.from( "a5010203262001215820" , "hex" ) , Buffer.from( x , "base64url" ) , Buffer.from( "225820" , "hex" ) , Buffer.from( y , "base64url" ) ];
	const { told , data } = await said( client , address , "webauthn.create" , 0x45 , [ Buffer.alloc( 16 ) , Buffer.from( [ 0 , id.length ] ) , id , ...key ] );
	await client.send( "passkeys.add" , { client: base64url( told ) , data: base64url( data ) , name: "A passkey" } );
	const { secret } = await client.send( "second.begin" , {} );
	const { codes } = await client.send( "second.finish" , { code: codeOf( secret ) } );
	return { name , invite , host , secret , codes , passkey: { id: base64url( id ) , key: privateKey.export( { format: "jwk" } ) } };
}

// waysOf tries each of the ways in, and gives the names of those that did not work. Only one of
// them can use the code of the app, because it works once. `at` is how often the folder was opened.
export async function waysOf( open , address , { name , invite , host , secret , codes , passkey } , at ) {
	const tries = {
		"a password and a code": async ( client , device ) => client.Transport.send( "passwords.sign_in" , { name , password: PASSWORD , device , code: codeOf( secret ) } ),
		"a PIN and an emergency code": async ( client , device ) => {
			// A PIN goes only to the host that the link names.
			client.Transport.expect( host );
			return client.Transport.send( "invites.return" , { invite , name , pin: PIN , device , code: codes[ at ] } );
		},
		"a passkey": async ( client , device ) => {
			const { told , data } = await said( client , address , "webauthn.get" , 0x05 );
			const signature = sign( "sha256" , Buffer.concat( [ data , sha256( told ) ] ) , createPrivateKey( { key: passkey.key , format: "jwk" } ) );
			return client.Transport.send( "passkeys.sign_in" , { passkey: passkey.id , client: base64url( told ) , data: base64url( data ) , signature: base64url( signature ) , device } );
		},
	};
	// The app shows the same code until half a minute is over.
	if ( at > 0 ) delete tries[ "a password and a code" ];
	const wrong = [];
	for ( const [ what , work ] of Object.entries( tries ) ) {
		const client = await open();
		await work( client , await client.Device.make() ).catch( ( error ) => wrong.push( `${what}: ${error.message}` ) );
		client.Connection.end( client.Connection.current );
	}
	return wrong;
}

export { PIN };
