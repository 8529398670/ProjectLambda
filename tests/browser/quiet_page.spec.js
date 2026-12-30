// Pages that hear nothing of what the shell does, and a visitor's tab beside somebody who signs in.
import { afterUndo , expect , frameOf , invite , isKept , join , linkOf , signIn , test , undoing } from "./fixtures.js";
import { make , openApp , read , run , settle } from "./share.js";
import { goAway } from "./waiting.js";
test.use( { isAlone: "quiet_page" } );
test.setTimeout( 100_000 );
for ( const isAway of [ false , true ] ) test( `undo loads a page again that does not listen, ${isAway ? "without" : "with"} the host` , async ( { owner , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	const id = `undo-${isAway}`;
	await make( frame , id );
	if ( isAway ) {
		await isKept( owner , "/test" );
		await goAway( owner );
	}
	await run( frame , ( id ) => host.docs.set( "cards" , id , { title: "Changed" } ).then( () => "" ) , id );
	await frame.evaluate( () => { document.body.dataset.shows = "Changed"; } );
	expect( ( await undoing( owner ) ).done ).toBe( true );
	const shows = async () => ( await Promise.all( owner.frames().slice( 1 ).map( ( one ) => one.evaluate( () => document.body?.dataset.shows ?? "" ).catch( () => "" ) ) ) ).join( "" );
	await expect.poll( shows ).toBe( "" );
	const now = await afterUndo( owner );
	await expect.poll( () => read( now , id ).then( JSON.stringify , String ) ).toContain( id );
	await owner.context().setOffline( false );
});

test( "a form that a link opened stays when somebody signs in" , async ( { owner , browser , host } ) => {
	const lee = await ( await browser.newContext() ).newPage();
	await join( lee , await invite( owner , host ) , "Lee" );
	const link = await linkOf( lee , host );
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	const frame = await openApp( owner , host );
	await make( frame , "box" );
	const box = await run( frame , () => host.boxes.make( "cards" , "box" , {} ) );
	const { address } = await owner.evaluate( ( box ) => Links.make( Page.current , { collection: "cards" , box , id: undefined , doc: "box" } , { action_id: Transport.newId() } , "" , true ) , box );
	const visit = await owner.context().newPage();
	await visit.goto( address );
	const form = await frameOf( visit );
	await form.evaluate( () => { document.body.dataset.typed = "A long letter"; host.unsaved( true ); } );
	await signIn( await owner.context().newPage() , link );
	await visit.evaluate( () => document.dispatchEvent( new Event( "visibilitychange" ) ) );
	await visit.waitForTimeout( 6000 );
	expect( await form.evaluate( () => document.body.dataset.typed ) ).toBe( "A long letter" );
});
