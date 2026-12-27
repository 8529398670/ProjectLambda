// The shell's rules for lists, against the same cases as the host.
import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect , test } from "./fixtures.js";

const cases = await readFile( path.join( import.meta.dirname , "../alike/lists.json" ) , "utf8" );

// tryAll runs in the page and gives a line for each case that comes out differently.
function tryAll( text ) {
	const wrong = [];
	const { read , follows , rights } = JSON.parse( text );
	const check = ( about , got , want ) => { if ( got !== want ) wrong.push( `${about}: want ${want}, got ${got}` ); };
	// write makes the text of a short row. The one in src/lists/text.rs does the same.
	const write = ( row , before ) => {
		const list = { id: "80818283-8485-8687-8889-8a8b8c8d8e8f" , kind: "list" , number: 1 , ...row , secret: { number: 1 , ...row.secret } };
		const bytes = ( size ) => Crypt.base64( new Uint8Array( size ).fill( list.secret.number ) );
		list.secret.check ??= bytes( 32 );
		list.secret.box ??= bytes( 1216 );
		if ( before && list.number > 1 ) list.previous ??= Crypt.hashText( before );
		return JSON.stringify( list );
	};
	const codeOf = ( work ) => {
		try { work(); return "good"; } catch ( error ) { return error.code ?? String( error ); }
	};
	for ( const { about , list , want } of read ) check( about , codeOf( () => ListText.read( write( list , "before" ) ) ) , want );
	for ( const { about , signer , owner , list , before , want , due } of follows ) {
		const old = before && { text: write( before ) , list: ListText.read( write( before ) ) };
		const next = ListText.read( write( list , old?.text ) );
		check( about , codeOf( () => ListText.follows( next , old , signer , owner ) ) , want );
		if ( due !== undefined ) check( `${about}, due` , ListText.needsNewSecret( next , old.list ) , due );
	}
	for ( const { about , now , list , groups = [] , want } of rights ) {
		const all = new Map( groups.map( ( group ) => [ group.id , ListText.read( write( group ) ) ] ) );
		for ( const [ account , right ] of Object.entries( want ) ) {
			const got = ListText.rights( ListText.read( write( list ) ) , account , Date.parse( now ) , ( id ) => all.get( id ) );
			check( `${about} ${account}` , got && got.can + ( got.manages ? " manages" : "" ) , right );
		}
	}
	// Two programs could read something else in these.
	const good = write( { members: [ { account: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa" , can: "change" , manages: true } ] } );
	for ( const text of [ ` ${good}` , good.replace( `"number":1` , `"number":1.0` ) , good.replace( `"kind"` , `"kind":"group","kind"` ) ] ) check( text.slice( 0 , 60 ) , codeOf( () => ListText.read( text ) ) , "bad" );
	return { wrong , count: read.length + follows.length + rights.length };
}

test( "the shell reads lists as the host does" , async ( { page } ) => {
	await page.goto( "/" );
	await page.waitForFunction( () => typeof ListText === "object" );
	await page.evaluate( () => Crypt.start() );
	const { wrong , count } = await page.evaluate( tryAll , cases );
	expect( wrong ).toEqual( [] );
	expect( count ).toBeGreaterThan( 60 );
} );
