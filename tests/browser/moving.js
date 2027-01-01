// What the tests of moves and copies do to have two instances and something that goes from one to the other.
import { expect , frameOf , test } from "./fixtures.js";
import { allow , answering , make , read , run , settle , together } from "./share.js";

export const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( () => "" ) , id , title );

// second makes another instance with the same app and collections, and gives its ID.
export const second = ( owner , name ) => owner.evaluate( async ( name ) => {
	const { items } = await Transport.send( "accounts.list" );
	const { items: apps } = await Transport.send( "apps.all" );
	const { items: collections } = await Transport.send( "collections.all" );
	const from = items[ 0 ].instance.id;
	const { instance } = await Transport.send( "instances.make" , { name , from , apps: apps.filter( ( one ) => one.slug === "test" ).map( ( { id } ) => id ) , collections: collections.filter( ( one ) => one.instance.id === from ).map( ( { name } ) => name ) } );
	return instance.id;
} , name );

export const placeOf = ( owner , name ) => owner.evaluate( async ( name ) => ( await Transport.send( "everyone.list" , { search: name } ) ).items[ 0 ].places[ 0 ].account , name );

// begin has the owner move somebody, as the page for that does.
// `picked` says what becomes of shared docs, by their IDs.
export const begin = ( owner , account , to , picked = {} ) => owner.evaluate( async ( [ account , to , picked ] ) => {
	await Owner.open();
	const wanted = { account , to , role: "user" };
	const { shared } = await Transport.send( "carry.plan" , wanted );
	wanted.picks = shared.filter( ( { names } ) => picked[ names[ 0 ] ] ).map( ( { list , names } ) => ( { list , what: picked[ names[ 0 ] ] } ) );
	const plan = await Transport.send( "carry.plan" , wanted );
	await Carrying.start( wanted , plan );
	return plan;
} , [ account , to , picked ] );

// gives a group of the owner's with somebody in it to another instance, as the page for that does.
export const moveGroup = ( owner , group , to , members = [] ) => owner.evaluate( async ( [ group , to , members ] ) => {
	await Owner.open();
	const wanted = { group , from: Page.current.instance.id , to , members };
	const plan = await Transport.send( "carry.plan" , wanted );
	wanted.into = plan.into;
	await Carrying.startGroup( wanted , plan );
	await Carrying.keepUp( Page.current );
	return plan;
} , [ group , to , members ] );

export const left = ( owner ) => owner.evaluate( async () => ( await Transport.send( "carry.list" ) ).items );

// groupTest moves a group with its docs, of one kind.
export function groupTest( isReadable ) {
	test( "a group goes with its docs, and its members are there too" , async ( { owner , browser , host } ) => {
		await together( { owner , browser , host , isReadable } , `Wim${isReadable}` , async ( { page , mine , theirs , other } ) => {
			await settle( owner , "cards" , `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}\njoin_saves: 0s` );
			if ( isReadable ) await allow( owner );
			const group = await answering( owner , "yes" , () => run( mine , ( other ) => host.groups.create( "Crew" , [ { account: other , can: "change" } ] ).then( ( { id } ) => id ) , other ) );
			const name = ( id ) => `${id}-${isReadable}`;
			for ( const id of [ "plan" , "trash" ] ) expect( await make( mine , name( id ) , { group } ) ).toBe( "" );
			expect( await make( mine , name( "private" ) ) ).toBe( "" );
			expect( await set( theirs , name( "plan" ) , "Theirs" ) ).toBe( "" );
			expect( await set( mine , name( "plan" ) , "Ours" ) ).toBe( "" );
			await run( mine , ( id ) => host.docs.delete( "cards" , id ).then( () => "" ) , name( "trash" ) );
			const there = await second( owner , `Crewed ${isReadable}` );
			await owner.evaluate( ( there ) => InstanceList.makeAccount( there , "Sam" , "owner" ) , there );
			const plan = await moveGroup( owner , group , there );
			expect( plan.docs.map( ( { collection , host , browser } ) => [ collection , host + browser ] ) ).toEqual( [ [ "cards" , 2 ] ] );
			await expect.poll( () => left( owner ) ).toEqual( [] );
			// Here only what is not the group's is left.
			expect( await read( mine , name( "plan" ) ) ).toBe( "not_found" );
			expect( await read( mine , name( "private" ) ) ).toBe( name( "private" ) );

			const openThere = async ( page ) => {
				const account = await page.evaluate( async ( there ) => ( await Transport.send( "accounts.list" ) ).items.find( ( one ) => one.instance.id === there ).id , there );
				await page.evaluate( ( account ) => { Switch.open( account , "/test" ); } , account );
				await page.waitForFunction( ( account ) => Page.current?.me.id === account , account );
				return frameOf( page );
			};
			const sams = await openThere( owner );
			expect( await read( sams , name( "plan" ) ) ).toBe( "Ours" );
			const theirsThere = await openThere( page );
			// Each says for each place whether the host can read what they save there.
			if ( isReadable ) for ( const one of [ owner , page ] ) await allow( one );
			// The browser of a manager gives the secret to whoever has keys only now.
			await owner.evaluate( () => Sharing.keepUp?.( Page.current ) );
			await expect.poll( () => read( theirsThere , name( "plan" ) ) ).toBe( "Ours" );
			const copiesOf = ( page ) => page.evaluate( async ( id ) => {
				const { result , error } = await Docs.answer( Page.current , { verb: "docs.copies" , input: { collection: "cards" , id } } );
				return error?.code ?? result.items.map( ( { data } ) => data.title );
			} , name( "plan" ) );
			for ( const one of [ owner , page ] ) expect( await copiesOf( one ) ).toEqual( [ "Theirs" , name( "plan" ) ] );
			expect( await set( theirsThere , name( "plan" ) , "On we go" ) ).toBe( "" );
			await expect.poll( () => read( sams , name( "plan" ) ) ).toBe( "On we go" );
			expect( await run( theirsThere , ( id ) => host.docs.restore( "cards" , id ).then( () => "" ) , name( "trash" ) ) ).toBe( "" );
			expect( await run( theirsThere , () => host.groups.list().then( ( { items = [] , ...rest } ) => ( items.length ? items : Object.values( rest ) ).flat().filter( ( one ) => !one.is_everyone ).map( ( { name } ) => name ) ) ) ).toEqual( [ "Crew" ] );
		});
	});
}
