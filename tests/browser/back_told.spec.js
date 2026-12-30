// Going back while the host names a doc and says that it has no earlier states, or that others made them.
import { expect , test } from "./fixtures.js";
import { set , syncAll } from "./forging.js";
import { make , openApp } from "./share.js";
test.use( { isAlone: "back_told" } );
test.setTimeout( 200_000 );

for ( const left of [ "" , "notes" , "own" ] ) test( `going back with two docs, one told differently: ${left || "honest"}` , async ( { owner , host } ) => {
	const ids = [ `one-${left}` , `two-${left}` ];
	const start = await openApp( owner , host );
	for ( const id of ids ) await make( start , id );
	for ( const title of [ "second" , "third" ] ) for ( const id of ids ) await set( await openApp( owner , host ) , id , title );
	await syncAll( owner );
	const found = await owner.evaluate( async ( [ ids , left ] ) => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Past.load( page , {} );
		await Past.visit( Past.list , Past.list.items[ 2 ] );
		await new Promise( ( done ) => { setTimeout( done , 1500 ); } );
		const titleOf = async ( id ) => ( await Past.read( Page.current , collection , "docs.get" , { id } ) ).result.data.title;
		const seen = [ await titleOf( ids[ 0 ] ) , await titleOf( ids[ 1 ] ) ];
		const [ asked , said , given ] = [ [] , [] , [] ];
		Ask.show = async ( heading , text ) => { asked.push( text ); return true; };
		const { say , ask } = Undo;
		Undo.say = function( text , ...rest ) { said.push( text ); return say.call( this , text , ...rest ); };
		const uuid = Docs.copy( page , collection ).find( ids[ 1 ] ).item.uuid;
		Undo.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			if ( verb !== "docs.since" ) return answer;
			const mine = answer.docs.find( ( one ) => one.uuid === uuid );
			if ( mine ) given.push( [ Object.keys( mine ) , mine.notes?.map( ( note ) => Object.keys( note ).join() ) ] );
			return { ...answer , docs: answer.docs.map( ( one ) => one.uuid !== uuid ? one : left === "notes" ? { ...one , notes: [] } : left === "own" ? { ...one , notes: one.notes.map( ( note ) => ( { ...note , is_own: false } ) ) } : one ) };
		};
		let code = "";
		try { await Past.goBack(); } catch ( error ) { code = error.code ?? String( error ); }
		Undo.ask = ask;
		await Docs.sync( Page.current , collection );
		const copy = Docs.copy( Page.current , collection );
		return { seen , asked , said , code , given: given[ 0 ] , now: ids.map( ( id ) => copy.dataOf( copy.find( id ) ).title ) };
	} , [ ids , left ] );
	expect( found.seen ).toEqual( [ "second" , "second" ] );
	if ( left === "own" ) expect( found.asked[ 0 ] ).toContain( "Others changed something" );
	if ( left ) expect( found.code || found.now[ 1 ] ).not.toBe( "third" );
	else expect( found.now ).toEqual( [ "second" , "second" ] );
});
