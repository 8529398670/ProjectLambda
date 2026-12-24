// The shell's rules for taking changes back, against the same cases as the host.
import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect , test } from "./fixtures.js";

const cases = await readFile( path.join( import.meta.dirname , "../alike/undo.json" ) , "utf8" );

// tryAll runs in the page and gives a line for each case that comes out differently.
function tryAll( text ) {
	const wrong = [];
	const { cases , names , rows } = Fields.read( text );
	const check = ( about , got , wanted ) => { if ( got !== wanted ) wrong.push( `${about}: want ${wanted}, got ${got}` ); };
	const shown = ( { isThere , data } ) => isThere ? Fields.plain( data ) : "null";
	// What is left of a note once it was sealed.
	const written = ( changes ) => Fields.read( JSON.stringify( changes ) );
	const step = ( doc , verb , input ) => {
		const before = doc.data;
		if ( verb === "docs.delete" ) doc.isThere = false;
		else {
			if ( verb !== "docs.restore" ) doc.data = Fields.change( verb , input , doc.isThere ? before : {} ).data;
			doc.isThere = true;
		}
		return written( Back.changesOf( verb , input , before , doc.data ) );
	};
	const back = ( doc , notes ) => {
		const { isThere , data , changes , clashes } = Back.take( [ ...notes ].reverse().flatMap( ( changes ) => [ ...changes ].reverse() ) , doc.isThere , doc.data );
		if ( isThere ) doc.data = data;
		doc.isThere = isThere;
		return { again: written( changes ) , clashes: written( clashes ) };
	};

	for ( const { about , data , own , steps , want , again , clashes = [] , notes } of cases ) {
		const doc = { isThere: data !== undefined , data: data ?? {} };
		const made = steps.map( ( [ verb , input ] ) => step( doc , verb , input ) );
		if ( notes ) check( about , Fields.plain( made ) , Fields.plain( notes ) );
		const before = shown( doc );
		const undone = back( doc , made.slice( 0 , own ) );
		check( about , shown( doc ) , Fields.plain( want ) );
		check( about , Fields.plain( undone.clashes ) , Fields.plain( clashes ) );
		back( doc , [ undone.again ] );
		check( `${about}, again` , shown( doc ) , again === undefined ? before : Fields.plain( again ) );
	}
	for ( const { data , field , want } of names ) check( "name" , Fields.nameOf( data , field ) , want );

	// The one in src/actions/tests.rs gives the same rows.
	let seed = 1;
	const next = ( most ) => { seed = seed * 48271 % 2147483647; return seed % most; };
	const row = ( isThere ) => {
		if ( !isThere ) return [ "docs.restore" , "{}" ];
		const place = [ "a" , "/b/c" , "/b/d/e" , "/x/y/z" ][ next( 4 ) ];
		const value = [ "1" , "\"text\"" , "null" , "{\"k\":[1,2]}" , "2.50" ][ next( 5 ) ];
		const number = next( 1000 );
		const counter = [ "n" , "/m/n" ][ next( 2 ) ];
		const kind = next( 20 );
		if ( kind <= 5 ) return [ "docs.set" , `{"fields":{"${place}":${value}}}` ];
		if ( kind <= 7 ) return [ "docs.remove" , `{"fields":["${place}"]}` ];
		if ( kind <= 10 ) return [ "docs.add_to_number" , `{"field":"${counter}","by":${Math.floor( number / 10 )}.${number % 10}}` ];
		if ( kind <= 14 ) return [ "docs.add_to_list" , `{"field":"l","items":[${number % 5},${value}]}` ];
		if ( kind <= 16 ) return [ "docs.remove_from_list" , `{"field":"l","items":[${number % 5}]}` ];
		if ( kind === 17 ) return [ "docs.replace" , `{"data":{"a":${value},"l":[${number}]}}` ];
		return [ "docs.delete" , "{}" ];
	};
	let digest = 0;
	const add = ( shown ) => { for ( const byte of new TextEncoder().encode( shown ) ) digest = ( digest * 31 + byte ) % 2147483647; };
	const doc = { isThere: true , data: {} };
	const [ states , notes , again ] = [ [ shown( doc ) ] , [] , [] ];
	for ( let at = 0; at < rows.count; at++ ) {
		const [ verb , input ] = row( doc.isThere );
		notes.push( step( doc , verb , Fields.read( input ) ) );
		states.push( shown( doc ) );
		add( shown( doc ) );
	}
	for ( let at = rows.count - 1; at >= 0; at-- ) {
		again.push( back( doc , [ notes[ at ] ] ).again );
		check( `back to ${at}` , shown( doc ) , states[ at ] );
		add( shown( doc ) );
	}
	for ( let at = 1; at <= rows.count; at++ ) {
		back( doc , [ again.pop() ] );
		check( `again to ${at}` , shown( doc ) , states[ at ] );
		add( shown( doc ) );
	}
	check( "digest" , digest , rows.digest );
	return { wrong: wrong.slice( 0 , 20 ) , count: cases.length };
}

test( "the shell takes changes back as the host does" , async ( { page } ) => {
	await page.goto( "/" );
	await page.waitForFunction( () => typeof Back === "object" );
	const { wrong , count } = await page.evaluate( tryAll , cases );
	expect( wrong ).toEqual( [] );
	expect( count ).toBeGreaterThan( 40 );
} );
