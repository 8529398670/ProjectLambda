// Which pages can run WebAssembly, and what a lambda that is one answers to a page.
import { expect , frameOf , isKept , openAway , test } from "./fixtures.js";

// The smallest module there is that gives something: a function "sum" that adds two numbers.
const SUM = "AGFzbQEAAAABBwFgAn9/AX8DAgEABwcBA3N1bQAACgkBBwAgACABags=";

const adds = ( frame ) => frame.evaluate( async ( text ) => {
	const bytes = Uint8Array.from( atob( text ) , ( letter ) => letter.charCodeAt( 0 ) );
	try {
		const { instance } = await WebAssembly.instantiate( bytes );
		return instance.exports.sum( 2 , 3 );
	} catch ( error ) {
		return error.name;
	}
} , SUM );

test( "only a page that lists it runs WebAssembly" , async ( { owner , host } ) => {
	await owner.goto( "/test" );
	expect( await adds( await frameOf( owner ) ) ).toBe( "CompileError" );
	await owner.goto( "/notes" );
	expect( await adds( await frameOf( owner ) ) ).toBe( 5 );

	// The same without a connection, where the page is opened in another way.
	await isKept( owner , "/notes" );
	await isKept( owner , "/test" );
	expect( await adds( await openAway( owner , `${host.address}/notes` ) ) ).toBe( 5 );
	expect( await adds( await openAway( owner , `${host.address}/test` ) ) ).toBe( "CompileError" );
});

test( "a page calls lambdas in Rust and in JavaScript" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	for ( const name of [ "docs-wasm" , "docs-js" ] ) {
		const answers = await frame.evaluate( async ( name ) => {
			const requests = [ { verb: "people.me" } , { verb: "docs.get" , input: { collection: "none" , id: "a" } } ];
			return ( await host.call( `lambdas/${name}` , { requests } ) ).answers;
		} , name );
		expect( answers.map( ( { status } ) => status ) , name ).toEqual( [ 200 , 403 ] );
	}
});
