// What becomes of who has a doc when it goes out with an export and comes in again.
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { another , expect , fromMenu , invite , isOpen , join , signIn , test } from "./fixtures.js";
import { allow , answering , listed as listedAll , make , openApp , read , run , share , together } from "./share.js";
import { body , button , choose , exportSealed } from "./exporting.js";
import { TestHost } from "./host.js";

const unzip = promisify( execFile );
const access = ( frame , id ) => run( frame , ( id ) => host.docs.access( "cards" , id ).then( ( { members } ) => members.map( ( { name , can } ) => `${name} ${can}` ).sort() ) , id );

// Others use the same host.
const listed = async ( frame ) => ( await listedAll( frame ) ).filter( ( id ) => !id.startsWith( "files-" ) );

async function saved( page , place , work ) {
	const waiting = page.waitForEvent( "download" );
	await work();
	await ( await waiting ).saveAs( place );
}

async function exportReadable( owner , place ) {
	await owner.goto( "/_host/apps" );
	await button( owner , "Export" ).click();
	await body( owner ).getByLabel( "App" , { exact: true } ).selectOption( "test" );
	await button( owner , "Make it" ).last().click();
	await saved( owner , place , () => button( owner , "Save the file" ).click() );
}

export function testMoving( isReadable ) {
	// An export has every doc there is, so other tests may leave none here.
	test.use( { isReadable , isAlone: "moving" } );
	test.slow();

	test( "whoever brings shared docs to another host says who has them there" , async ( { owner , browser , host } , info ) => {
		const [ sealed , readable ] = [ info.outputPath( "test.export" ) , info.outputPath( "test.zip" ) ];
		await together( { owner , browser , host , isReadable } , "Alex" , async ( { mine , other } ) => {
			const group = await run( mine , () => host.groups.create( "Family" ) );
			await answering( owner , "yes" , () => run( mine , ( id , account ) => host.groups.change( id , { account , can: "change" } ).then( () => "" ) , group.id , other ) );
			await make( mine , "shopping" , { group: "Family" } );
			await make( mine , "plan" );
			await share( mine , "plan" , [ { account: other , can: "read" } ] );
			await make( mine , "own" );
			await exportReadable( owner , readable );
			if ( isReadable ) await exportSealed( owner , sealed );
		} );
		const { stdout } = await unzip( "unzip" , [ "-p" , readable , "about.json" ] );
		expect( JSON.parse( stdout ).people.map( ( { name } ) => name ).sort() ).toEqual( [ "Alex" , "Sam" ] );

		for ( const place of isReadable ? [ readable , sealed ] : [ readable ] ) {
			const there = await TestHost.start( { isReadable } );
			try {
				await another( browser , async ( page ) => {
					await signIn( page , await there.link() );
					const link = await invite( page , there );
					await another( browser , async ( bo ) => {
						await join( bo , link , "Bo" );
						await isOpen( bo );
						await page.evaluate( () => Letting.vouch() );
						await page.goto( `${there.address}/_host/apps` );
						await button( page , "Import" ).click();
						if ( place === sealed ) {
							await choose( page , body( page ) , place );
							await button( page , "Import" ).click();
						} else await body( page ).locator( "input[type=file]" ).setInputFiles( place );
						// Nobody is taken for somebody else.
						await expect( body( page ).getByLabel( "Alex is" ) ).toHaveValue( "" );
						await body( page ).getByLabel( "Alex is" ).selectOption( { label: "Bo" } );
						await body( page ).getByLabel( "Sam is" ).selectOption( { label: "Me" } );
						await button( page , place === sealed ? "Save the rest" : "Import" ).click();
						await expect( page.locator( place === sealed ? "#manage-body" : "#manage-said" ) ).toContainText( "Everything is in." , { timeout: 30_000 } );
						const [ mine , theirs ] = [ await openApp( page , there ) , await openApp( bo , there ) ];
						if ( isReadable ) await allow( bo );
						expect( await listed( mine ) ).toEqual( [ "own" , "plan" , "shopping" ] );
						expect( await listed( theirs ) ).toEqual( [ "plan" , "shopping" ] );
						expect( await read( theirs , "plan" ) ).toBe( "plan" );
						expect( await access( mine , "plan" ) ).toEqual( [ "Bo read" , "Sam change" ] );
						expect( await access( mine , "shopping" ) ).toEqual( [ "Family change" ] );
						expect( await run( theirs , () => host.docs.set( "cards" , "plan" , { title: "No" } ).then( () => "" ) ) ).toBe( "read_only" );
						expect( await run( theirs , () => host.docs.set( "cards" , "shopping" , { title: "Milk" } ).then( () => "" ) ) ).toBe( "" );
					} );
				} );
			} finally { await there.stop(); }
		}
	} );

	test( "a copy from an export has the same people" , async ( { owner , browser , host } , info ) => {
		const place = info.outputPath( "test.export" );
		await together( { owner , browser , host , isReadable } , "Kim" , async ( { page , mine , other } ) => {
			await make( mine , "trip" );
			await answering( owner , "yes" , () => share( mine , "trip" , [ { account: other , can: "change" } ] ) );
			await exportSealed( owner , place );
			const now = await openApp( owner , host );
			await run( now , () => host.docs.set( "cards" , "trip" , { title: "Later" } ) );
			await owner.goto( "/_host/apps" );
			await button( owner , "Import" ).click();
			await choose( owner , body( owner ) , place );
			await button( owner , "Import" ).click();
			await expect( body( owner ).getByLabel( "Kim is" ) ).toHaveValue( other );
			await body( owner ).getByLabel( /are different here/ ).selectOption( { label: "Keep both" } );
			await button( owner , "Save the rest" ).click();
			await expect( body( owner ) ).toContainText( "Everything is in." );
			const theirs = await openApp( page , host );
			const copy = ( await listed( theirs ) ).find( ( id ) => id.startsWith( "trip-" ) );
			expect( [ await read( theirs , copy ) , await read( theirs , "trip" ) ] ).toEqual( [ "trip" , "Later" ] );
		} );
	} );

	test( "everybody can export the docs that are theirs" , async ( { owner , browser , host } , info ) => {
		const place = info.outputPath( "mine.zip" );
		await together( { owner , browser , host , isReadable } , "Robin" , async ( { page , mine , theirs , other } ) => {
			await make( mine , "theirs" );
			await answering( owner , "yes" , () => share( mine , "theirs" , [ { account: other , can: "change" } ] ) );
			await make( theirs , "robins" );
			expect( await listed( theirs ) ).toEqual( [ "robins" , "theirs" ] );
			await fromMenu( page , "#bar-export" );
			await page.locator( "#ask-yes" ).click();
			await expect( page.locator( "#ask-yes" ) ).toHaveText( "Save the file" );
			await saved( page , place , () => page.locator( "#ask-yes" ).click() );
			const { stdout } = await unzip( "unzip" , [ "-Z1" , place ] );
			expect( stdout.trim().split( "\n" ).sort() ).toEqual( [ "about.json" , "docs/cards/robins.json" ] );

			// Whoever runs the instance has the setup too, and every doc that they can open.
			await fromMenu( owner , "#bar-export" );
			await owner.locator( "#ask-yes" ).click();
			await expect( owner.locator( "#ask-yes" ) ).toHaveText( "Save the file" );
			await saved( owner , place , () => owner.locator( "#ask-yes" ).click() );
			const all = ( await unzip( "unzip" , [ "-Z1" , place ] ) ).stdout;
			for ( const path of [ "config.yaml" , "code/test/pages/start/index.html" , "docs/cards/theirs.json" ] ) expect( all ).toContain( path );
			expect( all ).not.toContain( "robins" );
		} );
	} );
}
