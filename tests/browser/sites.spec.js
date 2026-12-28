// The public site of an app: the owner says yes on the screen, a page has a doc published that only
// devices can open, and the owner goes back to the version before.
import { mkdtemp , readFile , readdir , rm , writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect , frameOf , test } from "./fixtures.js";

test.use( { isAlone: "sites" } );

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );
const ADDRESS = "http://localhost:7999";

test( "an app gets a site, publishes and goes back" , async ( { owner , host } ) => {
	const place = await mkdtemp( path.join( tmpdir() , "sites-" ) );
	const app = path.join( place , "blog.yaml" );
	await writeFile( app , `name: Blog
slug: blog
icon: globe2
pages: {/: test/pages/start}
sites:
  main: {address: "${ADDRESS}", published_by: [test/lambdas/docs], framed_by: ["https://other.example.org"]}
` );
	await host.command( "add-app" , app );
	await rm( place , { recursive: true } );

	// Nothing is asked and nothing goes out before the owner says so.
	const publish = async ( text , options ) => {
		await owner.goto( `${host.address}/blog` );
		const frame = await frameOf( owner );
		return frame.evaluate( async ( [ text , options ] ) => {
			const ask = async ( ...requests ) => {
				const { answers } = await host.call( "lambdas/docs" , { requests: requests.map( ( [ verb , input ] ) => ( { verb , input } ) ) } , options );
				const wrong = answers.find( ( { error } ) => error );
				if ( wrong ) throw wrong.error;
				return answers.map( ( { result } ) => result );
			};
			try {
				const [ { update } ] = await ask( [ "sites.begin" , { site: "main" } ] );
				await ask( [ "sites.put" , { update , items: [ { path: `${text}.html` , text } ] } ] , ...( text === "two" ? [ [ "sites.remove" , { update , paths: [ "one.html" ] } ] ] : [] ) , [ "sites.finish" , { update } ] );
				return "";
			} catch ( error ) {
				return error.code;
			}
		} , [ text , options ] );
	};
	const live = async () => {
		const folder = path.join( host.folder , "data/sites/live" );
		const [ name ] = ( await readdir( folder ) ).filter( ( one ) => one.endsWith( ".json" ) );
		return name ? Object.keys( JSON.parse( await readFile( path.join( folder , name ) , "utf8" ) ).files ) : null;
	};
	expect( await live() ).toBe( null );

	await owner.goto( `${host.address}/_host/sites` );
	const row = body( owner ).locator( ".shell-row" , { hasText: "main (Blog)" } );
	await expect( row ).toContainText( "It is not public before you allow it." );
	await row.getByRole( "button" , { name: "Look at it" } ).click();
	await expect( body( owner ) ).toContainText( `Everybody will be able to read what is published at ${ADDRESS}.` );
	await expect( body( owner ) ).toContainText( "test/lambdas/docs" );
	await expect( body( owner ) ).toContainText( "https://other.example.org" );
	await button( owner , "Allow" ).click();
	await expect( owner.locator( "#manage" ).or( body( owner ) ).first() ).toContainText( "Nothing is published yet." );
	await expect.poll( live ).toEqual( [] );

	// The page can have docs that only devices open, so the person is asked, and once is enough.
	const docs = { docs: [ { collection: "cards" , ids: [] } ] };
	const asked = owner.locator( "#ask" );
	const refused = publish( "one" , docs );
	await expect( asked ).toContainText( `Blog publishes at ${ADDRESS}.` );
	await owner.locator( "#ask-no" ).click();
	expect( await refused ).toBe( "not_allowed" );
	expect( await live() ).toEqual( [] );
	const allowed = publish( "one" , docs );
	await owner.locator( "#ask-yes" ).click();
	expect( await allowed ).toBe( "" );
	expect( await live() ).toEqual( [ "one.html" ] );
	expect( await publish( "two" , docs ) ).toBe( "" );
	expect( await live() ).toEqual( [ "two.html" ] );

	await owner.goto( `${host.address}/_host/sites` );
	await row.getByRole( "button" , { name: "Versions" } ).click();
	await expect( body( owner ) ).toContainText( "Everybody sees this one." );
	await expect( body( owner ) ).toContainText( "Would bring back 1 files that were taken down" );
	await button( owner , "Go back to this" ).click();
	await expect( asked ).toContainText( "one.html" );
	await owner.locator( "#ask-yes" ).click();
	await expect.poll( live ).toEqual( [ "one.html" ] );
	await expect( row ).toBeVisible();
});
