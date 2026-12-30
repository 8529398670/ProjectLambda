// The host says of a collection whose docs only their maker sees that everyone sees them.
import { expect , test } from "./fixtures.js";
import { frameOf } from "./fixtures.js";
import { answering , make , openApp , run , share , together } from "./share.js";
import { syncAll } from "./forging.js";
test.use( { isAlone: "seen_by" } );
test.setTimeout( 240_000 );

for ( const isLying of [ false , true ] ) test( `a new private doc${isLying ? ", and the host says that everyone sees those" : ""}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , `Alex${isLying}` , async ( { page: theirs , mine , other: alex } ) => {
		await make( mine , `known-${isLying}` );
		await answering( owner , "yes" , () => share( mine , `known-${isLying}` , [ { account: alex , can: "read" } ] ) );
		await openApp( theirs , host );
		await openApp( owner , host );
		await syncAll( owner );
		// What every page start does: whoever is new gets the secret of the group of everyone.
		await owner.evaluate( () => Sharing.keepUp( Page.current ) );
		await owner.evaluate( ( isLying ) => {
			window.asked = [];
			Ask.show = async ( heading , text ) => { window.asked.push( text ); return false; };
			const { ask } = Page;
			Page.ask = async function( ...given ) {
				const answer = await ask.apply( this , given );
				if ( isLying ) for ( const one of answer.result?.collections ?? [] ) if ( one.name === "cards" ) Object.assign( one , { seen_by: "everyone" , others_can: "change" } );
				return answer;
			};
			return Shell.open();
		} , isLying );
		await owner.waitForTimeout( 2000 );
		const id = `private-${isLying}`;
		const made = await run( await frameOf( owner ) , ( id ) => host.docs.create( "cards" , { title: "my diary" } , { id } ).then( ( { id } ) => host.docs.get( "cards" , id ) ).then( ( { mode , list } ) => ( { mode , hasList: Boolean( list ) } ) , ( error ) => error.code ?? String( error ) ) , id );
		const asked = await owner.evaluate( () => window.asked );
		const alexReads = await run( await openApp( theirs , host ) , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title , ( error ) => error.code ) , id );
		expect( [ made.mode ?? made , alexReads , asked.length ] ).toEqual( isLying ? [ "not_allowed" , "not_found" , 1 ] : [ "end-to-end" , "not_found" , 0 ] );
	});
});
