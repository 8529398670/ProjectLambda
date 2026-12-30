// The host says that a share was undone, and leaves it.
import { expect , test } from "./fixtures.js";
import { syncAll } from "./forging.js";
import { answering , keyFor , make , openApp , read , run , share , together } from "./share.js";
test.use( { isAlone: "still_shared" } );
test.setTimeout( 200_000 );
for ( const kind of [ "honest" , "same action" , "another action" , "after a reload" , "says expired" ] ) test( `undo of a share, ${kind}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , other } ) => {
		const id = `u-${kind.replaceAll( " " , "-" )}`;
		await make( mine , id );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "read" } ] ) );
		const before = await read( await openApp( page , host ) , id );
		if ( kind === "after a reload" ) await openApp( owner , host );
		const known = await owner.evaluate( ( kind ) => {
			window.asked = [];
			Ask.show = async ( heading , text ) => { window.asked.push( text ); return true; };
			Page.current.hears = true;
			const { ask } = Undo;
			const other = Transport.newId();
			if ( kind !== "honest" ) Undo.ask = async function( page , verb , input , ...rest ) {
				if ( verb === "actions.next" ) {
					const next = await ask.call( this , page , verb , input , ...rest );
					return { ...next , ...kind === "another action" && { action: other } };
				}
				if ( verb === "actions.undo" ) return { changed: [] , more: false };
				return ask.call( this , page , verb , input , ...rest );
			};
			return [ ...Docs.copies.values() ].map( ( copy ) => copy.docs.size );
		} , kind );
		if ( kind === "says expired" ) await owner.evaluate( ( id ) => { const copy = Docs.copy( Page.current , Page.current.collections.find( ( { name } ) => name === "cards" ) ); const doc = copy.find( id ); copy.put( { ...doc.item , expired: true } ); } , id );
		const done = await owner.evaluate( () => Undo.press( "undo" ) );
		const said = await owner.evaluate( () => document.querySelector( "#manage-said .host-message" )?.textContent );
		expect( before ).not.toBe( "not_found" );
		expect( done ).toBe( true );
		if ( kind === "honest" ) expect( said ).not.toContain( "still shared" ); else expect( said ).toContain( "still shared with Alex" );
		const theirs = await read( await openApp( page , host ) , id );
		if ( kind === "honest" ) expect( theirs ).toBe( "not_found" );
	});
});

test( "after a doc was given away, undo does not take back something else" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { mine , other } ) => {
		for ( const id of [ "before" , "gone" ] ) await make( mine , id );
		await answering( owner , "yes" , () => run( mine , ( to ) => host.docs.give( "cards" , "gone" , to ).then( () => "" ) , other ) );
		const press = () => owner.evaluate( async () => [ await Undo.press( "undo" ) , document.querySelector( "#manage-said .host-message" )?.textContent ] );
		const [ done , said ] = await press();
		expect( done ).toBe( false );
		expect( said ).toContain( "cannot be undone" );
		expect( await read( mine , "before" ) ).not.toBe( "not_found" );
	});
});

test( "nothing is asked if all of it was changed since" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async () => {
		const key = await keyFor( owner , host , "Script" , "write" );
		const mine = await openApp( owner , host );
		await make( mine , "left" );
		const title = ( text ) => run( mine , ( text ) => host.docs.set( "cards" , "left" , { title: text } ).then( () => "" ) , text );
		await title( "by hand" );
		const request = { verb: "docs.set" , input: { collection: "cards" , id: "left" , fields: { title: "by the key" } } };
		const answer = await fetch( `${host.address}/_host/api` , { method: "POST" , headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` } , body: JSON.stringify( request ) } );
		expect( ( await answer.json() ).error ).toBeFalsy();
		await owner.evaluate( () => { window.asked = []; Ask.show = async ( heading , text ) => { window.asked.push( text ); return true; }; } );
		await syncAll( owner );
		const said = await owner.evaluate( async () => { await Undo.press( "undo" ); return document.querySelector( "#manage-said .host-message" )?.textContent; } );
		expect( said ).toContain( "stays as it is" );
		expect( await owner.evaluate( () => window.asked ) ).toEqual( [] );
		expect( JSON.stringify( await read( await openApp( owner , host ) , "left" ) ) ).toContain( "by the key" );
	});
});
