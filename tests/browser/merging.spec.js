// The shell's rules for what both sides of a mirror changed, against tests/alike/merging.json.
import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect , isOpen , test } from "./fixtures.js";

const cases = await readFile( path.join( import.meta.dirname , "../alike/merging.json" ) , "utf8" );

// tryAll runs in the page and gives a line for each case that comes out differently.
function tryAll( text ) {
	const wrong = [];
	for ( const { about , base , one , other , want , clashes = [] } of Fields.read( text ).cases ) {
		// Both sides come to the same, whichever does it.
		for ( const found of [ Merging.merge( base , one , other , true ) , Merging.merge( base , other , one , false ) ] ) {
			const [ got , wanted ] = [ [ found.data , found.clashes ] , [ want , clashes ] ].map( ( all ) => Fields.plain( all ) );
			if ( got !== wanted ) wrong.push( `${about}: want ${wanted}, got ${got}` );
		}
	}
	return wrong;
}

test( "both sides of a mirror changed a doc" , async ( { owner } ) => {
	await owner.goto( "/" );
	await isOpen( owner );
	expect( await owner.evaluate( tryAll , cases ) ).toEqual( [] );
});


const played = await readFile( path.join( import.meta.dirname , "../alike/turns.json" ) , "utf8" );

// playAll plays both sides of each case as src/carry/turns.rs does in its own test.
function playAll( text ) {
	const wrong = [];
	for ( const { name , one_way = false , steps , ...want } of Fields.read( text ) ) {
		const sides = [ 0 , 1 ].map( () => ( { now: null , word: null , old: [] } ) );
		const follow = ( side , turn ) => {
			if ( !turn ) return;
			if ( turn.first ) side.old.push( turn.first );
			if ( !turn.stays ) {
				if ( side.now?.data ) side.old.push( side.now.data );
				side.now = { ...Turns.content( turn.word ) , at: turn.word.at , is_gone: !turn.word.data };
			}
			// What is kept of it is a text.
			side.word = { ...turn.word , ...Turns.read( Turns.write( turn.word ) ) };
		};
		const [ original , copy ] = sides;
		for ( const [ at , [ what , data ] ] of steps.entries() ) {
			if ( what === "original turn" ) follow( original , Turns.ofOriginal( original.now , original.word , copy.word , one_way ) );
			else if ( what === "copy turn" ) follow( copy , Turns.ofCopy( copy.now , copy.word , original.word , one_way ) );
			else ( what === "original" ? original : copy ).now = { data , files: {} , delete_at: null , at: new Date( at * 1000 ).toISOString() , is_gone: false };
		}
		for ( const [ who , side ] of [ [ "original" , original ] , [ "copy" , copy ] ] ) {
			if ( Fields.plain( side.now?.data ?? null ) !== Fields.plain( want[ who ] ) ) wrong.push( `${name}: the ${who} has ${Fields.plain( side.now?.data ?? null )}` );
			const had = want[ `${who}_had` ];
			if ( had && !side.old.some( ( one ) => Fields.plain( one ) === Fields.plain( had ) ) ) wrong.push( `${name}: what the ${who} had` );
		}
	}
	return wrong;
}

test( "both sides of a mirror take turns" , async ( { owner } ) => {
	await owner.goto( "/" );
	await isOpen( owner );
	expect( await owner.evaluate( playAll , played ) ).toEqual( [] );
});
