// Docs that are there already move to the other mode, also when it was stopped midway.
import { expect , test } from "./fixtures.js";
import { answering , make , openApp , read , run , settle , share , together } from "./share.js";

// Each file has a host of its own, because these leave people, docs and settings behind.
test.use( { isAlone: "switching" } );

// The other tests leave docs of their own, so each one names those that it looks at.
const OWN = [ "own" , "both" , "theirs" ];
const modes = ( frame , ids ) => run( frame , ( ids ) => host.docs.list( "cards" ).then( ( all ) => Object.fromEntries( all.filter( ( { id } ) => ids.includes( id ) ).map( ( { id , mode } ) => [ id , mode ] ) ) ) , ids );
const file = ( frame , id ) => frame.evaluate( async ( id ) => Promise.all( ( await host.files.list( "cards" , id ) ).map( async ( { id } ) => ( await host.files.get( id ) ).blob.text() ) ).then( ( all ) => all.sort() ) , id );
const attach = ( frame , id , text ) => frame.evaluate( ( [ id , text ] ) => host.files.put( "cards" , id , new File( [ text ] , `${text}.txt` , { type: "text/plain" } ) ).then( () => "" ) , [ id , text ] );
const setMode = ( owner , mode , more = "" ) => settle( owner , "cards" , `new_docs: {encryption: ${mode}${more}}` );
const allow = ( page ) => answering( page , "yes" , () => page.evaluate( () => Docs.allow( Page.current , Docs.collection( Page.current , { collection: "cards" } ) ) ) );
const switches = ( page ) => page.evaluate( () => Switching.run( Page.current ) );

test( "docs and their files go both ways" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Alex" , async ( { page , mine , theirs , other } ) => {
		await make( mine , "own" );
		await attach( mine , "own" , "first" );
		await make( mine , "both" );
		await answering( owner , "yes" , () => share( mine , "both" , [ { account: other , can: "change" } ] ) );
		await attach( theirs , "both" , "ours" );
		await make( theirs , "theirs" );

		await setMode( owner , "host-readable" );
		let [ now , then ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		await allow( owner );
		await answering( owner , "yes" , () => switches( owner ) );
		expect( await modes( now , OWN ) ).toEqual( { own: "host-readable" , both: "host-readable" } );
		expect( await file( now , "own" ) ).toEqual( [ "first" ] );
		await attach( now , "own" , "second" );
		// Whoever has it says for themself whether they go along, and does not switch it.
		await allow( page );
		expect( await read( then , "both" ) ).toBe( "both" );
		expect( await file( then , "both" ) ).toEqual( [ "ours" ] );
		await answering( page , "no" , () => switches( page ) );
		expect( await modes( then , OWN ) ).toEqual( { both: "host-readable" , theirs: "end-to-end" } );
		// It is not asked again.
		await switches( page );

		await make( now , "gone" );
		await run( now , () => host.docs.delete( "cards" , "gone" ) );
		await setMode( owner , "end-to-end" );
		[ now , then ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		const mode = () => owner.evaluate( () => Page.current.collections.find( ( { name } ) => name === "cards" ).mode.mode );
		// It stops after the first one, and goes on when the page opens again.
		await answering( owner , "yes" , () => owner.evaluate( async () => {
			const { one } = Switching;
			let count = 0;
			Switching.one = function( ...values ) { return ++count > 1 ? Promise.reject( new Error( "stopped" ) ) : one.apply( this , values ); };
			await Switching.run( Page.current );
			Switching.one = one;
		}));
		expect( Object.values( await modes( now , OWN ) ).sort() ).toEqual( [ "end-to-end" , "host-readable" ] );
		now = await openApp( owner , host );
		await switches( owner );
		expect( await modes( now , OWN ) ).toEqual( { own: "end-to-end" , both: "end-to-end" } );
		expect( await file( now , "own" ) ).toEqual( [ "first" , "second" ] );
		expect( await read( then , "both" ) ).toBe( "both" );
		expect( await file( then , "both" ) ).toEqual( [ "ours" ] );
		// What is in the trash can still come back, so the host may still read here.
		expect( await mode() ).toBe( "host-readable" );
		await owner.evaluate( () => Docs.ask( Page.current , "docs.purge" , { collection: "cards" , id: "gone" } ) );
		await switches( owner );
		expect( await mode() ).toBe( "end-to-end" );
		expect( await modes( await openApp( owner , host ) , OWN ) ).toEqual( { own: "end-to-end" , both: "end-to-end" } );
	});
});

test( "what everyone has goes under a signed list" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Robin" , async ( { page } ) => {
		await setMode( owner , "host-readable" , ", seen_by: everyone, others_can: change" );
		let [ now , then ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		await owner.evaluate( () => Sharing.keepUp( Page.current ) );
		await allow( owner );
		await allow( page );
		// A lambda or a key has the host make the list.
		for ( const id of [ "one" , "two" ] ) await owner.evaluate( ( id ) => Docs.ask( Page.current , "docs.create" , { collection: "cards" , id , data: { title: id } } ) , id );
		expect( await modes( then , [ "one" , "two" ] ) ).toEqual( { one: "host-readable" , two: "host-readable" } );
		await setMode( owner , "end-to-end" , ", seen_by: everyone, others_can: change" );
		[ now , then ] = [ await openApp( owner , host ) , await openApp( page , host ) ];
		await answering( owner , "yes" , () => switches( owner ) );
		expect( await modes( now , [ "one" , "two" ] ) ).toEqual( { one: "end-to-end" , two: "end-to-end" } );
		expect( await modes( then , [ "one" , "two" ] ) ).toEqual( { one: "end-to-end" , two: "end-to-end" } );
		expect( await run( then , () => host.docs.set( "cards" , "one" , { title: "Yes" } ).then( () => "" ) ) ).toBe( "" );
		expect( await read( now , "one" ) ).toBe( "Yes" );
	});
});

test( "digits stay, and nobody comes along unseen" , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , "Kim" , async ( { other } ) => {
		await setMode( owner , "host-readable" );
		let now = await openApp( owner , host );
		await allow( owner );
		expect( await make( now , "digits" ) ).toBe( "" );
		await answering( owner , "yes" , () => share( now , "digits" , [ { account: other , can: "read" } ] ) );
		await owner.evaluate( () => Docs.ask( Page.current , "docs.set" , { collection: "cards" , id: "digits" , fields: { large: 1 } } ) );
		await setMode( owner , "end-to-end" );
		now = await openApp( owner , host );
		// The question names who has the docs, and whoever is not in it gets none.
		const done = switches( owner );
		await expect( owner.locator( "#ask" ) ).toContainText( "Kim" );
		await owner.locator( "#ask-no" ).click();
		await done;
		expect( await modes( now , [ "digits" ] ) ).toMatchObject( { digits: "host-readable" } );
		const got = await owner.evaluate( () => Switching.close( Page.current , Docs.collection( Page.current , { collection: "cards" } ) , "digits" , [] ).then( () => "" , ( { code } ) => code ) );
		expect( got ).toBe( "bad_list" );
		const text = await owner.evaluate( async ( account ) => {
			const { ask } = Docs;
			let sealed;
			// More digits than a script keeps, as a lambda can save them.
			Docs.ask = async function( page , verb , input , act ) {
				const answer = await ask.call( this , page , verb , input , act );
				if ( verb === "docs.key" ) answer.data = answer.data.replace( `"large":1` , `"large":12345678901234567890` );
				return answer;
			};
			const collection = Docs.collection( Page.current , { collection: "cards" } );
			const copy = Docs.copy( Page.current , collection );
			const { seal } = copy;
			copy.seal = function( item , id , data , ...more ) { sealed = JSON.stringify( data ); return seal.call( this , item , id , data , ...more ); };
			try { await Switching.close( Page.current , collection , "digits" , [ account ] ); } finally { Docs.ask = ask; delete copy.seal; }
			return sealed;
		} , other );
		expect( text ).toContain( "12345678901234567890" );
		expect( await modes( now , [ "digits" ] ) ).toMatchObject( { digits: "end-to-end" } );
	});
});
