// What exports and imports do with docs that the host can read and with those that it cannot.
import { execFile } from "node:child_process";
import { readFile , writeFile } from "node:fs/promises";
import { promisify } from "node:util";
import { expect , frameOf , test , undoing } from "./fixtures.js";
import { get , list , openTest , put } from "./files.js";

const run = promisify( execFile );
export const PHRASE = "a long passphrase";

export const body = ( page ) => page.locator( "#manage-body" );
export const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );
export const row = ( page , name ) => body( page ).locator( ".shell-row" , { hasText: name } );

const save = ( frame , id , data ) => frame.evaluate( async ( [ id , data ] ) => { await host.docs.replace( "cards" , id , data , { create: true } ); } , [ id , data ] );
export const read = ( frame , id ) => frame.evaluate( ( id ) => host.docs.get( "cards" , id ).then( ( doc ) => doc?.data ?? null , ( { code } ) => code ) , id );
const remove = ( frame , id ) => frame.evaluate( async ( id ) => {
	await host.docs.delete( "cards" , id );
	await host.send( "docs.purge" , { collection: "cards" , id } );
} , id );

// fill saves some docs, one of them with a file that it names.
export async function fill( owner ) {
	const frame = await openTest( owner );
	for ( const id of [ "same" , "other" , "both" , "gone" ] ) await save( frame , id , { title: `The ${id} one` } );
	const file = await put( frame , "gone" , "A text in a file. " , { times: 100 } );
	const second = await put( frame , "both" , "Another text. " , { times: 100 } );
	await save( frame , "both" , { title: "The both one" , picture: second.id } );
	return { file , second };
}

export async function exportSealed( owner , to ) {
	await owner.goto( "/_host/apps" );
	await button( owner , "Export" ).click();
	await body( owner ).getByLabel( "App" , { exact: true } ).selectOption( "test" );
	await body( owner ).getByLabel( "Passphrase" , { exact: true } ).fill( PHRASE );
	await body( owner ).getByLabel( "Passphrase again" ).fill( "something else" );
	await button( owner , "Make it" ).first().click();
	await expect( row( owner , "Export: test" ) ).toHaveCount( 0 );
	const ids = () => owner.evaluate( () => Transport.send( "exports.all" ).then( ( { items } ) => items.filter( ( { path } ) => path ).map( ( { id } ) => id ) ) );
	const before = await ids();
	await body( owner ).getByLabel( "Passphrase again" ).fill( PHRASE );
	await button( owner , "Make it" ).first().click();
	// Another test can have made one before.
	const made = async () => ( await ids() ).find( ( id ) => !before.includes( id ) );
	await expect.poll( made , { timeout: 30_000 } ).toBeTruthy();
	const link = body( owner ).locator( `a[href*="${await made()}"]` );
	await link.waitFor( { timeout: 30_000 } );
	const waiting = owner.waitForEvent( "download" );
	await link.click();
	await ( await waiting ).saveAs( to );
}

// choose picks a file and opens it.
export async function choose( page , place , file ) {
	await place.locator( "input[type=file]" ).setInputFiles( file );
	await place.getByLabel( "Passphrase" , { exact: true } ).fill( PHRASE );
	await place.getByRole( "button" , { name: "Open" , exact: true } ).click();
}

const keep = ( owner , what ) => body( owner ).getByLabel( /are different here/ ).selectOption( { label: what } );

export function testExports( { isReadable } ) {
	test.use( { isReadable } );
	test.slow();

	test( "an export comes back beside what is here" , async ( { owner } , info ) => {
		const { second } = await fill( owner );
		const file = info.outputPath( "test.export" );
		await exportSealed( owner , file );
		const now = await openTest( owner );
		await save( now , "other" , { title: "Changed" } );
		await save( now , "both" , { title: "Changed too" , picture: second.id } );
		await remove( now , "gone" );

		await owner.goto( "/_host/apps" );
		await button( owner , "Import" ).click();
		await choose( owner , body( owner ) , file );
		await expect( row( owner , "cards" ) ).toContainText( "2 that are different here" );
		// Nobody asked for the settings.
		await button( owner , "Import" ).click();
		await keep( owner , "Keep both" );
		await button( owner , "Save the rest" ).click();
		await expect( body( owner ) ).toContainText( "Everything is in." );

		const after = await openTest( owner );
		expect( ( await read( after , "gone" ) ).title ).toBe( "The gone one" );
		const [ back ] = await list( after , "gone" );
		expect( ( await get( after , back.id ) ).text ).toContain( "A text in a file." );
		expect( [ ( await read( after , "other" ) ).title , ( await read( after , "both" ) ).title ] ).toEqual( [ "Changed" , "Changed too" ] );
		const all = await after.evaluate( () => host.send( "docs.list" , { collection: "cards" , limit: 100 } ).then( ( { items } ) => items.map( ( { id , data } ) => [ id , data ] ) ) );
		const [ [ copy , data ] ] = all.filter( ( [ id ] ) => id.startsWith( "both-" ) );
		expect( data.title ).toBe( "The both one" );
		// It names its own file now.
		const [ own ] = await list( after , copy );
		expect( [ data.picture , own.id === second.id ] ).toEqual( [ own.id , false ] );
		expect( ( await get( after , own.id ) ).text ).toContain( "Another text." );
		expect( all.filter( ( [ id ] ) => id.startsWith( "other-" ) ) ).toHaveLength( 1 );

		// A second time takes the ones from the file.
		await owner.goto( "/_host/apps" );
		await button( owner , "Import" ).click();
		await choose( owner , body( owner ) , file );
		await button( owner , "Import" ).click();
		await keep( owner , "Take the one from the file" );
		await button( owner , "Save the rest" ).click();
		await expect( body( owner ) ).toContainText( "Everything is in." );
		const last = await openTest( owner );
		expect( [ ( await read( last , "other" ) ).title , ( await read( last , "both" ) ).picture ] ).toEqual( [ "The other one" , second.id ] );
		expect( ( await get( last , second.id ) ).text ).toContain( "Another text." );
		// All of it is one step of the app.
		const { done , asked } = await undoing( owner );
		expect( done , asked ).toBe( true );
		const before = await frameOf( owner );
		await expect.poll( () => read( before , "other" ) ).toEqual( { title: "Changed" } );
		expect( ( await read( before , "both" ) ).title ).toBe( "Changed too" );

		// With nothing to choose, one press is enough.
		for ( const { id } of await before.evaluate( () => host.docs.list( "cards" ) ) ) await remove( before , id );
		await owner.goto( "/_host/apps" );
		await button( owner , "Import" ).click();
		await choose( owner , body( owner ) , file );
		await button( owner , "Import" ).click();
		await expect( body( owner ) ).toContainText( "Everything is in." );
		expect( ( await read( await openTest( owner ) , "other" ) ).title ).toBe( "The other one" );
	});

	test( "a readable export is a zip file that comes back" , async ( { owner } , info ) => {
		const { file: first } = await fill( owner );
		const place = info.outputPath( "test.zip" );
		await owner.goto( "/_host/apps" );
		await button( owner , "Export" ).click();
		await body( owner ).getByLabel( "App" , { exact: true } ).selectOption( "test" );
		await button( owner , "Make it" ).last().click();
		const waiting = owner.waitForEvent( "download" );
		await button( owner , "Save the file" ).click();
		await ( await waiting ).saveAs( place );

		await run( "unzip" , [ "-tq" , place ] );
		const show = async ( name ) => ( await run( "unzip" , [ "-p" , place , name ] ) ).stdout;
		expect( JSON.parse( await show( "docs/cards/gone.json" ) ).data ).toEqual( { title: "The gone one" } );
		expect( await show( "files/cards/gone/*" ) ).toContain( "A text in a file." );
		expect( await show( "config.yaml" ) ).toContain( "test/pages/start" );
		expect( await show( "code/test/pages/start/index.html" ) ).toContain( "<html" );

		const before = await openTest( owner );
		await remove( before , "gone" );
		await save( before , "other" , { title: "Changed" } );
		// Another program packs it again, smaller.
		const [ folder , packed ] = [ info.outputPath( "opened" ) , info.outputPath( "again.zip" ) ];
		await run( "unzip" , [ "-q" , place , "-d" , folder ] );
		await run( "zip" , [ "-qr" , packed , "." ] , { cwd: folder } );
		await owner.goto( "/_host/apps" );
		await button( owner , "Import" ).click();
		await body( owner ).locator( "input[type=file]" ).setInputFiles( packed );
		await expect( row( owner , "cards" ) ).toContainText( "1 that are different here" );
		await keep( owner , "Take the one from the file" );
		await button( owner , "Import" ).click();
		await expect( owner.locator( "#manage-said" ) ).toHaveText( "Everything is in." );
		const after = await openTest( owner );
		expect( [ ( await read( after , "gone" ) ).title , ( await read( after , "other" ) ).title ] ).toEqual( [ "The gone one" , "The other one" ] );
		const [ back ] = await list( after , "gone" );
		expect( back.name ).toBe( "a.txt" );
		expect( ( await get( after , back.id ) ).length ).toBe( first.size );

		// One byte of it is wrong.
		const bytes = await readFile( place );
		bytes[ bytes.indexOf( "The gone one" ) ] ^= 1;
		await writeFile( place , bytes );
		await owner.goto( "/_host/apps" );
		await button( owner , "Import" ).click();
		await body( owner ).locator( "input[type=file]" ).setInputFiles( place );
		await expect( owner.locator( "#problem" ) ).toContainText( "This zip file cannot be read" );
	});

}
