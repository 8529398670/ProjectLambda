// The shell's rules for changes that waited, against tests/alike/clashes.json.
import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect , isOpen , test } from "./fixtures.js";

const cases = await readFile( path.join( import.meta.dirname , "../alike/clashes.json" ) , "utf8" );

// tryAll runs in the page and gives a line for each case that comes out differently.
function tryAll( text ) {
	const wrong = [];
	const check = ( about , got , wanted ) => { if ( got !== wanted ) wrong.push( `${about}: want ${wanted}, got ${got}` ); };
	const plain = ( data ) => data === null ? "null" : Fields.plain( data );
	const make = ( data , changes ) => changes.reduce( ( data , { verb , input } ) => verb === "docs.delete" ? null : Fields.change( verb , input , data ?? {} ).data , data );
	for ( const one of Fields.read( text ).cases ) {
		const { about , before , now , change: [ verb , input ] , asks = [] } = one;
		for ( const rule of [ "ask" , "last" , "first" ] ) {
			const found = Clash.settle( { verb , input } , before , now , rule );
			const name = `${about}, ${rule}`;
			check( name , found.is ?? "" , one.is ?? "" );
			if ( one.is ) continue;
			check( name , found.clashes.map( ( { path } ) => path ).join() , rule === "last" ? "" : asks.join() );
			const after = make( now , found.changes );
			const last = Object.hasOwn( one , "all" ) ? one.all : one.last;
			const first = Object.hasOwn( one , "all" ) ? one.all : one.first;
			check( name , plain( after ) , plain( rule === "last" ? last : first ) );
			// Whatever is chosen, both values were written.
			const chosen = ( isMine ) => found.clashes.flatMap( ( clash ) => Clash.choose( clash , isMine , {} ) );
			if ( rule === "last" ) continue;
			check( `${name}, mine` , plain( make( after , chosen( true ) ) ) , plain( last ) );
			check( `${name}, theirs` , plain( make( after , chosen( false ) ) ) , plain( first ) );
		}
	}
	return wrong;
}

test( "a change that waited meets a newer doc" , async ( { owner } ) => {
	await owner.goto( "/" );
	await isOpen( owner );
	expect( await owner.evaluate( tryAll , cases ) ).toEqual( [] );
});
