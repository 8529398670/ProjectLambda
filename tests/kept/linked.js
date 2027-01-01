// Two instances of a kept folder that are linked. Somebody of one is a guest in the other, and has docs of
// their own and some that the owner shares with them there.
import { anew , joined , second } from "../browser/mover.js";

const TICKS = { sees: true , shares: true , opens: true , counts: true };

// link makes the second instance, and shares a group there with the guest.
export async function link( host ) {
	const { client } = host;
	const { other , account , instance: from } = await joined( host , "Jo" );
	const recovery = globalThis.crypto.getRandomValues( new Uint8Array( 32 ) );
	await other.Owner.replaceRecovery( recovery );
	const wrong = await client.Letting.vouch();
	if ( wrong.length > 0 ) throw new Error( "the keys of Jo are not theirs" );
	const there = await second( client , "Linked" );
	const own = await place( client , there );
	await client.send( "links_between.save" , { from: { instance: from } , to: { instance: there } , ...TICKS , role: "user" } );
	anew( other );
	// The guest's own browser makes their keys, and the owner's vouches for them.
	await other.Owner.catchUp();
	await other.Owner.giveKeys();
	await client.Linked.keepUp();
	const page = await other.page( "/test" , account );
	await write( other , page , "of-jo" );
	const [ side ] = page.sides;
	const mine = await client.page( "/test" , own );
	const group = await client.Sharing.makeGroup( mine , { name: "Across" , members: [ { account: side.me.id , can: "change" } ] } );
	await write( client , mine , "across" , { group: group.id } );
	await write( client , mine , "unshared" );
	anew( client );
	anew( other );
	const kept = { account , recovery: Buffer.from( recovery ).toString( "base64" ) };
	const seen = await look( other , kept );
	if ( seen.home.join() !== "of-jo" || seen.beside.join() !== "across" || seen.file !== "a file of across" ) throw new Error( `the guest has something else: ${JSON.stringify( seen )}` );
	anew( other );
	return { ...kept , seen };
}

// place gives the owner an account in an instance, as shell/js/instances.js does.
async function place( client , instance ) {
	const { Owner } = client;
	const id = globalThis.crypto.randomUUID();
	await Owner.catchUp();
	const keys = await Owner.account( id , Owner.version.list.key_number , Owner.secret );
	await client.send( "accounts.make" , { name: "Linked" , instance , role: "owner" , ...keys } );
	await Owner.catchUp();
	return id;
}

async function write( client , page , id , options = {} ) {
	await client.doc( page , "docs.create" , { collection: "cards" , id , data: { title: id } , ...options } );
	await client.doc( page , "files.put" , { collection: "cards" , doc: id , file: new File( [ `a file of ${id}` ] , "a.txt" , { type: "text/plain" } ) } );
}

// lookAtLinked opens it as the guest, with their recovery key.
export async function lookAtLinked( client , kept ) {
	await client.recover( new Uint8Array( Buffer.from( kept.recovery , "base64" ) ) );
	anew( client );
	client.Transport.csrf = ( await client.send( "session.me" ) ).csrf;
	return look( client , kept );
}

async function look( client , { account } ) {
	const page = await client.page( "/test" , account );
	const [ one ] = page.sides;
	await client.Picks.take( one.me.id , page.pick );
	const side = Object.assign( Object.create( page ) , { ...one , main: page , sides: [] , saved: new Map() } );
	const ids = async ( on ) => ( await client.doc( on , "docs.list" , { collection: "cards" } ) ).items.map( ( { id } ) => id );
	const [ home , beside ] = [ await ids( page ) , await ids( side ) ];
	const { items: [ { id: file } ] } = await client.doc( side , "files.list" , { collection: "cards" , doc: "across" } );
	const { blob } = await client.doc( side , "files.get" , { collection: "cards" , file } );
	return { instance: one.instance , guest: one.me.id , home , beside , file: await blob.text() };
}
