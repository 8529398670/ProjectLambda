// What a browser keeps of a page that changes meanwhile.
import { cp , mkdtemp , rm , writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { expect , frameOf , isKept , openAway , test } from "./fixtures.js";
import { comeBack } from "./waiting.js";

const countOf = ( page , kind ) => page.evaluate( ( kind ) => Store.names( kind ).then( ( names ) => names.length ) , kind );
const folders = { repo: "" };
test.use( { more: [ async ( {} , use ) => {
	folders.repo = await mkdtemp( path.join( tmpdir() , "pages-" ) );
	await cp( path.join( import.meta.dirname , "repo/pages/notes" ) , path.join( folders.repo , "pages/changing" ) , { recursive: true } );
	const app = path.join( folders.repo , "changing.yaml" );
	await writeFile( app , "name: Changing\nslug: changing\nicon: check\npages:\n  /: other/pages/changing\n" );
	await use( { name: "other" , folder: folders.repo , apps: [ app ] , pages: [] } );
	await rm( folders.repo , { recursive: true } );
} , { scope: "worker" } ] } );

test( "a new version of a page is kept as a whole, and the open one goes on" , async ( { owner , host } ) => {
	const place = path.join( folders.repo , "pages/changing" );
	const release = async ( name ) => {
		await writeFile( path.join( place , "name.js" ) , `export const name = "${name}";\n` );
		await writeFile( path.join( place , "app.js" ) , `import { name } from "./name.js";\nawait host.ready;\ndocument.querySelector( "h1" ).textContent = name + " ${name}";\ndocument.documentElement.dataset.started = "yes";\n` );
		await host.command( "releases" , "--wait" );
	};
	await release( "one" );
	await owner.goto( `${host.address}/changing` );
	await expect( ( await frameOf( owner ) ).locator( "h1" ) ).toHaveText( "one one" );
	await isKept( owner , "/changing" );
	await release( "two" );
	await expect( ( await openAway( owner , `${host.address}/changing` ) ).locator( "h1" ) ).toHaveText( "one one" );
	await comeBack( owner );
	await owner.goto( `${host.address}/changing` );
	await expect( ( await frameOf( owner ) ).locator( "h1" ) ).toHaveText( "two two" );
	await expect.poll( () => countOf( owner , "page_files" ) ).toBe( 1 );
	await expect.poll( () => owner.evaluate( () => SavedPages.find( "/changing" ).then( ( { keptHere } ) => keptHere.html.includes( btoa( "export const name = \"two\";\n" ) ) ) ) ).toBe( true );
	await expect( ( await openAway( owner , `${host.address}/changing` ) ).locator( "h1" ) ).toHaveText( "two two" );
} );
