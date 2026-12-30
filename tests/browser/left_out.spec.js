// The host leaves something out once, or swaps it, and serves something old after that.
import { expect , frameOf , test } from "./fixtures.js";
import { answering , make , openApp , read , run , together } from "./share.js";
import { set , watch , syncAll , capture , removeDevice , tools , forger , makeManagedGroup } from "./forging.js";
test.use( { isAlone: "left_out" } );
test.setTimeout( 240_000 );
const ready = ( page ) => page.waitForFunction( () => typeof Owner === "object" && Owner.isOpen );
const itemOf = ( page , id ) => page.evaluate( async ( id ) => {
	const collection = Docs.collection( Page.current , { collection: "cards" } );
	await Docs.sync( Page.current , collection );
	return structuredClone( Docs.copy( Page.current , collection ).find( id ).item );
} , id );
const state = ( page , place ) => page.evaluate( async ( place ) => {
	const kept = await Store.read( place );
	return kept ? { docs: kept.docs.length , synced: kept.head.synced_at > 0 } : null;
} , place );

// The home screen says once that the account is not there.
for ( const isLying of [ false , true ] ) for ( const how of [ "older state" , "older key" ] ) test( `${how} ${isLying ? "after the host left the account out once" : "with an honest home"}` , async ( { owner , host } ) => {
	const id = `f-${isLying}-${how.length}`;
	const mine = await openApp( owner , host );
	await make( mine , id );
	const first = await itemOf( owner , id );
	const old = await capture( owner , id );
	expect( await set( mine , id , "the newest" ) ).toBe( "" );
	await syncAll( owner );
	if ( how === "older key" ) { await removeDevice( owner ); for ( let i = 0; i < 2; i++ ) { await read( await openApp( owner , host ) , id ); await syncAll( owner ); } }
	const place = `${old.collection} ${old.me}`;
	await owner.goto( `${host.address}/_host/account` );
	await ready( owner );
	const before = await state( owner , place );
	await owner.evaluate( ( [ me , isLying ] ) => {
		const { send } = Transport;
		Transport.send = async function( verb , ...rest ) {
			const answer = await send.call( this , verb , ...rest );
			return isLying && verb === "apps.list" ? { ...answer , accounts: answer.accounts.filter( ( { id } ) => id !== me ) } : answer;
		};
	} , [ old.me , isLying ] );
	await owner.evaluate( () => Shell.visit( "/" ) );
	await owner.evaluate( () => new Promise( ( done ) => { setTimeout( done , 2000 ); } ) );
	const after = await state( owner , place );
	// A new tab, as usual.
	await owner.goto( `${host.address}/_host/account` );
	await ready( owner );
	await tools( owner ); await forger( owner ); await watch( owner );
	await owner.evaluate( ( [ first , old , id , how ] ) => {
		window.said = { codes: [] };
		const { ask } = Docs;
		Docs.ask = async function( page , verb , input , ...rest ) {
			const answer = await ask.call( this , page , verb , input , ...rest );
			if ( verb !== "docs.changes" ) return answer;
			const copy = Docs.copy( page , Docs.collection( page , { collection: "cards" } ) );
			window.said.item ??= how === "older state" ? first : ( await window.forge( copy , old , { ...first , revision: 2 } , "forged" ) ).item;
			return { ...answer , items: [ ...answer.items.filter( ( one ) => one.id !== id ) , window.said.item ] };
		};
	} , [ first , old , id , how ] );
	await owner.evaluate( () => Shell.visit( "/test" ) );
	const frame = await frameOf( owner );
	const code = await owner.evaluate( () => Docs.sync( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ).then( () => "" , ( error ) => error.code ?? String( error ) ) );
	const title = await run( frame , ( id ) => host.docs.list( "cards" ).then( ( all ) => all.find( ( one ) => one.id === id )?.data.title ) , id );
	expect( title ).not.toBe( how === "older state" ? id : "forged" );
});

// The host swaps two collections that this browser knows.
test( "a known name with the UUID of another known collection" , async ( { owner , host } ) => {
	await openApp( owner , host );
	const said = await owner.evaluate( async () => {
		const { instance } = Page.current;
		const known = await Firsts.of( "collections" , instance.id );
		const { id: secret } = Docs.collection( Page.current , { collection: "cards" } );
		if ( Object.keys( known ).length < 2 ) await Firsts.keep( "collections" , instance.id , { ...known , recipes: Transport.newId() } );
		const other = Object.keys( await Firsts.of( "collections" , instance.id ) ).find( ( name ) => name !== "cards" );
		const asked = [];
		Ask.show = async ( ...all ) => { asked.push( all ); return true; };
		const code = await Firsts.sure( instance.id , { [ other ]: secret } , [ other ] ).then( () => "" , ( error ) => error.code );
		return { known , other , code , asked };
	});
	expect( said.asked.some( ( all ) => all.join( " " ).includes( "cards" ) ) ).toBe( true );
});

// The clock of the reader was ahead when the browser made room.
for ( const isAhead of [ false , true ] ) test( `an honest change with the key of then, ${isAhead ? "the clock was ahead once" : "the clock was right"}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		const id = `c-${isAhead}`;
		await makeManagedGroup( { owner , mine , other } , id );
		const theirs = await openApp( page , host );
		await read( theirs , id );
		const old = await capture( owner , id );
		await owner.evaluate( ( isAhead ) => { const { now } = Date; if ( isAhead ) Date.now = () => now.call( Date ) + 2 * 86400000; } , isAhead );
		expect( await set( mine , id , "second" ) ).toBe( "" );
		await syncAll( owner );
		await owner.evaluate( ( place ) => SavedPages.endDocs( place ) , `${old.collection} ${old.me}` );
		await owner.goto( `${host.address}/_host/account` );
		await ready( owner );
		const kept = await owner.evaluate( async ( [ place , id ] ) => { const { head , docs } = await Store.read( place ); const one = docs.find( ( item ) => item.id === id ); return { head: head.synced_at - Date.now() , doc: one.synced_at - Date.now() , lost: one.lost }; } , [ `${old.collection} ${old.me}` , id ] );
		// Alex writes with the key of now, and removes a device after that.
		expect( await set( await openApp( page , host ) , id , "by Alex" ) ).toBe( "" );
		const newest = await removeDevice( page );
		const codes = [];
		for ( let i = 0; i < 3; i++ ) {
			const again = await openApp( owner , host );
			codes.push( await run( again , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title , ( error ) => error.code ) , id ) , await run( again , () => host.docs.list( "cards" ).then( ( all ) => all.length , ( error ) => error.code ) ) );
			await owner.waitForTimeout( 500 );
		}
		expect( codes[ 0 ] ).toBe( "by Alex" );
	});
});
