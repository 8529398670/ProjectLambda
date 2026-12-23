// The shell's rules for queries, against the same cases as the host and against a host.
import { readFile , readdir , writeFile } from "node:fs/promises";
import path from "node:path";
import { expect , frameOf , signIn , test } from "./fixtures.js";
import { TestHost } from "./host.js";

const alike = ( name ) => readFile( path.join( import.meta.dirname , "../alike" , name ) , "utf8" );
const [ queries , folding , totals ] = await Promise.all( [ "query.json" , "folding.json" , "totals.json" ].map( alike ) );

async function openShell( page ) {
	await page.goto( "/" );
	await page.waitForFunction( () => typeof Query === "object" && !Crypt.trouble );
}

test( "the shell finds the same docs as the host" , async ( { page } ) => {
	await openShell( page );
	const { wrong , count } = await page.evaluate( ( text ) => {
		const { docs , cases } = Fields.read( text );
		const wrong = cases.flatMap( ( { about , input , usual = [] , error , want , more = false , count } ) => {
			let got;
			try {
				const found = Query.run( Query.read( input , usual.map( ( path ) => Fields.path( path , "search" ) ) ) , docs );
				got = JSON.stringify( [ found.places.map( ( { uuid } ) => uuid.at( -1 ) ).join( "" ) , found.more , found.extras ] );
			} catch ( problem ) {
				got = problem instanceof HostError ? `${problem.status} ${problem.code} ${problem.details.field}` : String( problem.stack );
			}
			const wanted = error ? `400 bad_input ${error}` : JSON.stringify( [ want , more , { count } ] );
			return got === wanted ? [] : [ `${about}: want ${wanted}, got ${got}` ];
		} );
		return { wrong , count: cases.length };
	} , queries );
	expect( wrong ).toEqual( [] );
	expect( count ).toBeGreaterThan( 120 );
} );

test( "the shell folds and adds up as the host does" , async ( { page } ) => {
	await openShell( page );
	const wrong = await page.evaluate( ( [ folding , totals ] ) => {
		const wrong = [];
		const check = ( about , got , want ) => {
			// Names have no order.
			const exact = ( value ) => JSON.stringify( value , ( name , value ) => Fields.isObject( value ) ? Object.fromEntries( Object.keys( value ).sort().map( ( name ) => [ name , value[ name ] ] ) ) : value );
			if ( exact( got ) !== exact( want ) ) wrong.push( `${about}: want ${exact( want )}, got ${exact( got )}` );
		};
		const { folded , words } = Fields.read( folding );
		for ( const [ text , want ] of folded ) check( text , Query.fold( text ) , want );
		for ( const [ text , want ] of words ) check( text , Query.words( text ).sort( Fields.compareTexts ) , want );
		const { spans , totals: cases } = Fields.read( totals );
		for ( const [ text , by , zone , want ] of spans ) check( `${text} ${by} ${zone}` , Query.span( text , by , Query.readZone( { time_zone: zone } ) ) , want );
		for ( const { about , docs , totals , want } of cases ) {
			const all = docs.map( ( data , at ) => ( { data , uuid: String( at ) } ) );
			check( about , Query.run( Query.read( { totals } , [] ) , all ).extras.totals , want );
		}
		const many = Array.from( { length: 1001 } , ( _ , at ) => ( { uuid: String( at ) , data: { a: at } } ) );
		const byA = Query.read( { totals: { group_by: [ { field: "a" } ] } } , [] );
		check( "1,000 groups" , Query.run( byA , many.slice( 1 ) ).extras.totals.length , 1000 );
		try { Query.run( byA , many ); check( "1,001 groups" ); } catch ( error ) { check( "1,001 groups" , [ error.status , error.code ] , [ 413 , "too_big" ] ); }
		return wrong;
	} , [ folding , totals ] );
	expect( wrong ).toEqual( [] );
} );

// steady gives the same numbers from 0 to 1 at every run.
function steady( seed ) {
	return () => {
		seed = seed + 0x6d2b79f5 | 0;
		let mixed = Math.imul( seed ^ seed >>> 15 , 1 | seed );
		mixed = mixed + Math.imul( mixed ^ mixed >>> 7 , 61 | mixed ) ^ mixed;
		return ( ( mixed ^ mixed >>> 14 ) >>> 0 ) / 2 ** 32;
	};
}

// invent makes docs and queries that often have something to do with each other.
function invent( random ) {
	const below = ( count ) => Math.floor( random() * count );
	const one = ( list ) => list[ below( list.length ) ];
	const some = ( most , make ) => Array.from( { length: below( most + 1 ) } , make );
	const maybe = ( part , name , make ) => random() < part ? { [ name ]: make() } : {};
	const texts = [ "" , "Milk" , "milk" , "oat MILK" , "Éclair" , "eclair" , "東京タワー" , "東" , "ไทย" , "ﬁne 12" , "12" , "\ue000" , "😀" , "Straße" , "İ" , "ΑΣ" , "a-b_c" , "ＡＢ" , "한국" ];
	const dates = [ "2026-03-29" , "2026-03-28T23:30:00Z" , "2026-10-25T00:30:00+02:00" , "2026-12-31T23:59:59.5Z" , "2026-02-30" , "2024-02-29T12:00Z" , "0099-01-01" , "soon" ];
	const numbers = () => one( [ 0 , 1 , -1 , 2.5 , 10 , 1e21 , 1e-7 , 0.1 , 0.2 , 1e308 , below( 20 ) , random() * 1000 ] );
	const simple = () => one( [ () => null , () => random() < 0.5 , numbers , numbers , () => one( texts ) , () => one( texts ) , () => one( dates ) ] )();
	const value = () => random() < 0.85 ? simple() : random() < 0.5 ? some( 3 , simple ) : { x: simple() };
	const names = [ "a" , "b" , "c" , "d" , "e" ];
	const field = () => one( [ ...names , ...names , "/e/x" , "/a" , "none" ] );
	const data = () => Object.fromEntries( names.filter( () => random() < 0.8 ).map( ( name ) => [ name , name === "d" ? one( dates ) : name === "b" ? numbers() : value() ] ) );
	const condition = ( depth ) => {
		if ( depth < 3 && random() < 0.4 ) return { [ one( [ "and" , "or" ] ) ]: some( 3 , () => condition( depth + 1 ) ) };
		const op = one( [ "is" , "is_not" , "over" , "under" , "at_least" , "at_most" , "contains" , "starts_with" , "in" , "is_missing" ] );
		const wanted = {
			is_missing: () => ( {} ),
			in: () => ( { value: some( 4 , value ) } ),
			starts_with: () => ( { value: one( texts ).slice( 0 , 2 ) } ),
			contains: () => ( { value: simple() } ),
			is: () => ( { value: value() } ),
			is_not: () => ( { value: value() } ),
		}[ op ] ?? ( () => ( { value: random() < 0.6 ? numbers() : one( [ ...texts , ...dates ] ) } ) );
		return { field: field() , op , ...wanted() , ...maybe( 0.2 , "if_missing" , value ) };
	};
	const query = () => ( {
		...maybe( 0.7 , "where" , () => condition( 0 ) ),
		...maybe( 0.2 , "search" , () => ( { text: one( texts ).slice( 0 , 5 ) , fields: [ field() , field() ] } ) ),
		...maybe( 0.7 , "sort" , () => some( 3 , () => ( { field: field() , ...maybe( 0.4 , "descending" , () => true ) , ...maybe( 0.2 , "if_missing" , value ) } ) ) ),
		...maybe( 0.5 , "limit" , () => 1 + below( 60 ) ),
		...maybe( 0.4 , "count" , () => true ),
		...maybe( 0.4 , "totals" , () => ( {
			group_by: some( 2 , () => random() < 0.5 ? { field: field() } : { field: "d" , by: one( [ "day" , "week" , "month" , "year" ] ) , time_zone: one( [ "UTC" , "Europe/Berlin" , "America/New_York" , "Asia/Kathmandu" ] ) } ),
			values: some( 2 , () => ( { field: field() , give: [ "sum" , "average" , "smallest" , "largest" ] } ) ),
		} ) ),
	} );
	return { docs: Array.from( { length: 60 } , data ) , queries: Array.from( { length: 2000 } , query ) };
}

// compareAll gives a line for each query that the host and the shell answer differently.
async function compareAll( page , frame , queries ) {
	const fromHost = await frame.evaluate( async ( queries ) => {
		const answers = [];
		const next = async () => {
			while ( answers.length < queries.length ) {
				const at = answers.push( null ) - 1;
				answers[ at ] = await host.docs.query( "cards" , { ...queries[ at ] , fields: [] } );
				// Every other one goes on to a second page.
				if ( at % 2 && answers[ at ].next ) answers[ at ].second = await host.docs.query( "cards" , { ...queries[ at ] , fields: [] , cursor: answers[ at ].next } );
			}
		};
		await Promise.all( Array.from( { length: 8 } , next ) );
		return answers.map( ( { items , next , count , totals , second } ) => ( {
			items: items.map( ( { uuid } ) => uuid ) , next , count , totals , second: second?.items.map( ( { uuid } ) => uuid ),
		} ) );
	} , queries );
	const docs = await frame.evaluate( () => host.docs.list( "cards" ) );
	return page.evaluate( ( { fromHost , docs , queries } ) => {
		// Names have no order.
		const exact = ( value ) => JSON.stringify( value , ( name , value ) => Fields.isObject( value ) ? Object.fromEntries( Object.keys( value ).sort().map( ( name ) => [ name , value[ name ] ] ) ) : value );
		return queries.flatMap( ( query , at ) => {
			const ask = ( cursor ) => {
				const asked = Query.read( { ...query , collection: "cards" , cursor } , [] );
				const { places , more , extras } = Query.run( asked , docs );
				return { items: places.map( ( { uuid } ) => uuid ) , next: more ? Query.cursor( asked , places.at( -1 ) ) : "" , ...extras };
			};
			const got = ask();
			if ( fromHost[ at ].second ) got.second = ask( got.next ).items;
			return exact( got ) === exact( fromHost[ at ] ) ? [] : [ `${exact( query )}\n  host ${exact( fromHost[ at ] )}\n  shell ${exact( got )}` ];
		} );
	} , { fromHost , docs , queries } );
}

test( "2,000 random queries, half of them with an index" , async ( { page } ) => {
	test.setTimeout( 90_000 );
	const { docs , queries } = invent( steady( 6 ) );
	const host = await TestHost.start();
	try {
		await signIn( page , await host.link() );
		const open = async () => {
			await page.goto( `${host.address}/test` );
			return frameOf( page );
		};
		let frame = await open();
		await frame.evaluate( ( docs ) => host.docs.batch( docs.map( ( data ) => ( { verb: "docs.create" , input: { collection: "cards" , data } } ) ) ) , docs );
		expect( ( await compareAll( page , frame , queries.slice( 0 , 1000 ) ) ).slice( 0 , 5 ) ).toEqual( [] );

		// The host makes the index for docs that are there already.
		await host.halt();
		const files = ( await readdir( host.folder , { recursive: true } ) ).filter( ( file ) => /collections\/[^/]+\/config\.yaml$/.test( file ) );
		for ( const file of files ) {
			const text = await readFile( path.join( host.folder , file ) , "utf8" );
			await writeFile( path.join( host.folder , file ) , `${text}\nindexes: {filter: [b, c, d, /e/x, none], text: [a, e]}\n` );
		}
		expect( files.length ).toBeGreaterThan( 0 );
		await host.launch();
		frame = await open();
		expect( ( await compareAll( page , frame , queries.slice( 1000 ) ) ).slice( 0 , 5 ) ).toEqual( [] );
	} finally {
		await host.stop();
	}
} );
