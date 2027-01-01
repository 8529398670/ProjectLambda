// An account of the owner goes to another instance, with one that was merged into it before, and becomes
// a part of the account there.
import { expect , frameOf , test } from "./fixtures.js";
import { begin , left , second , set } from "./moving.js";
import { allow , answering , make , read , settle , together } from "./share.js";

const enter = async ( page , account ) => {
	await page.evaluate( ( account ) => { Switch.open( account , "/test" ); } , account );
	await page.waitForFunction( ( account ) => Page.current?.me.id === account , account );
	return frameOf( page );
};

const merge = ( owner , from , into ) => owner.evaluate( async ( wanted ) => {
	await Owner.open();
	await Merge.start( wanted , await Transport.send( "merges.plan" , wanted ) );
} , { from , into } );

const add = ( owner , instance , name ) => owner.evaluate( async ( [ instance , name ] ) => {
	await InstanceList.makeAccount( instance , name , "owner" );
	return ( await Transport.send( "accounts.list" ) ).items.find( ( one ) => one.name === name && one.instance.id === instance ).id;
} , [ instance , name ] );

for ( const isReadable of [ false , true ] ) test( `an account goes to another instance and into the one there, ${isReadable ? "readable" : "end-to-end"}` , async ( { owner , browser , host } , { repeatEachIndex } ) => {
	test.setTimeout( 180_000 );
	await together( { owner , browser , host , isReadable } , `Pat${isReadable}` , async ( { theirs , other } ) => {
		const named = ( id ) => `far-${id}-${isReadable}${repeatEachIndex}`;
		await settle( owner , "cards" , `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}\njoin_saves: 0s` );
		const [ home , first ] = await owner.evaluate( () => [ Page.current.instance.id , Page.current.me.id ] );
		const [ older , goes ] = [ await add( owner , home , named( "Older" ) ) , await add( owner , home , named( "Goes" ) ) ];
		for ( const [ account , id ] of [ [ older , "old" ] , [ goes , "new" ] ] ) {
			const frame = await enter( owner , account );
			if ( isReadable ) await allow( owner );
			expect( await make( frame , named( id ) ) ).toBe( "" );
			expect( await set( frame , named( id ) , `${id} text` ) ).toBe( "" );
			if ( id === "old" ) expect( await answering( owner , "yes" , () => make( frame , named( "shared" ) , { share: [ { account: other , can: "change" } ] } ) ) ).toBe( "" );
		}
		await merge( owner , older , goes );

		const there = await second( owner , named( "Away" ) );
		const stays = await add( owner , there , named( "Stays" ) );
		const plan = await begin( owner , goes , there );
		expect( [ plan.is_new , plan.docs.map( ( { host , browser } ) => host + browser ) , plan.shared.length ] ).toEqual( [ true , [ 2 ] , 1 ] );
		await owner.evaluate( () => Carrying.keepUp() );
		await expect.poll( () => left( owner ) , { timeout: 30_000 } ).toEqual( [] );
		let frame = await enter( owner , plan.into );
		for ( const id of [ "old" , "new" ] ) expect( await read( frame , named( id ) ) ).toBe( `${id} text` );
		// What others have too stays with them.
		expect( await set( theirs , named( "shared" ) , "Theirs" ) ).toBe( "" );

		await merge( owner , plan.into , stays );
		frame = await enter( owner , stays );
		if ( isReadable ) await allow( owner );
		for ( const id of [ "old" , "new" ] ) {
			expect( await read( frame , named( id ) ) ).toBe( `${id} text` );
			expect( await set( frame , named( id ) , `${id} again` ) ).toBe( "" );
		}
		// Taken apart, it is an account of its own where it went to.
		await owner.evaluate( async ( from ) => {
			await Owner.open();
			const { items } = await Transport.send( "merges.list" );
			await Merge.apart( await Transport.send( "merges.plan" , { apart: items.find( ( one ) => one.from === from ).id } ) );
		} , plan.into );
		await expect.poll( () => read( frame , named( "old" ) ) ).toBe( "not_found" );
		frame = await enter( owner , plan.into );
		for ( const id of [ "old" , "new" ] ) expect( await read( frame , named( id ) ) ).toBe( `${id} again` );
		await enter( owner , first );
		await owner.evaluate( ( id ) => Transport.send( "instances.remove" , { id } ) , there );
	});
});
