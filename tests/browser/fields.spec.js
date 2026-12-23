// The shell's rules for the fields of a doc, against the same cases as the host.
import { readFile } from "node:fs/promises";
import path from "node:path";
import { expect , test } from "./fixtures.js";

const cases = await readFile( path.join( import.meta.dirname , "../alike/fields.json" ) , "utf8" );

// tryAll runs in the page and gives a line for each case that comes out differently.
function tryAll( text ) {
	const wrong = [];
	const { changes , chosen } = Fields.read( text );
	// Names have no order, and numbers keep their digits.
	const exact = ( value ) => {
		if ( Array.isArray( value ) ) return `[${value.map( exact )}]`;
		if ( !Fields.isObject( value ) ) return JSON.stringify( value );
		return `{${Object.keys( value ).sort().map( ( name ) => `${JSON.stringify( name )}:${exact( value[ name ] )}` )}}`;
	};
	const check = ( { about , data , want , more = {} , error } , work ) => {
		const before = exact( data );
		let got;
		try {
			got = exact( work() );
		} catch ( problem ) {
			got = problem instanceof HostError ? `${problem.status} ${problem.code} ${problem.details.field}` : String( problem );
		}
		const wanted = error ? `400 bad_input ${error}` : exact( { data: want , more } );
		if ( got !== wanted ) wrong.push( `${about}: want ${wanted}, got ${got}` );
		if ( exact( data ) !== before ) wrong.push( `${about}: it changed what it was given` );
	};
	for ( const one of changes ) check( one , () => Fields.change( one.verb , one.input , one.data ) );
	for ( const one of chosen ) check( one , () => ( { data: Fields.pick( one.data , Fields.chosen( one ) ) , more: {} } ) );
	return { wrong , count: changes.length + chosen.length };
}

test( "the shell changes a doc as the host does" , async ( { page } ) => {
	await page.goto( "/" );
	await page.waitForFunction( () => typeof Fields === "object" );
	const { wrong , count } = await page.evaluate( tryAll , cases );
	expect( wrong ).toEqual( [] );
	expect( count ).toBeGreaterThan( 80 );
} );

test( "what is too deep or too much, and half a character" , async ( { page } ) => {
	await page.goto( "/" );
	await page.waitForFunction( () => typeof Fields === "object" );
	const got = await page.evaluate( () => {
		const field = ( work ) => { try { work(); return "fine"; } catch ( error ) { return error.details?.field ?? error.name; } };
		const nested = ( depth ) => Fields.read( "[".repeat( depth ) + "]".repeat( depth ) );
		const create = ( depth ) => field( () => Fields.change( "docs.create" , { data: { a: nested( depth ) } } , {} ) );
		const add = ( depth ) => field( () => Fields.change( "docs.add_to_list" , { field: "a" , items: [ nested( depth ) ] } , {} ) );
		const set = ( names , value ) => field( () => Fields.change( "docs.set" , { fields: { [ "/a".repeat( names ) ]: value } } , {} ) );
		const choose = ( count ) => field( () => Fields.chosen( { fields: Array.from( { length: count } , ( _ , at ) => `f${at}` ) } ) );
		// It has to be quick for a long number too.
		const long = `1${"0".repeat( 1_000_000 )}1`;
		const start = performance.now();
		const { more } = Fields.change( "docs.remove_from_list" , Fields.read( `{"field":"l","items":[${long}]}` ) , Fields.read( `{"l":[${long}]}` ) );
		return {
			create: [ create( 99 ) , create( 100 ) , create( 1000 ) ],
			add: [ add( 98 ) , add( 99 ) , add( 1000 ) ],
			set: [ set( 99 , {} ) , set( 99 , [ [] ] ) , set( 100 , 1 ) ],
			choose: [ choose( 500 ) , choose( 501 ) ],
			half: [ '"\\ud800"' , '{"\\udc00":1}' , '"\\ud83d\\ude00"' ].map( ( text ) => field( () => Fields.read( text ) ) ),
			removed: more.removed,
			isQuick: performance.now() - start < 2000,
		};
	} );
	expect( got ).toEqual( {
		create: [ "fine" , "data" , "data" ],
		add: [ "fine" , "items" , "items" ],
		set: [ "fine" , "fields" , "fields" ],
		choose: [ "fine" , "fields" ],
		half: [ "SyntaxError" , "SyntaxError" , "fine" ],
		removed: 1,
		isQuick: true,
	} );
} );
