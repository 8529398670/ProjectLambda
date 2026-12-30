// What asks for undo counts only where it was asked for, also if its turn comes after the person went on.
import { mkdtemp , writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect , frameOf , test } from "./fixtures.js";
import { openApp , run , settle } from "./share.js";
test.use( { isAlone: "undo_elsewhere" } );
test.describe.configure( { mode: "serial" } );
test.setTimeout( 180_000 );

const textOf = ( owner ) => owner.evaluate( async () => ( await Transport.send( "collections.all" ) ).items.find( ( { name } ) => name === "cards" ).text );
const flood = ( frame ) => frame.evaluate( () => { setInterval( () => { for ( let i = 0; i < 20; i++ ) host.undo().catch( () => {} ); } , 50 ); } );
// Counts what the shell sends from then on.
const watch = ( owner ) => owner.evaluate( () => {
	window.sent = [];
	const { send } = Transport;
	Transport.send = function( verb , ...rest ) { window.sent.push( verb ); return send.call( this , verb , ...rest ); };
});
const settingsUndone = ( owner ) => owner.evaluate( () => window.sent.filter( ( verb ) => verb === "settings.undo" ).length );

for ( const how of [ "the page asks" , "the page says that keys were pressed" , "somebody presses the keys" ] ) test( `undo of a page does not reach the settings of the host: ${how}` , async ( { owner , host } ) => {
	await settle( owner , "cards" , "keep_trash: 5d" );
	await settle( owner , "cards" , "keep_trash: 9d" );
	const before = await textOf( owner );
	await owner.locator( ".shell-app" ).first().waitFor();
	const frame = await openApp( owner , host );
	await watch( owner );
	if ( how === "the page asks" ) await flood( frame );
	else if ( how.startsWith( "the page says" ) ) await owner.evaluate( () => { for ( let i = 0; i < 300; i++ ) Shortcuts.run( "undo" ); } );
	else await owner.evaluate( () => {
		// The host is slow, so that they still wait when the person goes on.
		const { go } = Undo;
		Undo.go = async function( ...given ) { await Undo.wait( 300 ); return go.apply( this , given ); };
		for ( let i = 0; i < 8; i++ ) Shortcuts.run( "undo" );
	});
	if ( how === "the page asks" ) await owner.waitForTimeout( 1000 );
	await owner.evaluate( () => Shell.visit( "/" ) );
	await owner.locator( ".shell-app" ).first().waitFor();
	await owner.evaluate( () => Undo.turn );
	expect( await settingsUndone( owner ) ).toBe( 0 );
	expect( await textOf( owner ) ).toBe( before );

	// There the owner can still take it back, and what it offers after that works there.
	await owner.evaluate( () => Shell.visit( "/_host/collections" ) );
	expect( await owner.evaluate( () => Undo.press( "undo" ) ) ).toBe( true );
	expect( await textOf( owner ) ).toContain( "keep_trash: 5d" );
	await owner.locator( "#manage-said" ).getByRole( "button" , { name: "Redo" } ).click();
	await expect.poll( () => textOf( owner ) ).toBe( before );
});

test( "undo of a page does not reach another app" , async ( { owner , host } ) => {
	const place = await mkdtemp( path.join( tmpdir() , "elsewhere-" ) );
	const app = path.join( place , "second.yaml" );
	await writeFile( app , "name: Second\nslug: second\nicon: check\npages: {/: test/pages/start}\n" );
	await host.command( "add-app" , app );
	await owner.goto( `${host.address}/second` );
	const second = await frameOf( owner );
	expect( await run( second , () => host.docs.create( "cards" , { title: "Mine" } , { id: "mine" } ).then( () => "saved" ) ) ).toBe( "saved" );
	await owner.evaluate( () => Shell.visit( "/test" ) );
	await owner.waitForFunction( () => Page.current?.app.slug === "test" );
	await flood( await frameOf( owner ) );
	await owner.waitForTimeout( 1000 );
	await owner.evaluate( () => Shell.visit( "/second" ) );
	await owner.waitForFunction( () => Page.current?.app.slug === "second" );
	await owner.evaluate( () => Undo.turn );
	expect( await run( await frameOf( owner ) , () => host.docs.get( "cards" , "mine" ).then( ( { data } ) => data.title ) ) ).toBe( "Mine" );
	// Here it does.
	expect( await owner.evaluate( () => Undo.press( "undo" ) ) ).toBe( true );
	expect( await run( await frameOf( owner ) , () => host.docs.get( "cards" , "mine" ).then( ( { data } ) => data.title ) ) ).toBe( "not_found" );
});
