// Going back to how it was: what the person saw before the button, and what is saved after a yes.
import { expect , test } from "./fixtures.js";
import { make , openApp } from "./share.js";
import { set , syncAll } from "./forging.js";
test.use( { isAlone: "back_as_shown" } );
test.setTimeout( 240_000 );

for ( const lie of [ "none" , "an older state than what was shown" , "nothing after the yes" ] ) test( `going back: ${lie}` , async ( { owner , host } ) => {
	const id = `gb-${lie.length}`;
	await make( await openApp( owner , host ) , id );
	// Each from a page of its own, so that they are actions of their own.
	for ( const title of [ "second" , "third" , "fourth" ] ) await set( await openApp( owner , host ) , id , title );
	await syncAll( owner );
	const said = await owner.evaluate( async ( [ id , lie ] ) => {
		const page = Page.current;
		const collection = Docs.collection( page , { collection: "cards" } );
		await Past.load( page , {} );
		const list = Past.list;
		await Past.visit( list , list.items[ 1 ] );
		await new Promise( ( done ) => { setTimeout( done , 1500 ); } );
		const seen = ( await Past.read( Page.current , collection , "docs.get" , { id } ) ).result.data;
		const [ asked , said ] = [ [] , [] ];
		let isYes = false;
		Ask.show = async ( heading , text ) => { asked.push( text ); isYes = true; return true; };
		const { say , ask } = Undo;
		Undo.say = function( text , ...rest ) { said.push( text ); return say.call( this , text , ...rest ); };
		const verbs = [];
		Undo.ask = async function( page , verb , input , ...rest ) {
			verbs.push( verb );
			const isLook = verb === "docs.since";
			const answer = await ask.call( this , page , verb , isLook && lie.startsWith( "an older" ) ? { ...input , action: list.items[ 2 ].action , at: list.items[ 2 ].action } : input , ...rest );
			return isLook && lie.startsWith( "nothing" ) && isYes ? { ...answer , docs: [] } : answer;
		};
		let code = "";
		try { await Past.goBack(); } catch ( error ) { code = error.code ?? String( error ); }
		Undo.ask = ask;
		await Docs.sync( Page.current , collection );
		const copy = Docs.copy( Page.current , collection );
		return { items: list.items.length , verbs , seen: seen.title , asked , said , code , now: copy.dataOf( copy.find( id ) ).title };
	} , [ id , lie ] );
	if ( lie === "none" ) expect( [ said.seen , said.now , said.code ] ).toEqual( [ "third" , "third" , "" ] );
	else if ( lie.startsWith( "an older" ) ) expect( [ "third" , "fourth" ] ).toContain( said.now );
	// It must not say that it went back.
	else expect( [ said.now , said.said.filter( Boolean ) ] ).toEqual( [ "fourth" , [] ] );
});
