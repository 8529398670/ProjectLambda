// What one person wrote, in a tab where somebody else is signed in now.
import { expect , invite , isKept , join , keptFrameOf , linkOf , signIn , test } from "./fixtures.js";
import { make , openApp , run , settle } from "./share.js";
import { goAway } from "./waiting.js";
test.use( { isAlone: "other_person" } );
test.setTimeout( 100_000 );
const set = ( frame , id , title ) => run( frame , ( id , title ) => host.docs.set( "cards" , id , { title } ).then( ( { waiting } ) => waiting ?? false ) , id , title );
const rows = ( page ) => page.evaluate( () => Waiting.count() );
const look = ( page ) => page.evaluate( () => ( { me: document.getElementById( "bar-name" ).textContent , all: Waiting.all().length , line: document.getElementById( "waiting-line" ).checkVisibility() } ) );
for ( const kind of [ "refused" , "waiting" , "page" , "kept" ] ) test( `another tab signs in as somebody else: ${kind}` , async ( { owner , browser , host } ) => {
	const other = await browser.newContext();
	const idas = await other.newPage();
	await join( idas , await invite( owner , host ) , `Ida ${kind}` );
	const link = await linkOf( idas , host );
	await other.close();
	await settle( owner , "cards" , "new_docs: {encryption: end-to-end}" );
	let frame = await openApp( owner , host );
	const id = `private-${kind}`;
	await make( frame , id );
	if ( kind === "kept" ) {
		// A page that the version before kept does not say whose it is.
		await isKept( owner , "/test" );
		await owner.addInitScript( () => { if ( window === top ) addEventListener( "DOMContentLoaded" , () => {
			const { find } = SavedPages;
			SavedPages.find = async function( ...how ) {
				const found = await find.apply( this , how );
				if ( found ) delete found.person;
				return found;
			};
		} , { once: true } ); } );
		await owner.context().setOffline( true );
		await owner.reload();
		frame = await keptFrameOf( owner );
	}
	await goAway( owner );
	expect( await set( frame , id , "What Sam wrote in private" ) ).toBe( true );
	if ( kind === "refused" ) await owner.evaluate( () => Waiting.stop( [ ...Waiting.entries.values() ][ 0 ] , "refused" , { code: "no_room" , message: "no" } ) );
	// The host is there for the other tab before this one has sent anything.
	else await owner.evaluate( () => { Waiting.SPREAD = 0; Waiting.restUntil = Date.now() + 15_000; } );
	await owner.context().setOffline( false );
	const second = await owner.context().newPage();
	await signIn( second , link );
	expect( ( await look( second ) ).all ).toBe( 0 );
	// Somebody presses Home in the first tab. For "page" nobody does anything but the page, which reads.
	if ( kind === "page" ) await run( frame , () => host.docs.query( "cards" , {} ).then( () => "" ) ).catch( String );
	// The tab begins anew, and what ran in it ends with that.
	else await owner.evaluate( () => { Shell.visit( "/" ); } );
	await expect.poll( async () => ( await look( owner ).catch( () => ( {} ) ) ).me , { timeout: 20_000 } ).toBe( `Ida ${kind}` );
	await owner.waitForTimeout( kind === "refused" ? 1000 : 14_000 );
	const seen = await look( owner );
	let list = "";
	if ( seen.line ) {
		await owner.locator( "#waiting-line" ).click();
		list = await owner.locator( "#waiting-list" ).innerText();
		if ( kind === "refused" ) {
			await owner.locator( "#waiting-list" ).getByRole( "button" , { name: "Leave it out" } ).click();
			await owner.locator( "#ask" ).getByRole( "button" , { name: "Leave it out" } ).click();
			await owner.waitForTimeout( 500 );
		}
	}
	const left = await rows( second );
	expect.soft( seen.all ).toBe( 0 );
	expect.soft( list ).not.toContain( "What Sam wrote" );
	expect( left ).toBe( 1 );
});
