// A tab of somebody who came back with a PIN, and so has no signed list, when somebody else signs in in another tab.
import { another , expect , invite , join , linkOf , signIn , test } from "./fixtures.js";
import { allow , openApp , run , settle } from "./share.js";
test.use( { isAlone: "no_list" , isReadable: true , signingIn: "{passwords: true}" } );
test.setTimeout( 100_000 );
async function people( owner , browser , host , tag ) {
	const group = await invite( owner , host , "user" , { places: 2 } );
	await another( browser , ( page ) => join( page , group , `Kim${tag}` , "123456" ) );
	const lee = await ( await browser.newContext() ).newPage();
	await join( lee , group , `Lee${tag}` , "654321" );
	const link = await linkOf( lee , host );
	const shared = await browser.newContext();
	const first = await shared.newPage();
	await first.goto( group );
	await first.locator( "#return-name" ).fill( `Kim${tag}` );
	await first.locator( "#return-pin" ).fill( "123456" );
	await first.locator( "#return-form button" ).click();
	await expect( first.locator( "#home-closed" ) ).toBeVisible();
	return { lee , link , shared , first };
}

test( "a new password never goes to somebody else" , async ( { owner , browser , host } ) => {
	const { lee , link , shared , first } = await people( owner , browser , host , "a" );
	await first.goto( `${host.address}/_host/account` );
	const card = first.locator( "#screen-account .card" ).filter( { has: first.getByRole( "heading" , { name: "Password" , exact: true } ) } );
	await card.getByLabel( "New password" ).fill( "five other words of kim" );
	await signIn( await shared.newPage() , link );
	await card.getByRole( "button" , { name: "Save" } ).click( { timeout: 3000 } ).catch( () => {} );
	await expect( first.locator( "#bar-name" ) ).toHaveText( "Leea" , { timeout: 20_000 } );
	const look = await lee.evaluate( () => Transport.send( "second.look" ) );
	expect( look.password ?? null ).toBeNull();
});

test( "a doc never goes to somebody else" , async ( { owner , browser , host } ) => {
	await settle( owner , "cards" , "new_docs: {encryption: host-readable}" );
	const { lee , link , shared , first } = await people( owner , browser , host , "b" );
	const theirs = await openApp( lee , host );
	await allow( lee );
	const frame = await openApp( first , host );
	await signIn( await shared.newPage() , link );
	await run( frame , () => host.docs.create( "cards" , { title: "Private words" } , { id: "two" } ).then( () => "" ) ).catch( String );
	await expect( first.locator( "#bar-name" ) ).toHaveText( "Leeb" , { timeout: 20_000 } );
	const listed = await run( theirs , () => host.docs.list( "cards" ).then( ( docs ) => docs.map( ( { data } ) => data.title ) ) );
	expect( listed ).not.toContain( "Private words" );
});

test( "the same person signs in once more, and the first tab goes on" , async ( { browser , host } ) => {
	await another( browser , async ( page , context ) => {
		await signIn( page , await host.link() );
		await page.evaluate( () => { window.isFirst = true; } );
		await signIn( await context.newPage() , await host.link() );
		await page.evaluate( () => document.dispatchEvent( new Event( "visibilitychange" ) ) );
		await page.waitForTimeout( 2000 );
		expect( await page.evaluate( () => [ window.isFirst , document.getElementById( "problem" ).textContent ] ) ).toEqual( [ true , "" ] );
	});
});
