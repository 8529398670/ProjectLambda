// Two accounts of the owner become one, and two again.
import { expect , frameOf , test } from "./fixtures.js";
import { set } from "./moving.js";
import { allow , answering , make , read , run , settle , together } from "./share.js";

const copiesOf = ( frame , id ) => run( frame , ( id ) => host.docs.copies( "cards" , id ).then( ( { items } ) => items.map( ( { data } ) => data.title ).join( "," ) ) , id );

const enter = async ( page , account ) => {
	await page.evaluate( ( account ) => { Switch.open( account , "/test" ); } , account );
	await page.waitForFunction( ( account ) => Page.current?.me.id === account , account );
	return frameOf( page );
};

const merge = ( owner , from , into , more = {} ) => owner.evaluate( async ( [ from , into , more ] ) => {
	await Owner.open();
	const wanted = { from , into , ...more };
	const plan = await Transport.send( "merges.plan" , wanted );
	await Merge.start( wanted , plan );
	return plan;
} , [ from , into , more ] );

const apart = ( owner , name ) => owner.evaluate( async ( name ) => {
	await Owner.open();
	const { items } = await Transport.send( "merges.list" );
	const plan = await Transport.send( "merges.plan" , { apart: items.find( ( one ) => one.name === name ).id } );
	await Merge.apart( plan );
	return plan;
} , name );

for ( const isReadable of [ false , true ] ) test( `two accounts are merged, taken apart and merged again, ${isReadable ? "host-readable" : "end-to-end"}` , async ( { owner , browser , host } , { repeatEachIndex } ) => {
	test.setTimeout( 180_000 );
	await together( { owner , browser , host , isReadable } , `Third${isReadable}` , async ( { page , mine , theirs , other } ) => {
		await settle( owner , "cards" , `new_docs: {encryption: ${isReadable ? "host-readable" : "end-to-end"}}\njoin_saves: 0s` );
		const named = ( id ) => `${id}-${isReadable}${repeatEachIndex}`;
		const [ stays , goes ] = await owner.evaluate( async ( name ) => {
			const { me , instance } = Page.current;
			await InstanceList.makeAccount( instance.id , name , "owner" );
			const { items } = await Transport.send( "accounts.list" );
			return [ me.id , items.find( ( one ) => one.name === name ).id ];
		} , named( "Trial" ) );

		// What the account has that goes: a doc of its own with an old copy, and one that a third person sees.
		const trial = await enter( owner , goes );
		if ( isReadable ) await allow( owner );
		expect( await make( trial , named( "own" ) ) ).toBe( "" );
		expect( await set( trial , named( "own" ) , "Second" ) ).toBe( "" );
		for ( const id of [ "later" , "given" ] ) expect( await make( trial , named( id ) ) ).toBe( "" );
		const share = { share: [ { account: other , can: "change" } ] };
		expect( await answering( owner , "yes" , () => make( trial , named( "shared" ) , share ) ) ).toBe( "" );
		await expect.poll( () => read( theirs , named( "shared" ) ) ).toBe( named( "shared" ) );
		let frame = await enter( owner , stays );
		if ( isReadable ) await allow( owner );
		expect( await make( frame , named( "mine" ) ) ).toBe( "" );
		expect( await read( frame , named( "own" ) ) ).toBe( "not_found" );

		const plan = await merge( owner , goes , stays );
		expect( [ plan.docs , plan.lists ] ).toEqual( [ 4 , 0 ] );
		// The tab that was open has all of it, without a reload.
		await expect.poll( () => read( frame , named( "own" ) ) ).toBe( "Second" );
		expect( await read( frame , named( "shared" ) ) ).toBe( named( "shared" ) );
		expect( await copiesOf( frame , named( "own" ) ) ).toBe( named( "own" ) );
		expect( await set( frame , named( "own" ) , "Third" ) ).toBe( "" );
		expect( await set( frame , named( "shared" ) , "Ours" ) ).toBe( "" );
		// The third person sees the same, and is asked nothing.
		await expect.poll( () => read( theirs , named( "shared" ) ) ).toBe( "Ours" );
		expect( await set( theirs , named( "shared" ) , "Theirs" ) ).toBe( "" );
		await expect.poll( () => read( frame , named( "shared" ) ) ).toBe( "Theirs" );
		expect( await page.evaluate( () => document.querySelector( "#ask[open]" ) === null ) ).toBe( true );

		// What was shared since goes back too, and nobody else has it then.
		expect( await answering( owner , "yes" , () => run( frame , ( id , account ) => host.docs.share( "cards" , id , [ { account , can: "change" } ] ).then( () => "" ) , named( "given" ) , other ) ) ).toBe( "" );
		await expect.poll( () => read( theirs , named( "given" ) ) ).toBe( named( "given" ) );
		expect( await set( theirs , named( "given" ) , "Given" ) ).toBe( "" );

		const back = await apart( owner , named( "Trial" ) );
		expect( [ back.docs , back.shared.map( ( { collection } ) => collection ) ] ).toEqual( [ 4 , [ "cards" ] ] );
		await expect.poll( () => read( theirs , named( "given" ) ) ).toBe( "not_found" );
		await expect.poll( () => read( frame , named( "given" ) ) ).toBe( "not_found" );
		await expect.poll( () => read( frame , named( "own" ) ) ).toBe( "not_found" );
		expect( await read( frame , named( "mine" ) ) ).toBe( named( "mine" ) );
		frame = await enter( owner , goes );
		// A change from before stays with it, and so do all old copies, whoever made them.
		expect( await read( frame , named( "own" ) ) ).toBe( "Third" );
		expect( await copiesOf( frame , named( "own" ) ) ).toBe( `Second,${named( "own" )}` );
		expect( await read( frame , named( "later" ) ) ).toBe( named( "later" ) );
		expect( await read( frame , named( "mine" ) ) ).toBe( "not_found" );
		expect( await read( frame , named( "given" ) ) ).toBe( "Given" );
		const on = await run( frame , ( id ) => host.docs.access( "cards" , id ).then( ( { manages , members } ) => [ manages , members.length ] ) , named( "given" ) );
		expect( on ).toEqual( [ true , 1 ] );
		expect( await read( frame , named( "shared" ) ) ).toBe( "Theirs" );
		expect( await read( theirs , named( "shared" ) ) ).toBe( "Theirs" );
		expect( await set( frame , named( "own" ) , "Fourth" ) ).toBe( "" );

		frame = await enter( owner , stays );
		await merge( owner , goes , stays );
		await expect.poll( () => read( frame , named( "own" ) ) ).toBe( "Fourth" );
		expect( await copiesOf( frame , named( "own" ) ) ).toBe( `Third,Second,${named( "own" )}` );
		// A browser that knows nothing yet checks all of it from the start.
		await owner.reload();
		frame = await frameOf( owner );
		for ( const [ id , title ] of [ [ "own" , "Fourth" ] , [ "later" , named( "later" ) ] , [ "shared" , "Theirs" ] , [ "given" , "Given" ] , [ "mine" , named( "mine" ) ] ] ) {
			await expect.poll( () => read( frame , named( id ) ) ).toBe( title );
		}
	});
});
