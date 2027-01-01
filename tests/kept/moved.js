// Somebody in a kept folder who moved to another instance, with docs of both modes, old copies, files
// and the trash. What they have there was signed in the place that they left.
import { allowFor , anew , begin , carried , fill , joined , second , seen } from "../browser/mover.js";

// enough has a doc with old copies and a file, and one in the trash.
const COUNT = 41;

// settle lets somebody join who has end-to-end docs.
export async function settle( host ) {
	const { other , account } = await joined( host , "Robin" );
	const recovery = globalThis.crypto.getRandomValues( new Uint8Array( 32 ) );
	await other.Owner.replaceRecovery( recovery );
	await fill( other , account , "sealed" , COUNT );
	return { other , account , recovery: Buffer.from( recovery ).toString( "base64" ) };
}

// move adds docs that the host can read, and then all of it goes to an instance of its own.
export async function move( host , { other , account , recovery } ) {
	anew( other );
	await allowFor( other , account );
	await fill( other , account , "readable" , COUNT );
	const before = await seen( other , account );
	const into = await begin( host.client , account , await second( host.client , "Moved to" ) );
	await carried( host , other , account );
	anew( other );
	const after = await seen( other , into );
	if ( JSON.stringify( sorted( after ) ) !== JSON.stringify( sorted( before ) ) ) throw new Error( "the move lost something" );
	anew( other );
	return { account: into , recovery , seen: after };
}

const sorted = ( docs ) => Object.entries( docs ).sort( ( [ one ] , [ other ] ) => one < other ? -1 : 1 );

// lookAtMoved opens it as that person, with their recovery key.
export async function lookAtMoved( client , { account , recovery } ) {
	await client.recover( new Uint8Array( Buffer.from( recovery , "base64" ) ) );
	anew( client );
	client.Transport.csrf = ( await client.send( "session.me" ) ).csrf;
	return seen( client , account );
}
