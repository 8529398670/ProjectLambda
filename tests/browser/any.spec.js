// Lambdas that reach every public site: they get one doc to bring files into, and nothing else.
import { another , expect , frameOf , test } from "./fixtures.js";
import { get , list , newId , put , withDoc } from "./files.js";
import { answering , run } from "./share.js";

const FETCHER = "lambdas/fetcher";

// fetch calls the lambda in one of the three ways, and gives what came of each step, or a code.
const fetch = ( frame , steps , into , way = "call" ) => frame.evaluate( async ( [ lambda , steps , into , way ] ) => {
	try {
		const options = into ? { into } : {};
		if ( way === "call" ) return ( await host.call( lambda , { steps } , options ) ).answers;
		return ( await host.result( await host.start( lambda , { steps } , options ) ) ).answers;
	} catch ( error ) { return error.code; }
} , [ FETCHER , steps , into , way ] );

test( "files come into a doc that nobody else can open" , async ( { owner } ) => {
	const { frame , id } = await withDoc( owner );
	const { id: other } = await put( frame , id , "Marked before" , { name: "before.txt" } );
	const into = { collection: "cards" , doc: id };
	for ( const way of [ "call" , "start" ] ) {
		const answers = await fetch( frame , [ { put: `Found by ${way}` } , { get: "last" } , { get: other } , { verb: "docs.get" , input: { collection: "cards" , id } } ] , into , way );
		expect( answers.slice( 1 ) , way ).toEqual( [ `Found by ${way}` , "no_file" , "not_allowed" ] );
	}
	const files = await list( frame , id );
	expect( files.map( ( { name } ) => name ).sort() ).toEqual( [ "before.txt" , "found.txt" , "found.txt" ] );
	const texts = await Promise.all( files.map( async ( file ) => ( await get( frame , file.id ) ).text ) );
	expect( texts.sort() ).toEqual( [ "Found by call" , "Found by start" , "Marked before" ] );
});

test( "a doc that is not there or not to be changed" , async ( { owner } ) => {
	const { frame , id } = await withDoc( owner );
	for ( const way of [ "call" , "start" ] ) {
		expect( await fetch( frame , [] , { collection: "cards" , doc: newId() } , way ) ).toBe( "not_found" );
		expect( await fetch( frame , [] , { collection: "reports" , doc: id } , way ) ).toBe( "not_allowed" );
		expect( await fetch( frame , [] , { collection: "notes" , doc: id } , way ) ).toBe( "not_listed" );
		expect( await fetch( frame , [] , "cards" , way ) ).toBe( "bad_input" );
	}
	// Without a doc it answers, and has nowhere to put anything.
	const [ file , ...more ] = await fetch( frame , [ { put: "lost" } ] );
	expect( [ typeof file , more ] ).toEqual( [ "string" , [] ] );
	expect( await list( frame , id ) ).toEqual( [] );
});

test( "a link cannot use one" , async ( { owner , browser } ) => {
	const { frame , id } = await withDoc( owner );
	const link = await answering( owner , "yes" , () => run( frame , ( id ) => host.links.make( { collection: "cards" , id } ) , id ) );
	expect( link.address , JSON.stringify( link ) ).toBeTruthy();
	await another( browser , async ( page ) => {
		await page.goto( link.address );
		const shown = await frameOf( page );
		expect( await fetch( shown , [] ) ).toMatch( /not_allowed|read_only/ );
	});
});
