// A share is undone, and the host says that the doc belongs to whoever got it.
import { expect , frameOf , test } from "./fixtures.js";
import { answering , make , openApp , run , share , together } from "./share.js";
import { set , syncAll } from "./forging.js";
test.use( { isAlone: "undo_owner" } );
test.setTimeout( 300_000 );

for ( const isLying of [ false , true ] ) test( `undoing a share, and the host lies about the owner: ${isLying}` , async ( { owner , browser , host } ) => {
	await together( { owner , browser , host } , `Mallory${isLying}` , async ( { page: theirs , mine , other } ) => {
		const id = `plan-${isLying}`;
		await make( mine , id );
		await syncAll( owner );
		await answering( owner , "yes" , () => share( mine , id , [ { account: other , can: "read" } ] ) );
		const found = await owner.evaluate( async ( [ id , other , isLying ] ) => {
			const [ asked , said ] = [ [] , [] ];
			const { ask } = Transport;
			const walk = ( value ) => {
				if ( Array.isArray( value ) ) return value.map( walk );
				if ( value === null || typeof value !== "object" || ArrayBuffer.isView( value ) || value instanceof Blob ) return value;
				const next = Object.fromEntries( Object.entries( value ).map( ( [ key , one ] ) => [ key , walk( one ) ] ) );
				if ( next.id === id && typeof next.owner === "string" ) next.owner = other;
				return next;
			};
			Transport.ask = async function( ...given ) {
				const answer = await ask.apply( this , given );
				return isLying && answer.result ? { ...answer , result: walk( answer.result ) } : answer;
			};
			Ask.show = async ( heading , text ) => { asked.push( text ); return true; };
			const { say } = Undo;
			Undo.say = function( text , ...rest ) { said.push( text ); return say.call( this , text , ...rest ); };
			let code = "";
			try { await Undo.press( "undo" ); } catch ( error ) { code = error.code ?? String( error ); }
			return { asked , said , code };
		} , [ id , other , isLying ] );
		// What is written after the undo is still for Mallory, or not.
		await owner.reload();
		const saved = await set( await openApp( owner , host ) , id , "written after the undo" );
		const reads = await run( await openApp( theirs , host ) , ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title ) , id );
		// Nobody signs who owns a doc. If the host says that it is theirs now, they keep it, and the person hears that.
		if ( isLying ) expect( found.said.join( " " ) ).toContain( `Mallory${isLying}` );
		else expect( reads ).toBe( "not_found" );
	});
});
