// Two people of a kept folder whom the owner made one. Both had docs, old copies, files and the trash
// in the same instance, so their accounts there are one too. Whoever stayed has all of it.
import { anew , fill , joined , seen } from "../browser/mover.js";

// enough has a doc with old copies and a file, and one in the trash.
const COUNT = 41;

// merge has somebody come twice, and makes that one person.
export async function merge( host ) {
	const wayBack = globalThis.crypto.getRandomValues( new Uint8Array( 32 ) );
	const come = async ( name , mode , recovery ) => {
		const one = await joined( host , name );
		await one.other.Owner.replaceRecovery( recovery );
		await fill( one.other , one.account , mode , COUNT );
		return one;
	};
	// Each has IDs of their own.
	const goes = await come( "Kim" , "kim" , globalThis.crypto.getRandomValues( new Uint8Array( 32 ) ) );
	const stays = await come( "Kim again" , "again" , wayBack );
	const before = { ...await seen( goes.other , goes.account ) , ...await seen( stays.other , stays.account ) };
	const { client } = host;
	const wrong = await client.Letting.vouch();
	if ( wrong.length > 0 ) throw new Error( "the keys of Kim are not theirs" );
	await client.Owner.catchUp();
	const wanted = { from: goes.account , into: stays.account };
	await client.Union.start( wanted , await client.send( "unions.plan" , wanted ) );
	for ( const { other } of [ goes , stays ] ) {
		anew( other );
		await other.Union.keepUp();
	}
	const { items } = await client.send( "unions.list" );
	if ( items.at( -1 )?.stage !== "done" ) throw new Error( `they are not one person: ${JSON.stringify( items )}` );
	anew( stays.other );
	const after = await seen( stays.other , stays.account );
	if ( JSON.stringify( sorted( after ) ) !== JSON.stringify( sorted( before ) ) ) throw new Error( "the merge lost something" );
	anew( stays.other );
	return { account: stays.account , recovery: Buffer.from( wayBack ).toString( "base64" ) , seen: after };
}

const sorted = ( docs ) => Object.entries( docs ).sort( ( [ one ] , [ other ] ) => one < other ? -1 : 1 );
