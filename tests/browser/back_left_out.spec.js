// Going back while the host leaves out one of the docs that the page showed as they were.
import { expect , test } from "./fixtures.js";
import { set , syncAll } from "./forging.js";
import { make , openApp } from "./share.js";
test.use( { isAlone: "back_left_out" } );

for ( const left of [ false , true ] ) test( `going back with two docs, one left out by the host: ${left}` , async ( { owner , host } ) => {
	const ids = [ `one-${left}` , `two-${left}` ];
	const start = await openApp( owner , host );
	for ( const id of ids ) await make( start , id );
	for ( const title of [ "second" , "third" ] ) for ( const id of ids ) await set( await openApp( owner , host ) , id , title );
	await syncAll( owner );
	const found = await owner.evaluate( async ( [ ids , left ] ) => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Past.load( page , {} );
		// Right after both were at "second".
		await Past.visit( Past.list , Past.list.items[ 2 ] );
		await new Promise( ( done ) => { setTimeout( done , 1500 ); } );
		const titleOf = async ( id ) => ( await Past.read( Page.current , collection , "docs.get" , { id } ) ).result.data.title;
		const seen = [ await titleOf( ids[ 0 ] ) , await titleOf( ids[ 1 ] ) ];
		const [ asked , said ] = [ [] , [] ];
		Ask.show = async ( heading , text ) => { asked.push( text ); return true; };
		const { say , ask } = Undo;
		Undo.say = function( text , ...rest ) { said.push( text ); return say.call( this , text , ...rest ); };
		const uuid = Docs.copy( page , collection ).find( ids[ 1 ] ).item.uuid;
		Undo.ask = async function( page , verb , ...rest ) {
			const answer = await ask.call( this , page , verb , ...rest );
			return left && verb === "docs.since" ? { ...answer , docs: answer.docs.filter( ( one ) => one.uuid !== uuid ) } : answer;
		};
		let code = "";
		try { await Past.goBack(); } catch ( error ) { code = error.code ?? String( error ); }
		Undo.ask = ask;
		await Docs.sync( Page.current , collection );
		const copy = Docs.copy( Page.current , collection );
		return { seen , asked , said , code , now: ids.map( ( id ) => copy.dataOf( copy.find( id ) ).title ) };
	} , [ ids , left ] );
	expect( found.seen ).toEqual( [ "second" , "second" ] );
	expect( found ).toMatchObject( left ? { code: "bad_doc" , asked: [] , now: [ "third" , "third" ] } : { code: "" , now: [ "second" , "second" ] } );
});
