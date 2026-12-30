// A key for one of two accounts of the same person, while the host swaps their names.
import { mkdtemp , rm , writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { expect , isOpen , test } from "./fixtures.js";
import { syncAll } from "./forging.js";
import { openApp } from "./share.js";
import { asked , lie } from "./lying.js";
test.use( { isAlone: "own_accounts" } );
test.setTimeout( 300_000 );

test( "a key for the account Play, and the host swaps the two own accounts" , async ( { owner , host } ) => { for ( const isLying of [ false , true ] ) {
	const place = await mkdtemp( path.join( tmpdir() , "r13-" ) );
	try {
		await writeFile( path.join( place , "script.mjs" ) , await host.command( "script-library" ) );
		const library = await import( pathToFileURL( path.join( place , "script.mjs" ) ) );
		await openApp( owner , host );
		if ( !isLying ) {
			await owner.goto( `${host.address}/_host/instances` );
			await owner.getByRole( "button" , { name: "Home" } ).click();
			const form = owner.locator( "form" ).filter( { hasText: "Add an account" } );
			await form.getByLabel( "Name" ).fill( "Play" );
			await form.getByRole( "button" , { name: "Add an account" } ).click();
			await expect( owner.locator( "#manage-said" ) ).toContainText( "The account is there." );
		}
		await owner.goto( host.address );
		await isOpen( owner );
		const accounts = Object.fromEntries( ( await owner.evaluate( async () => ( await Transport.send( "accounts.list" ) ).items ) ).map( ( { id , name } ) => [ name , id ] ) );
		await owner.locator( "#home-apps" ).getByRole( "button" , { name: /^Test as Sam/ } ).click();
		await owner.waitForFunction( () => Page.current?.me.name === "Sam" );
		await owner.evaluate( ( id ) => Page.answer( Page.current , { verb: "docs.create" , input: { collection: "cards" , id , data: { title: "the diary of Sam" } } } ) , `diary-${isLying}` );
		await syncAll( owner );
		// The screens that show the accounts were open before.
		await owner.goto( `${host.address}/_host/people` );
		await isOpen( owner );
		await owner.waitForTimeout( 1000 );
		if ( isLying ) await lie( owner , { [ accounts.Sam ]: "Play" , [ accounts.Play ]: "Sam" } );
		await owner.goto( `${host.address}/_host/keys` );
		const body = owner.locator( "#manage-body" );
		await body.getByRole( "button" , { name: "Make a key" , exact: true } ).click();
		await body.getByLabel( "Name" , { exact: true } ).fill( `for Play ${isLying}` );
		await body.getByLabel( "Play · Home" ).check();
		if ( isLying ) await owner.evaluate( () => { window.says = "wary"; } );
		await body.getByRole( "button" , { name: "Make a key" , exact: true } ).click();
		if ( isLying ) {
			await expect.poll( async () => ( await asked( owner ) ).join( "" ) ).toContain( "Play · Home (known here as Sam · Home)" );
			await expect( body.getByLabel( "Key" , { exact: true } ) ).toHaveCount( 0 );
			continue;
		}
		const field = body.getByLabel( "Key" , { exact: true } );
		await field.waitFor();
		const key = await field.inputValue();
		const fingerprint = await owner.evaluate( () => Crypt.fingerprint( Transport.hostKey() ) );
		const script = await library.connect( { address: host.address , fingerprint , key } );
		const docs = await script.docs.list( "cards" ).then( ( docs ) => docs.map( ( { data } ) => data.title ) , ( error ) => error.code ?? String( error ) );
		expect( docs ).toEqual( [] );
	} finally { await rm( place , { recursive: true } ); }
}});
