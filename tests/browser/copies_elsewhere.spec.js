// A copy goes to somebody in another instance. The owner has a second account after it.
import { expect , test } from "./fixtures.js";
import { offer , openApp , send , take } from "./copying.js";
import { second } from "./moving.js";
import { listed , make , read , run , together } from "./share.js";

test.use( { isAlone: "copies_elsewhere" } );
test.setTimeout( 60_000 );

test( "a copy for another instance needs the switch of both" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Sky" , async ( { page , theirs , other } ) => {
		const there = await second( owner , "Elsewhere" );
		await owner.evaluate( ( there ) => InstanceList.makeAccount( there , "Sam" , "owner" ) , there );
		const far = ( await send( owner , "accounts.list" ) ).items.find( ( { instance } ) => instance.id === there ).id;
		expect( far ).toBeTruthy();
		for ( const id of [ "one" , "two" ] ) await make( theirs , id );
		const what = JSON.stringify( { kind: "all" } );
		expect( await send( page , "copies.offer" , { from: other , to: far , what , name: "" } ) ).toBe( "mirrors_off" );
		expect( await send( page , "copies.switch" , { account: other , is_on: true } ) ).toBe( "not_allowed" );
		await send( owner , "copies.switch" , { account: other , is_on: true } );
		await offer( page , other , far , { kind: "all" } );
		// Something else has one of the IDs there.
		const frame = await openApp( owner , host , far );
		await make( frame , "one" );
		await run( frame , () => host.docs.set( "cards" , "one" , { title: "Was here" } ).then( () => "" ) );
		await take( owner , host );
		const after = await openApp( owner , host , far );
		const ids = await listed( after );
		expect( ids ).toHaveLength( 3 );
		expect( await read( after , "one" ) ).toBe( "Was here" );
		expect( await read( after , "two" ) ).toBe( "two" );
		expect( await read( after , ids.find( ( id ) => ![ "one" , "two" ].includes( id ) ) ) ).toBe( "one" );
	});
});
