// Two groups become one and two again, with docs that only browsers can open and with docs that the host
// can read. Somebody who is in one of them sees what was theirs all the time.
import { expect , test } from "./fixtures.js";
import { set } from "./moving.js";
import { allow , make , read , together } from "./share.js";

const group = ( owner , name , members = [] ) => owner.evaluate( async ( [ name , members ] ) => {
	const act = { action_id: Transport.newId() };
	const { id } = await Sharing.makeGroup( Page.current , { name , members: [] } , true , act );
	if ( members.length > 0 ) await Sharing.changeGroup( Page.current , { id , members } , true );
	return id;
} , [ name , members ] );

// agree says yes to everything that is asked from now on.
const agree = ( owner ) => owner.evaluate( () => { setInterval( () => document.querySelector( "#ask[open] #ask-yes" )?.click() , 100 ); } );

const into = ( owner , group , ids ) => owner.evaluate( ( [ group , ids ] ) => Sharing.putInGroup( Page.current , Docs.collection( Page.current , { collection: "cards" } ) , { group , ids } , { action_id: Transport.newId() } ) , [ group , ids ] );
const merge = ( owner , from , into , takesMore ) => owner.evaluate( ( [ from , into , takesMore ] ) => GroupMerge.start( Page.current , from , into , takesMore ) , [ from , into , takesMore ] );
const joined = ( owner , id ) => owner.evaluate( ( id ) => GroupMerge.joined( Page.current , id ) , id );
const apart = async ( owner , id ) => owner.evaluate( ( one ) => GroupMerge.apart( Page.current , one ) , ( await joined( owner , id ) )[ 0 ] );
const names = ( owner , end = "" ) => owner.evaluate( async ( end ) => ( await Sharing.groups( Page.current ) ).items.map( ( { name } ) => name ).filter( ( name ) => name.endsWith( end ) ).sort() , end );
const members = ( owner , id ) => owner.evaluate( async ( id ) => ( await Sharing.groupMembers( Page.current , { id } ) ).items.map( ( { name , can , manages } ) => `${name} ${manages ? "manages" : can}` ).sort() , id );

for ( const isReadable of [ false , true ] ) {
	test( `two groups are merged, taken apart and merged again, ${isReadable ? "readable" : "end-to-end"}` , async ( { owner , browser , host } ) => {
		test.setTimeout( 120_000 );
		await together( { owner , browser , host , isReadable } , "Alex" , async ( { mine , theirs , other } ) => {
			if ( isReadable ) await allow( owner );
			await agree( owner );
			const named = ( id ) => `${id}-${isReadable}`;
			const [ old , stays ] = [ await group( owner , named( "Old" ) , [ { account: other , can: "change" } ] ) , await group( owner , named( "New" ) ) ];
			for ( const id of [ "a" , "b" , "n" , "later" ] ) expect( await make( mine , named( id ) ) ).toBe( "" );
			await into( owner , old , [ "a" , "b" ].map( named ) );
			await into( owner , stays , [ "n" ].map( named ) );
			expect( [ await read( theirs , named( "a" ) ) , await read( theirs , named( "n" ) ) ] ).toEqual( [ named( "a" ) , "not_found" ] );

			await merge( owner , old , stays );
			expect( await names( owner , `-${isReadable}` ) ).toEqual( [ named( "New" ) ] );
			expect( await members( owner , stays ) ).toEqual( [ "Alex change" , "Sam manages" ] );
			await expect.poll( () => read( theirs , named( "n" ) ) ).toBe( named( "n" ) );
			expect( await set( theirs , named( "a" ) , "Theirs" ) ).toBe( "" );
			await expect.poll( () => read( mine , named( "a" ) ) ).toBe( "Theirs" );
			await into( owner , stays , [ "later" ].map( named ) );
			await expect.poll( () => read( theirs , named( "later" ) ) ).toBe( named( "later" ) );

			await apart( owner , stays );
			expect( await names( owner , `-${isReadable}` ) ).toEqual( [ named( "New" ) , named( "Old" ) ] );
			expect( await joined( owner , stays ) ).toEqual( [] );
			expect( await members( owner , stays ) ).toEqual( [ "Sam manages" ] );
			for ( const id of [ "n" , "later" ] ) await expect.poll( () => read( theirs , named( id ) ) ).toBe( "not_found" );
			expect( [ await read( theirs , named( "a" ) ) , await read( theirs , named( "b" ) ) ] ).toEqual( [ "Theirs" , named( "b" ) ] );
			expect( [ await read( mine , named( "a" ) ) , await read( mine , named( "n" ) ) ] ).toEqual( [ "Theirs" , named( "n" ) ] );

			// Somebody who is in both has the lesser right, unless the greater one is picked.
			await owner.evaluate( ( [ id , account ] ) => Sharing.changeGroup( Page.current , { id , members: [ { account , can: "read" } ] } , true ) , [ stays , other ] );
			await merge( owner , old , stays );
			expect( await members( owner , stays ) ).toEqual( [ "Alex read" , "Sam manages" ] );
			await apart( owner , stays );
			await merge( owner , old , stays , true );
			expect( await members( owner , stays ) ).toEqual( [ "Alex change" , "Sam manages" ] );
			await apart( owner , stays );
			expect( await members( owner , stays ) ).toEqual( [ "Alex read" , "Sam manages" ] );
			expect( await set( theirs , named( "a" ) , "Again" ) ).toBe( "" );
			expect( await set( theirs , named( "n" ) , "No" ) ).toBe( "read_only" );
		});
	});
}

test( "the screen of a group merges it and takes it apart" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { other } ) => {
		const [ old , stays ] = [ await group( owner , "First" , [ { account: other , can: "read" } ] ) , await group( owner , "Second" ) ];
		await owner.evaluate( ( id ) => { SharingPanel.ofGroup( Page.current , id ); } , old );
		const panel = owner.locator( "#sharing" );
		await panel.getByText( "Merge with another group" ).click();
		await panel.getByLabel( "The group that stays" ).selectOption( stays );
		await panel.getByRole( "button" , { name: "See what will happen" } ).click();
		await expect( panel ).toContainText( "These people come into Second with it: Alex." );
		await panel.getByRole( "button" , { name: "Merge them" } ).click();
		await expect( panel ).toContainText( "Groups that became a part of this one" );
		await panel.getByRole( "button" , { name: "Take apart" } ).click();
		await owner.locator( "#ask-yes" ).click();
		await expect( panel ).not.toContainText( "Groups that became a part of this one" );
		expect( await names( owner ) ).toEqual( expect.arrayContaining( [ "First" , "Second" ] ) );
	});
});
